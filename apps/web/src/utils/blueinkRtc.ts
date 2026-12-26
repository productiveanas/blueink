// Bidirectional multi-channel WebRTC P2P DataChannel bridge for the Tauri desktop WebView.
// Supports up to 4 parallel DataChannels, negotiated 256 KB chunks (fallback 64 KB), nested folder
// paths, live active_transfers progress, AND double-buffered PC -> Phone / PC -> Web downloads.

import { api, apiUrl } from '../api';

const FRAME_MAGIC = [0x42, 0x49, 0x4e, 0x4b]; // 'BINK'
const HEADER_LEN = 16;
const FAST_LANE_TIMEOUT_MS = 3000;
const HIGH_WATER_BYTES = 4 * 1024 * 1024;
const LOW_WATER_BYTES = 1024 * 1024;

interface ActivePeer {
  pc: RTCPeerConnection;
  channels: RTCDataChannel[];
  opened: boolean;
  chunkBytes: number;
  timer: ReturnType<typeof setTimeout> | null;
  pendingIce: RTCIceCandidateInit[];
  streams: Map<number, { fileName: string; sizeBytes: number; sender: string }>;
  rrIdx: number;
}

function encodeChunk(streamId: number, offset: number, payload: Uint8Array): ArrayBuffer {
  const buf = new ArrayBuffer(HEADER_LEN + payload.byteLength);
  const view = new DataView(buf);
  view.setUint8(0, FRAME_MAGIC[0]);
  view.setUint8(1, FRAME_MAGIC[1]);
  view.setUint8(2, FRAME_MAGIC[2]);
  view.setUint8(3, FRAME_MAGIC[3]);
  view.setUint32(4, streamId >>> 0, false);
  const bigOff = BigInt(Math.max(0, Math.floor(offset)));
  view.setUint32(8, Number((bigOff >> 32n) & 0xffffffffn), false);
  view.setUint32(12, Number(bigOff & 0xffffffffn), false);
  new Uint8Array(buf, HEADER_LEN).set(payload);
  return buf;
}

function decodeChunk(buffer: ArrayBuffer): { streamId: number; offset: number; payload: Uint8Array } | null {
  if (buffer.byteLength < HEADER_LEN) return null;
  const v = new DataView(buffer);
  for (let i = 0; i < 4; i += 1) {
    if (v.getUint8(i) !== FRAME_MAGIC[i]) return null;
  }
  const streamId = v.getUint32(4, false);
  const hi = BigInt(v.getUint32(8, false));
  const lo = BigInt(v.getUint32(12, false));
  const offset = Number((hi << 32n) | lo);
  return { streamId, offset, payload: new Uint8Array(buffer, HEADER_LEN) };
}

async function waitBackpressure(dc: RTCDataChannel): Promise<void> {
  if (dc.bufferedAmount <= HIGH_WATER_BYTES || dc.readyState !== 'open') return;
  await new Promise<void>((resolve) => {
    const done = () => {
      dc.removeEventListener('bufferedamountlow', done);
      dc.removeEventListener('close', done);
      resolve();
    };
    dc.addEventListener('bufferedamountlow', done, { once: true });
    dc.addEventListener('close', done, { once: true });
  });
}

export function startDesktopRtcBridge(onTransportChange: (mode: 'p2p' | 'relay') => void): { stop: () => void } {
  if (typeof RTCPeerConnection === 'undefined') {
    onTransportChange('relay');
    return { stop: () => {} };
  }

  const peers = new Map<string, ActivePeer>();
  let stopped = false;

  const updateTransport = () => {
    const anyOpen = Array.from(peers.values()).some(
      (p) => p.opened && p.channels.some((c) => c.readyState === 'open')
    );
    onTransportChange(anyOpen ? 'p2p' : 'relay');
  };

  const closePeer = (sessionId: string) => {
    const p = peers.get(sessionId);
    if (!p) return;
    if (p.timer) clearTimeout(p.timer);
    for (const c of p.channels) {
      try { c.close(); } catch {}
    }
    try { p.pc.close(); } catch {}
    peers.delete(sessionId);
    updateTransport();
  };

  const servePullRequest = async (peer: ActivePeer, ctrl: Record<string, unknown>) => {
    const streamId = Number(ctrl.streamId || 1);
    const kind = String(ctrl.kind || 'offer');
    const offerId = String(ctrl.offerId || '');
    const spaceId = String(ctrl.spaceId || '');
    const relPath = String(ctrl.path || '');
    const imageId = String(ctrl.imageId || '');
    const startOffset = Math.max(0, Number(ctrl.offset || 0));
    const chunkLen = Math.min(256 * 1024, Math.max(64 * 1024, peer.chunkBytes));
    const openChannels = peer.channels.filter((c) => c.readyState === 'open');
    if (openChannels.length === 0) return;

    const primary = openChannels[0];
    interface SliceResult {
      offset: number;
      data: Uint8Array;
      totalSize: number;
      eof: boolean;
    }
    const readSlice = async (off: number): Promise<SliceResult | null> => {
      const qs = new URLSearchParams({
        kind,
        offerId,
        spaceId,
        path: relPath,
        imageId,
        offset: String(off),
        len: String(chunkLen),
      });
      const r = await fetch(apiUrl(`/api/rtc/read-chunk?${qs.toString()}`), { credentials: 'include' });
      if (!r.ok) return null;
      const totalSize = Number(r.headers.get('X-Total-Size') || 0);
      const eof = r.headers.get('X-Eof') === '1';
      const data = new Uint8Array(await r.arrayBuffer());
      return { offset: off, data, totalSize, eof };
    };

    // Double-buffered read-ahead: fetch slice N+1 while transmitting slice N over parallel channels
    let offset = startOffset;
    let nextPromise: Promise<SliceResult | null> | null = readSlice(offset);
    let sentAny = false;
    while (nextPromise && !stopped) {
      const cur: SliceResult | null = await nextPromise;
      if (!cur) {
        try {
          primary.send(JSON.stringify({ op: 'rtc_pull_error', streamId, error: 'File unavailable' }));
        } catch {}
        return;
      }
      if (!sentAny) {
        sentAny = true;
        try {
          primary.send(JSON.stringify({ op: 'rtc_pull_meta', streamId, totalSize: cur.totalSize }));
        } catch {}
      }
      const nextOff: number = cur.offset + cur.data.byteLength;
      nextPromise = cur.eof || cur.data.byteLength === 0 ? null : readSlice(nextOff);

      const dc = openChannels[peer.rrIdx % openChannels.length];
      peer.rrIdx += 1;
      await waitBackpressure(dc);
      if (dc.readyState !== 'open') break;
      if (cur.data.byteLength > 0) {
        try {
          dc.send(encodeChunk(streamId, cur.offset, cur.data));
        } catch {
          break;
        }
      }
      offset = nextOff;
      if (cur.eof) {
        try {
          primary.send(JSON.stringify({ op: 'rtc_pull_done', streamId, totalSize: cur.totalSize || offset }));
        } catch {}
        break;
      }
    }
  };

  const ensurePeer = (sessionId: string): ActivePeer => {
    const existing = peers.get(sessionId);
    if (existing) return existing;

    const pc = new RTCPeerConnection({
      iceServers: [{ urls: ['stun:stun.l.google.com:19302', 'stun:stun1.l.google.com:19302'] }],
    });
    const entry: ActivePeer = {
      pc,
      channels: [],
      opened: false,
      chunkBytes: 64 * 1024,
      timer: setTimeout(() => {
        if (!entry.opened) closePeer(sessionId);
      }, FAST_LANE_TIMEOUT_MS),
      pendingIce: [],
      streams: new Map(),
      rrIdx: 0,
    };

    pc.onicecandidate = (ev) => {
      if (!ev.candidate || stopped) return;
      api.sendRtcSignal(sessionId, { op: 'rtc_ice', candidate: ev.candidate.toJSON() }).catch(() => {});
    };

    pc.onconnectionstatechange = () => {
      if (pc.connectionState === 'failed' || pc.connectionState === 'closed') {
        closePeer(sessionId);
      }
    };

    pc.ondatachannel = (ev) => {
      const dc = ev.channel;
      dc.binaryType = 'arraybuffer';
      dc.bufferedAmountLowThreshold = LOW_WATER_BYTES;
      entry.channels.push(dc);

      dc.onopen = () => {
        if (entry.timer) { clearTimeout(entry.timer); entry.timer = null; }
        const maxMsg = Number(pc.sctp?.maxMessageSize || 65536);
        entry.chunkBytes = maxMsg >= 262144 + HEADER_LEN ? 256 * 1024 : 64 * 1024;
        entry.opened = true;
        updateTransport();
      };
      dc.onclose = () => {
        if (!entry.channels.some((c) => c.readyState === 'open')) closePeer(sessionId);
      };
      dc.onerror = () => {
        if (!entry.channels.some((c) => c.readyState === 'open')) closePeer(sessionId);
      };
      dc.onmessage = async (msgEv) => {
        if (typeof msgEv.data === 'string') {
          try {
            const ctrl = JSON.parse(msgEv.data) as Record<string, unknown>;
            if (ctrl.op === 'rtc_file_start') {
              const relName = String(ctrl.relPath || ctrl.fileName || 'file');
              entry.streams.set(Number(ctrl.streamId), {
                fileName: relName,
                sizeBytes: Number(ctrl.sizeBytes || 0),
                sender: String(ctrl.senderName || 'Connected Device'),
              });
            } else if (ctrl.op === 'rtc_file_finish') {
              const sid = Number(ctrl.streamId);
              const meta = entry.streams.get(sid);
              entry.streams.delete(sid);
              if (meta) {
                const qs = new URLSearchParams({
                  name: meta.fileName,
                  offset: String(meta.sizeBytes),
                  totalBytes: String(meta.sizeBytes),
                  final: '1',
                  sender: meta.sender,
                });
                await fetch(apiUrl(`/api/rtc/chunk?${qs.toString()}`), {
                  method: 'POST',
                  credentials: 'include',
                  body: new ArrayBuffer(0),
                }).catch(() => {});
              }
            } else if (ctrl.op === 'rtc_pull_offer' || ctrl.op === 'rtc_pull_file' || ctrl.op === 'rtc_pull_clip_image') {
              servePullRequest(entry, ctrl).catch(() => {});
            }
          } catch {}
        } else if (msgEv.data instanceof ArrayBuffer) {
          const frame = decodeChunk(msgEv.data);
          if (!frame) return;
          const meta = entry.streams.get(frame.streamId);
          if (!meta) return;
          const qs = new URLSearchParams({
            name: meta.fileName,
            offset: String(frame.offset),
            totalBytes: String(meta.sizeBytes),
            final: '0',
            sender: meta.sender,
          });
          await fetch(apiUrl(`/api/rtc/chunk?${qs.toString()}`), {
            method: 'POST',
            credentials: 'include',
            body: frame.payload.slice().buffer,
          }).catch(() => {});
        }
      };
    };

    peers.set(sessionId, entry);
    return entry;
  };

  const poll = async () => {
    if (stopped || document.hidden) return;
    try {
      const r = await api.getRtcInbox();
      if (!r.data.ok || !Array.isArray(r.data.signals)) return;
      for (const item of r.data.signals) {
        const sessionId = String(item.sessionId || '');
        const sig = item.signal;
        if (!sessionId || !sig) continue;
        const p = ensurePeer(sessionId);
        if (sig.op === 'rtc_offer') {
          await p.pc.setRemoteDescription({ type: 'offer', sdp: String(sig.sdp || '') });
          while (p.pendingIce.length > 0) {
            const c = p.pendingIce.shift()!;
            await p.pc.addIceCandidate(new RTCIceCandidate(c)).catch(() => {});
          }
          const ans = await p.pc.createAnswer();
          await p.pc.setLocalDescription(ans);
          await api.sendRtcSignal(sessionId, { op: 'rtc_answer', sdp: ans.sdp, type: ans.type });
        } else if (sig.op === 'rtc_ice' && sig.candidate) {
          if (p.pc.remoteDescription) {
            await p.pc.addIceCandidate(new RTCIceCandidate(sig.candidate)).catch(() => {});
          } else if (p.pendingIce.length < 64) {
            p.pendingIce.push(sig.candidate);
          }
        }
      }
    } catch {
      // ignore transient loopback errors
    }
  };

  const timer = setInterval(poll, 700);
  const onVis = () => {
    if (document.hidden) {
      for (const sid of Array.from(peers.keys())) closePeer(sid);
    }
  };
  document.addEventListener('visibilitychange', onVis);

  return {
    stop: () => {
      stopped = true;
      clearInterval(timer);
      document.removeEventListener('visibilitychange', onVis);
      for (const sid of Array.from(peers.keys())) closePeer(sid);
    },
  };
}
