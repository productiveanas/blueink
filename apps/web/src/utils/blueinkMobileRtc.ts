// Bidirectional Multi-Channel WebRTC P2P DataChannel engine for Android / Relay clients.
// Protocol-identical to desktop `blueinkRtc.ts` and web `blueinkRtc.js`:
// - 'BINK' 16-byte header (streamId u32 BE, offset u64 BE)
// - 4 parallel DataChannels ('blueink-data-0..3')
// - Negotiated 256 KB SCTP chunks (fallback 64 KB)
// - 4 MB high / 1 MB low backpressure watermarks
// - 3s fast-lane timeout with silent fallback to encrypted HTTP relay
// - Double-buffered uploads AND streaming ChunkSink downloads (zero full-file RAM buffer)

const FRAME_MAGIC = [0x42, 0x49, 0x4e, 0x4b]; // 'BINK'
const HEADER_LEN = 16;
const DEFAULT_CHUNK_BYTES = 64 * 1024;
const HIGH_WATER_BYTES = 4 * 1024 * 1024;
const LOW_WATER_BYTES = 1024 * 1024;
const FAST_LANE_TIMEOUT_MS = 3000;
const PARALLEL_CHANNELS = 4;

export interface RtcChunkSink {
  write: (offset: number, chunk: Uint8Array) => Promise<void> | void;
}

export interface MobileRtcChannel {
  isOpen: () => boolean;
  getChunkBytes: () => number;
  startOffer: () => Promise<void>;
  handleSignal: (msg: Record<string, unknown>) => Promise<void>;
  sendControl: (obj: Record<string, unknown>) => boolean;
  sendFileParallel: (
    streamId: number,
    file: File,
    initialOffset: number,
    onProgress?: (done: number, total: number) => void
  ) => Promise<boolean>;
  requestPull: (
    ctrlMsg: Record<string, unknown>,
    sink: RtcChunkSink,
    onProgress?: (done: number, total: number) => void
  ) => Promise<{ totalSize: number }>;
  close: () => void;
}

interface DecodedFrame {
  streamId: number;
  offset: number;
  payload: Uint8Array;
}

interface PullWaiter {
  onMeta?: (totalSize: number) => void;
  onFrame: (frame: DecodedFrame) => void;
  finish: (totalSize: number) => void;
  reject: (err: Error) => void;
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

function decodeChunk(buffer: ArrayBuffer): DecodedFrame | null {
  if (buffer.byteLength < HEADER_LEN) return null;
  const view = new DataView(buffer);
  for (let i = 0; i < 4; i += 1) {
    if (view.getUint8(i) !== FRAME_MAGIC[i]) return null;
  }
  const streamId = view.getUint32(4, false);
  const hi = BigInt(view.getUint32(8, false));
  const lo = BigInt(view.getUint32(12, false));
  const offset = Number((hi << 32n) | lo);
  return { streamId, offset, payload: new Uint8Array(buffer, HEADER_LEN) };
}

export function createMobileRtcChannel(opts: {
  sendSignal: (msg: Record<string, unknown>) => Promise<void> | void;
  onStateChange?: (mode: 'p2p' | 'relay') => void;
  timeoutMs?: number;
}): MobileRtcChannel {
  if (typeof RTCPeerConnection === 'undefined') {
    opts.onStateChange?.('relay');
    return {
      isOpen: () => false,
      getChunkBytes: () => DEFAULT_CHUNK_BYTES,
      startOffer: async () => {},
      handleSignal: async () => {},
      sendControl: () => false,
      sendFileParallel: async () => false,
      requestPull: async () => {
        throw new Error('WebRTC unavailable');
      },
      close: () => {},
    };
  }

  const pc = new RTCPeerConnection({
    iceServers: [{ urls: ['stun:stun.l.google.com:19302', 'stun:stun1.l.google.com:19302'] }],
  });

  const channels: RTCDataChannel[] = [];
  const pullWaiters = new Map<number, PullWaiter>();
  let closed = false;
  let opened = false;
  let chunkBytes = DEFAULT_CHUNK_BYTES;
  let rrIdx = 0;
  let pullSeq = 1000;
  let pendingIce: RTCIceCandidateInit[] = [];
  let connectTimer: ReturnType<typeof setTimeout> | null = null;

  const clearTimer = () => {
    if (connectTimer) {
      clearTimeout(connectTimer);
      connectTimer = null;
    }
  };

  const fallbackToRelay = () => {
    clearTimer();
    if (closed) return;
    closed = true;
    opened = false;
    for (const [, p] of pullWaiters.entries()) {
      p.reject(new Error('P2P channel closed'));
    }
    pullWaiters.clear();
    for (const c of channels) {
      try { c.close(); } catch { /* ignore */ }
    }
    try { pc.close(); } catch { /* ignore */ }
    opts.onStateChange?.('relay');
  };

  const armTimeout = () => {
    if (connectTimer || opened || closed) return;
    connectTimer = setTimeout(() => {
      if (!opened && !closed) fallbackToRelay();
    }, opts.timeoutMs ?? FAST_LANE_TIMEOUT_MS);
  };

  const openChannels = () => channels.filter((c) => c.readyState === 'open');

  const waitLow = async (dc: RTCDataChannel) => {
    if (dc.readyState !== 'open' || dc.bufferedAmount <= HIGH_WATER_BYTES) return;
    await new Promise<void>((resolve) => {
      const done = () => {
        dc.removeEventListener('bufferedamountlow', done);
        dc.removeEventListener('close', done);
        resolve();
      };
      dc.addEventListener('bufferedamountlow', done, { once: true });
      dc.addEventListener('close', done, { once: true });
    });
  };

  const wireDataChannel = (dc: RTCDataChannel) => {
    dc.binaryType = 'arraybuffer';
    dc.bufferedAmountLowThreshold = LOW_WATER_BYTES;
    channels.push(dc);

    dc.onopen = () => {
      if (closed) return;
      clearTimer();
      const maxMsg = Number(pc.sctp?.maxMessageSize || 65536);
      chunkBytes = maxMsg >= 262144 + HEADER_LEN ? 256 * 1024 : DEFAULT_CHUNK_BYTES;
      opened = true;
      opts.onStateChange?.('p2p');
    };

    dc.onmessage = (ev) => {
      if (typeof ev.data === 'string') {
        try {
          const msg = JSON.parse(ev.data) as Record<string, unknown>;
          const sid = Number(msg.streamId || 0);
          if (msg.op === 'rtc_pull_meta' && pullWaiters.has(sid)) {
            pullWaiters.get(sid)?.onMeta?.(Number(msg.totalSize || 0));
          } else if (msg.op === 'rtc_pull_done' && pullWaiters.has(sid)) {
            const w = pullWaiters.get(sid);
            pullWaiters.delete(sid);
            w?.finish(Number(msg.totalSize || 0));
          } else if (msg.op === 'rtc_pull_error' && pullWaiters.has(sid)) {
            const w = pullWaiters.get(sid);
            pullWaiters.delete(sid);
            w?.reject(new Error(String(msg.error || 'Pull failed')));
          }
        } catch {
          // ignore malformed JSON control frame
        }
      } else if (ev.data instanceof ArrayBuffer) {
        const frame = decodeChunk(ev.data);
        if (!frame) return;
        const w = pullWaiters.get(frame.streamId);
        if (w) w.onFrame(frame);
      }
    };

    dc.onclose = () => {
      if (!closed && openChannels().length === 0) fallbackToRelay();
    };
    dc.onerror = () => {
      if (!closed && openChannels().length === 0) fallbackToRelay();
    };
  };

  pc.onicecandidate = (ev) => {
    if (closed || !ev.candidate) return;
    Promise.resolve(opts.sendSignal({ op: 'rtc_ice', candidate: ev.candidate.toJSON() })).catch(() => {});
  };

  pc.onconnectionstatechange = () => {
    if (!closed && (pc.connectionState === 'failed' || pc.connectionState === 'closed')) {
      fallbackToRelay();
    }
  };

  for (let i = 0; i < PARALLEL_CHANNELS; i += 1) {
    wireDataChannel(pc.createDataChannel(`blueink-data-${i}`, { ordered: true }));
  }

  const flushIce = async () => {
    while (pendingIce.length > 0 && pc.remoteDescription && !closed) {
      const c = pendingIce.shift();
      if (!c) break;
      try {
        await pc.addIceCandidate(new RTCIceCandidate(c));
      } catch {
        // ignore stale ICE
      }
    }
  };

  return {
    isOpen: () => !closed && opened && openChannels().length > 0,
    getChunkBytes: () => chunkBytes,
    startOffer: async () => {
      if (closed) return;
      try {
        armTimeout();
        const offer = await pc.createOffer();
        await pc.setLocalDescription(offer);
        await opts.sendSignal({ op: 'rtc_offer', sdp: offer.sdp, type: offer.type });
      } catch {
        fallbackToRelay();
      }
    },
    handleSignal: async (msg) => {
      if (closed || !msg) return;
      try {
        if (msg.op === 'rtc_answer' && typeof msg.sdp === 'string' && !pc.remoteDescription) {
          await pc.setRemoteDescription({ type: 'answer', sdp: msg.sdp });
          await flushIce();
        } else if (msg.op === 'rtc_ice' && msg.candidate && typeof msg.candidate === 'object') {
          const cand = msg.candidate as RTCIceCandidateInit;
          if (pc.remoteDescription) {
            await pc.addIceCandidate(new RTCIceCandidate(cand)).catch(() => {});
          } else if (pendingIce.length < 64) {
            pendingIce.push(cand);
          }
        }
      } catch {
        fallbackToRelay();
      }
    },
    sendControl: (obj) => {
      const ch = openChannels()[0];
      if (closed || !opened || !ch) return false;
      try {
        ch.send(JSON.stringify(obj));
        return true;
      } catch {
        return false;
      }
    },
    sendFileParallel: async (streamId, file, initialOffset, onProgress) => {
      const list = openChannels();
      if (closed || !opened || list.length === 0) return false;
      const total = file.size;
      const step = total > 10 * 1024 * 1024 ? chunkBytes : Math.min(chunkBytes, 128 * 1024);
      let offset = Math.max(0, initialOffset || 0);
      let nextRead: Promise<ArrayBuffer> | null = offset < total ? file.slice(offset, offset + step).arrayBuffer() : null;
      while (nextRead && !closed) {
        const curBuf = new Uint8Array(await nextRead);
        const curOff = offset;
        offset += curBuf.byteLength;
        nextRead = offset < total ? file.slice(offset, offset + step).arrayBuffer() : null;
        const active = openChannels();
        if (closed || !opened || active.length === 0) return false;
        const dc = active[rrIdx % active.length];
        rrIdx += 1;
        await waitLow(dc);
        if (closed || !opened || dc.readyState !== 'open') return false;
        try {
          dc.send(encodeChunk(streamId, curOff, curBuf));
        } catch {
          return false;
        }
        onProgress?.(offset, total);
      }
      return true;
    },
    requestPull: (ctrlMsg, sink, onProgress) => {
      const primary = openChannels()[0];
      if (closed || !opened || !primary) return Promise.reject(new Error('P2P unavailable'));
      const streamId = pullSeq++;
      let totalSize = Number(ctrlMsg.expectedTotal || 0);
      let bytesDone = Number(ctrlMsg.offset || 0);
      let writeChain: Promise<void> = Promise.resolve();
      let idleTimer: ReturnType<typeof setTimeout> | null = null;
      let failed = false;

      return new Promise((resolve, reject) => {
        const clearIdle = () => {
          if (idleTimer) {
            clearTimeout(idleTimer);
            idleTimer = null;
          }
        };
        const bumpIdle = () => {
          clearIdle();
          idleTimer = setTimeout(() => {
            if (!pullWaiters.has(streamId)) return;
            pullWaiters.delete(streamId);
            failed = true;
            reject(new Error('P2P pull stalled'));
          }, 15_000);
        };

        pullWaiters.set(streamId, {
          onMeta: (sz) => {
            if (sz > 0) totalSize = sz;
            bumpIdle();
          },
          onFrame: (frame) => {
            if (failed) return;
            bumpIdle();
            writeChain = writeChain.then(async () => {
              await sink.write(frame.offset, frame.payload);
              bytesDone = Math.max(bytesDone, frame.offset + frame.payload.byteLength);
              onProgress?.(bytesDone, totalSize || bytesDone);
            });
          },
          finish: (sz) => {
            clearIdle();
            writeChain
              .then(() => resolve({ totalSize: sz || totalSize || bytesDone }))
              .catch(reject);
          },
          reject: (err) => {
            clearIdle();
            failed = true;
            reject(err);
          },
        });

        try {
          bumpIdle();
          primary.send(JSON.stringify({ ...ctrlMsg, streamId }));
        } catch (e) {
          clearIdle();
          pullWaiters.delete(streamId);
          reject(e instanceof Error ? e : new Error('Could not send P2P pull request'));
        }
      });
    },
    close: () => {
      clearTimer();
      if (closed) return;
      closed = true;
      opened = false;
      for (const [, p] of pullWaiters.entries()) {
        p.reject(new Error('P2P channel closed'));
      }
      pullWaiters.clear();
      for (const c of channels) {
        try { c.close(); } catch { /* ignore */ }
      }
      try { pc.close(); } catch { /* ignore */ }
    },
  };
}
