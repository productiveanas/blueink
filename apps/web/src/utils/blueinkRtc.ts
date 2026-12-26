// Opportunistic WebRTC P2P DataChannel bridge for the Tauri desktop WebView.
// Runs ONLY when `!document.hidden`; if the window is hidden in the System Tray,
// WebView stops polling so peers fall back silently to the unthrottled Rust blind relay.

import { api, apiUrl } from '../api';

const FRAME_MAGIC = [0x42, 0x49, 0x4e, 0x4b]; // 'BINK'
const HEADER_LEN = 16;
const FAST_LANE_TIMEOUT_MS = 3000;

interface ActivePeer {
  pc: RTCPeerConnection;
  dc: RTCDataChannel | null;
  opened: boolean;
  timer: ReturnType<typeof setTimeout> | null;
  pendingIce: RTCIceCandidateInit[];
  streams: Map<number, { fileName: string; sizeBytes: number; sender: string }>;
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

export function startDesktopRtcBridge(onTransportChange: (mode: 'p2p' | 'relay') => void): { stop: () => void } {
  if (typeof RTCPeerConnection === 'undefined') {
    onTransportChange('relay');
    return { stop: () => {} };
  }

  const peers = new Map<string, ActivePeer>();
  let stopped = false;

  const updateTransport = () => {
    const anyOpen = Array.from(peers.values()).some((p) => p.opened && p.dc?.readyState === 'open');
    onTransportChange(anyOpen ? 'p2p' : 'relay');
  };

  const closePeer = (sessionId: string) => {
    const p = peers.get(sessionId);
    if (!p) return;
    if (p.timer) clearTimeout(p.timer);
    try { p.dc?.close(); } catch {}
    try { p.pc.close(); } catch {}
    peers.delete(sessionId);
    updateTransport();
  };

  const ensurePeer = (sessionId: string): ActivePeer => {
    const existing = peers.get(sessionId);
    if (existing) return existing;

    const pc = new RTCPeerConnection({
      iceServers: [{ urls: ['stun:stun.l.google.com:19302', 'stun:stun1.l.google.com:19302'] }],
    });
    const entry: ActivePeer = {
      pc,
      dc: null,
      opened: false,
      timer: setTimeout(() => {
        if (!entry.opened) closePeer(sessionId);
      }, FAST_LANE_TIMEOUT_MS),
      pendingIce: [],
      streams: new Map(),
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
      entry.dc = dc;
      dc.onopen = () => {
        if (entry.timer) { clearTimeout(entry.timer); entry.timer = null; }
        entry.opened = true;
        updateTransport();
      };
      dc.onclose = () => closePeer(sessionId);
      dc.onerror = () => closePeer(sessionId);
      dc.onmessage = async (msgEv) => {
        if (typeof msgEv.data === 'string') {
          try {
            const ctrl = JSON.parse(msgEv.data);
            if (ctrl.op === 'rtc_file_start') {
              entry.streams.set(Number(ctrl.streamId), {
                fileName: String(ctrl.fileName || 'file'),
                sizeBytes: Number(ctrl.sizeBytes || 0),
                sender: 'Connected Device',
              });
            } else if (ctrl.op === 'rtc_file_finish') {
              const sid = Number(ctrl.streamId);
              const meta = entry.streams.get(sid);
              entry.streams.delete(sid);
              if (meta) {
                const qs = new URLSearchParams({
                  name: meta.fileName,
                  offset: String(meta.sizeBytes),
                  final: '1',
                  sender: meta.sender,
                });
                await fetch(apiUrl(`/api/rtc/chunk?${qs.toString()}`), {
                  method: 'POST',
                  credentials: 'include',
                  body: new ArrayBuffer(0),
                }).catch(() => {});
              }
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
      // Let peers transparently fall back to Rust blind relay while hidden in tray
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
