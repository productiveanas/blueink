import {
  base64ToBytes,
  bytesToBase64,
  deriveSessionKey,
  deriveVerificationCode,
  getOrCreatePersistentKeypair,
  normalizeRoomCode,
  openJsonB64,
  sealJsonB64,
  type RelayKeypair,
} from './blueinkCrypto';
import { createMobileRtcChannel, type MobileRtcChannel, type RtcChunkSink } from './blueinkMobileRtc';

export const DEFAULT_RELAY_BASE = 'https://api.redlineseal.com';
const MOBILE_RELAY_SESSION_KEY = 'blueink_mobile_relay_session_v1';
const RELAY_CHUNK_BYTES = 128 * 1024;
const SESSION_TTL_MS = 3.5 * 60 * 60 * 1000;

export interface RelaySessionSnapshot {
  relayUrl: string;
  phrase: string;
  reqId: string;
  hostPubKeyHex: string;
  hostDeviceName: string;
  hostOsLabel: string;
  verificationCode: string;
  lastHostSeq: number;
  savedAt: number;
}

export interface RelaySpace {
  id: string;
  name: string;
  permission: 'view_only' | 'read_download' | 'drop_two_way' | string;
}

export interface RelayFileEntry {
  name: string;
  path: string;
  isDir: boolean;
  sizeBytes: number;
  modifiedUnix: number;
}

export interface RelayOffer {
  offerId: string;
  fileName: string;
  sizeBytes: number;
  mime: string;
  burnAfterRead?: boolean;
}

export interface RelayHandoff {
  id: string;
  url: string;
  senderName?: string;
  autoOpen?: boolean;
}

export interface RelayCallbacks {
  onStatus?: (state: 'waiting' | 'connected' | 'declined' | 'disconnected', detail?: string) => void;
  onTransportChange?: (mode: 'p2p' | 'relay') => void;
  onOffers?: (offers: RelayOffer[]) => void;
  onClipboard?: (text: string, burnId?: string) => void;
  onHandoff?: (ho: RelayHandoff) => void;
}

interface PendingRpc {
  resolve: (v: Record<string, unknown>) => void;
  reject: (err: Error) => void;
  timer: number;
}

function saveSession(snap: RelaySessionSnapshot | null) {
  try {
    if (!snap) localStorage.removeItem(MOBILE_RELAY_SESSION_KEY);
    else localStorage.setItem(MOBILE_RELAY_SESSION_KEY, JSON.stringify(snap));
  } catch {
    // ignore storage limits
  }
}

export function loadSavedRelaySession(): RelaySessionSnapshot | null {
  try {
    const raw = localStorage.getItem(MOBILE_RELAY_SESSION_KEY);
    if (!raw) return null;
    const p = JSON.parse(raw) as RelaySessionSnapshot;
    if (!p?.phrase || !p?.reqId || !p?.hostPubKeyHex) return null;
    if (Date.now() - Number(p.savedAt || 0) > SESSION_TTL_MS) {
      localStorage.removeItem(MOBILE_RELAY_SESSION_KEY);
      return null;
    }
    return p;
  } catch {
    return null;
  }
}

async function fetchJsonWithBackoff(
  url: string,
  init?: RequestInit,
  attempts = 3
): Promise<{ status: number; data: Record<string, unknown> }> {
  let lastStatus = 0;
  let lastData: Record<string, unknown> = {};
  for (let i = 0; i < attempts; i += 1) {
    const res = await fetch(url, init);
    lastStatus = res.status;
    lastData = (await res.json().catch(() => ({}))) as Record<string, unknown>;
    if (res.status === 429 && i < attempts - 1) {
      const retrySec = Number(res.headers.get('retry-after') || 2);
      await new Promise((r) => setTimeout(r, Math.max(1000, retrySec * 1000)));
      continue;
    }
    return { status: res.status, data: lastData };
  }
  return { status: lastStatus, data: lastData };
}

export class BlueInkRelayClient {
  public readonly relayUrl: string;
  public readonly kp: RelayKeypair;
  public phrase = '';
  public reqId = '';
  public hostPubKeyHex = '';
  public hostDeviceName = '';
  public hostOsLabel = 'desktop';
  public verificationCode = '';
  public connected = false;
  public transportMode: 'p2p' | 'relay' = 'relay';
  private sessionKey: Uint8Array | null = null;
  private lastHostSeq = 0;
  private rpcSeq = 1;
  private rtcStreamSeq = 1;
  private rtc: MobileRtcChannel | null = null;
  private pending = new Map<number, PendingRpc>();
  private pollTimer: number | null = null;
  private stopped = false;
  private callbacks: RelayCallbacks = {};

  constructor(relayUrl = DEFAULT_RELAY_BASE, callbacks: RelayCallbacks = {}) {
    this.relayUrl = relayUrl.replace(/\/+$/, '');
    this.kp = getOrCreatePersistentKeypair('blueink_mobile_kp_v1');
    this.callbacks = callbacks;
  }

  public setCallbacks(callbacks: RelayCallbacks) {
    this.callbacks = callbacks;
  }

  public resume(snap: RelaySessionSnapshot): boolean {
    if (!snap.phrase || !snap.reqId || !snap.hostPubKeyHex) return false;
    this.stopped = false;
    this.phrase = snap.phrase;
    this.reqId = snap.reqId;
    this.hostPubKeyHex = snap.hostPubKeyHex;
    this.hostDeviceName = snap.hostDeviceName || 'Paired PC';
    this.hostOsLabel = snap.hostOsLabel || 'desktop';
    this.lastHostSeq = Number(snap.lastHostSeq || 0);
    this.sessionKey = deriveSessionKey(this.kp.secret, this.hostPubKeyHex, this.phrase);
    this.verificationCode = deriveVerificationCode(this.sessionKey);
    this.connected = true;
    this.callbacks.onStatus?.('connected', this.hostDeviceName);
    this.startPolling();
    this.initWebRtcFastLane();
    return true;
  }

  public async connect(rawCode: string, deviceName: string, osLabel = 'android'): Promise<{
    ok: boolean;
    status: 'waiting' | 'connected' | 'declined' | 'error';
    hostDeviceName?: string;
    verificationCode?: string;
    error?: string;
  }> {
    this.stop();
    this.stopped = false;
    const phrase = normalizeRoomCode(rawCode);
    if (!phrase) {
      return { ok: false, status: 'error', error: 'Enter a valid 6-digit code or room phrase.' };
    }
    this.phrase = phrase;
    const joinRes = await fetchJsonWithBackoff(`${this.relayUrl}/relay/room/${encodeURIComponent(phrase)}/join`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        guestPubKeyHex: this.kp.pubHex,
        deviceName,
        osLabel,
      }),
    });
    if (joinRes.status >= 400 || joinRes.data.ok !== true) {
      return {
        ok: false,
        status: 'error',
        error: String(joinRes.data.error || 'Room not found. Check the 6-digit code on your computer.'),
      };
    }

    const reqId = String(joinRes.data.reqId || '');
    const hostPub = String(joinRes.data.hostPubKeyHex || '');
    const hostName = String(joinRes.data.hostDeviceName || 'Computer');
    const hostOs = String(joinRes.data.hostOsLabel || 'desktop');
    if (!reqId || hostPub.length !== 64) {
      return { ok: false, status: 'error', error: 'Incomplete pairing response from relay.' };
    }

    this.reqId = reqId;
    this.hostPubKeyHex = hostPub;
    this.hostDeviceName = hostName;
    this.hostOsLabel = hostOs;
    this.sessionKey = deriveSessionKey(this.kp.secret, hostPub, phrase);
    this.verificationCode = deriveVerificationCode(this.sessionKey);
    this.callbacks.onStatus?.('waiting', hostName);

    // Poll the real relay route (/poll?sessionId=...&from=host&since=0) until the PC clicks Accept (max 60s)
    const deadline = Date.now() + 60_000;
    while (!this.stopped && Date.now() < deadline) {
      await new Promise((r) => setTimeout(r, 800));
      if (this.stopped) break;
      const stRes = await fetchJsonWithBackoff(
        `${this.relayUrl}/relay/room/${encodeURIComponent(phrase)}/poll?sessionId=${encodeURIComponent(reqId)}&from=host&since=0`
      );
      if (stRes.status === 404) {
        this.callbacks.onStatus?.('disconnected', hostName);
        return { ok: false, status: 'error', error: 'Code expired or not found — tap New Code on your computer.' };
      }
      const st = String(stRes.data.status || 'pending');
      if (st === 'approved' || st === 'accepted') {
        this.connected = true;
        this.lastHostSeq = 0;
        const initialFrames = Array.isArray(stRes.data.frames) ? stRes.data.frames : [];
        for (const f of initialFrames) {
          const seq = Number((f as Record<string, unknown>).seq || 0);
          const b64 = String((f as Record<string, unknown>).payload_b64 || (f as Record<string, unknown>).payloadB64 || '');
          if (seq > this.lastHostSeq) this.lastHostSeq = seq;
          if (b64 && this.sessionKey) {
            try {
              const msg = openJsonB64<Record<string, unknown>>(this.sessionKey, b64);
              this.handleIncomingMessage(msg);
            } catch {
              // ignore bad frame
            }
          }
        }
        this.persistSnapshot();
        this.callbacks.onStatus?.('connected', hostName);
        this.startPolling();
        this.initWebRtcFastLane();
        return {
          ok: true,
          status: 'connected',
          hostDeviceName: hostName,
          verificationCode: this.verificationCode,
        };
      }
      if (st === 'declined' || st === 'rejected') {
        this.callbacks.onStatus?.('declined', hostName);
        return { ok: false, status: 'declined', error: `${hostName} declined the connection.` };
      }
    }
    return { ok: false, status: 'error', error: 'Timed out waiting for computer approval. Try again or tap New Code.' };
  }

  private persistSnapshot() {
    if (!this.connected || !this.phrase || !this.reqId) return;
    saveSession({
      relayUrl: this.relayUrl,
      phrase: this.phrase,
      reqId: this.reqId,
      hostPubKeyHex: this.hostPubKeyHex,
      hostDeviceName: this.hostDeviceName,
      hostOsLabel: this.hostOsLabel,
      verificationCode: this.verificationCode,
      lastHostSeq: this.lastHostSeq,
      savedAt: Date.now(),
    });
  }

  private initWebRtcFastLane() {
    this.rtc?.close();
    this.rtc = null;
    this.transportMode = 'relay';
    this.callbacks.onTransportChange?.('relay');
    if (typeof RTCPeerConnection === 'undefined') return;
    const ch = createMobileRtcChannel({
      sendSignal: async (sig) => {
        if (!this.connected || !this.sessionKey) return;
        await this.sendEncrypted(sig);
      },
      onStateChange: (mode) => {
        if (this.rtc !== ch) return;
        this.transportMode = mode;
        this.callbacks.onTransportChange?.(mode);
      },
    });
    this.rtc = ch;
    void ch.startOffer();
  }

  public stop(clearSaved = false) {
    this.stopped = true;
    this.connected = false;
    this.rtc?.close();
    this.rtc = null;
    this.transportMode = 'relay';
    if (this.pollTimer !== null) {
      window.clearTimeout(this.pollTimer);
      this.pollTimer = null;
    }
    for (const [, p] of this.pending) {
      window.clearTimeout(p.timer);
      p.reject(new Error('Disconnected'));
    }
    this.pending.clear();
    if (clearSaved) saveSession(null);
  }

  private startPolling() {
    if (this.pollTimer !== null) window.clearTimeout(this.pollTimer);
    const tick = async () => {
      if (this.stopped || !this.connected || !this.sessionKey) return;
      try {
        const res = await fetchJsonWithBackoff(
          `${this.relayUrl}/relay/room/${encodeURIComponent(this.phrase)}/poll?sessionId=${encodeURIComponent(this.reqId)}&from=host&since=${this.lastHostSeq}`,
          undefined,
          2
        );
        const frames = Array.isArray(res.data.frames) ? res.data.frames : [];
        for (const f of frames) {
          const seq = Number((f as Record<string, unknown>).seq || 0);
          const b64 = String((f as Record<string, unknown>).payload_b64 || (f as Record<string, unknown>).payloadB64 || '');
          if (seq > this.lastHostSeq) this.lastHostSeq = seq;
          if (!b64) continue;
          try {
            const msg = openJsonB64<Record<string, unknown>>(this.sessionKey, b64);
            this.handleIncomingMessage(msg);
          } catch {
            // ignore corrupted / wrong-key frame
          }
        }
        if (frames.length > 0) this.persistSnapshot();
      } catch {
        // transient network hiccup — keep polling
      }
      if (!this.stopped && this.connected) {
        this.pollTimer = window.setTimeout(tick, 1400);
      }
    };
    this.pollTimer = window.setTimeout(tick, 400);
  }

  private handleIncomingMessage(msg: Record<string, unknown>) {
    const id = Number(msg.id || 0);
    if (id && this.pending.has(id)) {
      const p = this.pending.get(id)!;
      this.pending.delete(id);
      window.clearTimeout(p.timer);
      p.resolve(msg);
      return;
    }
    const op = String(msg.op || '');
    if (op === 'rtc_answer' || op === 'rtc_ice') {
      void this.rtc?.handleSignal(msg);
      return;
    }
    if (op === 'offers' && Array.isArray(msg.offers)) {
      this.callbacks.onOffers?.(msg.offers as RelayOffer[]);
    } else if (op === 'clipboard' || op === 'clipboard_update') {
      this.callbacks.onClipboard?.(String(msg.text || ''), msg.burnId ? String(msg.burnId) : undefined);
    } else if (op === 'handoff' && typeof msg.url === 'string') {
      this.callbacks.onHandoff?.({
        id: String(msg.handoffId || msg.id || Date.now()),
        url: msg.url,
        senderName: this.hostDeviceName,
        autoOpen: Boolean(msg.autoOpen),
      });
    }
  }

  private async sendEncrypted(obj: Record<string, unknown>): Promise<void> {
    if (!this.connected || !this.sessionKey) throw new Error('Not connected to a computer');
    const payloadB64 = sealJsonB64(this.sessionKey, obj);
    const res = await fetchJsonWithBackoff(`${this.relayUrl}/relay/room/${encodeURIComponent(this.phrase)}/send`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        sessionId: this.reqId,
        fromRole: 'guest',
        payloadB64,
      }),
    });
    if (res.status >= 400 || res.data.ok !== true) {
      throw new Error(String(res.data.error || 'Relay send failed'));
    }
  }

  public async rpc(op: string, extra: Record<string, unknown> = {}, timeoutMs = 25_000): Promise<Record<string, unknown>> {
    const id = this.rpcSeq++;
    const promise = new Promise<Record<string, unknown>>((resolve, reject) => {
      const timer = window.setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`Request timed out (${op})`));
      }, timeoutMs);
      this.pending.set(id, { resolve, reject, timer });
    });
    try {
      await this.sendEncrypted({ op, id, ...extra });
    } catch (e) {
      const p = this.pending.get(id);
      if (p) {
        window.clearTimeout(p.timer);
        this.pending.delete(id);
      }
      throw e;
    }
    return promise;
  }

  public async listSpaces(): Promise<RelaySpace[]> {
    const r = await this.rpc('list');
    return Array.isArray(r.spaces) ? (r.spaces as RelaySpace[]) : [];
  }

  public async listFiles(spaceId: string, sub = ''): Promise<RelayFileEntry[]> {
    const r = await this.rpc('list', { spaceId, sub });
    const raw = Array.isArray(r.files) ? r.files : Array.isArray(r.entries) ? r.entries : [];
    return raw.map((x) => {
      const o = x as Record<string, unknown>;
      return {
        name: String(o.name || ''),
        path: String(o.path || o.relPath || o.name || ''),
        isDir: Boolean(o.isDir ?? o.is_dir),
        sizeBytes: Number(o.sizeBytes ?? o.size_bytes ?? o.size ?? 0),
        modifiedUnix: Number(o.modifiedUnix ?? o.modified_unix ?? 0),
      };
    });
  }

  public async pollInbox(): Promise<{
    offers: RelayOffer[];
    handoffs: RelayHandoff[];
    clipboardText: string;
    clipboardHistory: Record<string, unknown>[];
    verificationCode?: string;
  }> {
    const r = await this.rpc('ping');
    return {
      offers: Array.isArray(r.pendingOffers) ? (r.pendingOffers as RelayOffer[]) : [],
      handoffs: Array.isArray(r.pendingHandoffs) ? (r.pendingHandoffs as RelayHandoff[]) : [],
      clipboardText: String(r.clipboardText || ''),
      clipboardHistory: Array.isArray(r.clipboardHistory) ? (r.clipboardHistory as Record<string, unknown>[]) : [],
      verificationCode: r.verificationCode ? String(r.verificationCode) : undefined,
    };
  }

  public async getClipboard(): Promise<{ text: string; history: Record<string, unknown>[] }> {
    const r = await this.rpc('clipboard_get');
    return {
      text: String(r.clipboard || r.text || ''),
      history: Array.isArray(r.clipboardHistory) ? (r.clipboardHistory as Record<string, unknown>[]) : [],
    };
  }

  public async setClipboard(text: string, burnAfterRead = false): Promise<Record<string, unknown>> {
    return this.rpc('clipboard_set', { text, burnAfterRead });
  }

  public async readBurnSecret(burnId: string): Promise<Record<string, unknown>> {
    return this.rpc('burn_read', { burnId });
  }

  public async sendHandoffUrl(url: string): Promise<Record<string, unknown>> {
    return this.rpc('handoff_url', { url });
  }

  public async uploadFile(
    file: File,
    opts: {
      relPath?: string;
      spaceId?: string;
      onProgress?: (done: number, total: number, bps: number) => void;
    } = {}
  ): Promise<void> {
    const relPath = opts.relPath || (file as File & { webkitRelativePath?: string }).webkitRelativePath || file.name;
    const total = file.size;
    const started = Date.now();
    let offset = 0;

    if (total === 0) {
      await this.rpc('upload_chunk', {
        relPath,
        spaceId: opts.spaceId || '',
        offset: 0,
        totalBytes: 0,
        dataB64: '',
        final: true,
      });
      opts.onProgress?.(0, 0, 0);
      return;
    }

    // Fast lane: direct multi-channel WebRTC DataChannels for non-space sends (silent fallback to relay)
    if (!opts.spaceId && this.rtc?.isOpen()) {
      const streamId = this.rtcStreamSeq++;
      const startedP2p = this.rtc.sendControl({
        op: 'rtc_file_start',
        streamId,
        relPath,
        fileName: file.name,
        sizeBytes: total,
      });
      if (startedP2p) {
        const ok = await this.rtc.sendFileParallel(streamId, file, 0, (done, sz) => {
          const elapsed = Math.max(0.1, (Date.now() - started) / 1000);
          opts.onProgress?.(done, sz, done / elapsed);
        });
        if (ok) {
          this.rtc.sendControl({ op: 'rtc_file_finish', streamId, sizeBytes: total });
          return;
        }
      }
    }

    while (offset < total) {
      const end = Math.min(total, offset + RELAY_CHUNK_BYTES);
      const buf = new Uint8Array(await file.slice(offset, end).arrayBuffer());
      const isFinal = end >= total;
      const r = await this.rpc(
        'upload_chunk',
        {
          relPath,
          spaceId: opts.spaceId || '',
          offset,
          totalBytes: total,
          dataB64: bytesToBase64(buf),
          final: isFinal,
        },
        45_000
      );
      if (r.ok === false) {
        throw new Error(String(r.error || 'Upload rejected'));
      }
      offset = end;
      const elapsed = Math.max(0.1, (Date.now() - started) / 1000);
      opts.onProgress?.(offset, total, offset / elapsed);
    }
  }

  public async downloadFileToSink(
    params: { offerId?: string; spaceId?: string; relPath?: string; fileName?: string; totalBytes?: number; mime?: string },
    sink: RtcChunkSink,
    onProgress?: (done: number, total: number, bps: number) => void
  ): Promise<{ bytesWritten: number; fileName: string; mime: string }> {
    const started = Date.now();
    let offset = 0;
    let total = Number(params.totalBytes || 0);
    let fileName = params.fileName || 'download.bin';
    let mime = params.mime || 'application/octet-stream';

    // Fast lane: direct WebRTC P2P pull straight into the caller's disk sink (zero full-file RAM buffer!)
    if (this.rtc?.isOpen()) {
      try {
        const pullCtrl = params.offerId
          ? { op: 'rtc_pull_offer', kind: 'offer', offerId: params.offerId, offset: 0, expectedTotal: total }
          : { op: 'rtc_pull_file', kind: 'space', spaceId: params.spaceId || '', path: params.relPath || '', offset: 0, expectedTotal: total };
        const res = await this.rtc.requestPull(pullCtrl, sink, (done, sz) => {
          offset = done;
          if (sz > 0) total = sz;
          const elapsed = Math.max(0.1, (Date.now() - started) / 1000);
          onProgress?.(done, sz || done, done / elapsed);
        });
        return { bytesWritten: res.totalSize || offset, fileName, mime };
      } catch {
        // Silent fallback to pipelined encrypted HTTP relay from byte 0
        offset = 0;
      }
    }

    // Fallback: 4-chunk pipelined encrypted HTTP relay streaming directly into disk sink
    let eof = false;
    while (!eof) {
      const batchOffs: number[] = [];
      for (let i = 0; i < 4; i += 1) {
        const reqOff = offset + i * RELAY_CHUNK_BYTES;
        if (total > 0 && reqOff >= total) break;
        batchOffs.push(reqOff);
      }
      if (batchOffs.length === 0) break;
      const results = await Promise.all(
        batchOffs.map((reqOff) =>
          this.rpc(
            params.offerId ? 'download_offer' : 'download',
            {
              offerId: params.offerId,
              spaceId: params.spaceId,
              path: params.relPath,
              offset: reqOff,
              length: RELAY_CHUNK_BYTES,
            },
            45_000
          ).then((r) => ({ reqOff, r }))
        )
      );
      for (const { reqOff, r } of results) {
        if (r.ok === false) {
          throw new Error(String(r.error || 'Download failed'));
        }
        if (r.name || r.fileName) fileName = String(r.name || r.fileName);
        if (r.mime) mime = String(r.mime);
        if (r.totalSize != null || r.totalBytes != null) total = Number(r.totalSize ?? r.totalBytes ?? total);
        const dataB64 = String(r.dataB64 || '');
        const chunk = dataB64 ? base64ToBytes(dataB64) : new Uint8Array(0);
        if (chunk.byteLength > 0) {
          await sink.write(reqOff, chunk);
        }
        offset = Math.max(offset, reqOff + chunk.byteLength);
        const elapsed = Math.max(0.1, (Date.now() - started) / 1000);
        onProgress?.(offset, total || offset, offset / elapsed);
        if (r.eof === true || r.done === true || chunk.byteLength === 0 || (total > 0 && offset >= total)) {
          eof = true;
          break;
        }
      }
    }

    return { bytesWritten: total || offset, fileName, mime };
  }

  public async downloadFileToBytes(
    params: { offerId?: string; spaceId?: string; relPath?: string },
    onProgress?: (done: number, total: number, bps: number) => void
  ): Promise<{ bytes: Uint8Array; fileName: string; mime: string }> {
    const chunks: { offset: number; data: Uint8Array }[] = [];
    let maxEnd = 0;
    const meta = await this.downloadFileToSink(
      params,
      {
        write: (off, data) => {
          const copy = new Uint8Array(data.byteLength);
          copy.set(data);
          chunks.push({ offset: off, data: copy });
          if (off + copy.byteLength > maxEnd) maxEnd = off + copy.byteLength;
        },
      },
      onProgress
    );
    const out = new Uint8Array(maxEnd);
    for (const c of chunks) out.set(c.data, c.offset);
    return { bytes: out, fileName: meta.fileName, mime: meta.mime };
  }

  public async prepareFolderZip(spaceId: string, sub = ''): Promise<{ offerId: string; fileName: string; sizeBytes: number }> {
    const r = await this.rpc('prepare_folder_zip', { spaceId, sub }, 60_000);
    if (r.ok === false) throw new Error(String(r.error || 'Could not prepare folder ZIP'));
    return {
      offerId: String(r.offerId || ''),
      fileName: String(r.fileName || 'folder.zip'),
      sizeBytes: Number(r.sizeBytes || 0),
    };
  }
}
