import { chacha20poly1305 } from '@noble/ciphers/chacha.js';
import { bytesToBase64, base64ToBytes, randomBytes, sealJsonB64, openJsonB64 } from './blueinkCrypto';

export const BIH1_MAGIC = new Uint8Array([0x42, 0x49, 0x48, 0x31]); // "BIH1"
export const BIH1_HEADER_LEN = 20;
export const BIH1_DEFAULT_CHUNK_SIZE = 1024 * 1024; // 1 MiB
export const BIH1_TAG_LEN = 16;

function writeU32BE(out: Uint8Array, off: number, val: number) {
  out[off] = (val >>> 24) & 0xff;
  out[off + 1] = (val >>> 16) & 0xff;
  out[off + 2] = (val >>> 8) & 0xff;
  out[off + 3] = val & 0xff;
}

function readU32BE(buf: Uint8Array, off: number): number {
  return ((buf[off] << 24) | (buf[off + 1] << 16) | (buf[off + 2] << 8) | buf[off + 3]) >>> 0;
}

function writeU64BE(out: Uint8Array, off: number, val: bigint) {
  for (let i = 7; i >= 0; i -= 1) {
    out[off + i] = Number(val & 0xffn);
    val >>= 8n;
  }
}

function readU64BE(buf: Uint8Array, off: number): bigint {
  let v = 0n;
  for (let i = 0; i < 8; i += 1) {
    v = (v << 8n) | BigInt(buf[off + i]);
  }
  return v;
}

function buildChunkNonce(saltPrefix: Uint8Array, chunkIdx: bigint): Uint8Array {
  const nonce = new Uint8Array(12);
  nonce.set(saltPrefix.subarray(0, 4), 0);
  const base = readU64BE(saltPrefix, 4);
  writeU64BE(nonce, 4, base ^ chunkIdx);
  return nonce;
}

function buildChunkAad(chunkIdx: bigint, isFinal: boolean): Uint8Array {
  const aad = new Uint8Array(13);
  aad.set(BIH1_MAGIC, 0);
  writeU64BE(aad, 4, chunkIdx);
  aad[12] = isFinal ? 1 : 0;
  return aad;
}

export function generateHoldKey(): Uint8Array {
  return randomBytes(32);
}

export function toBase64Url(bytes: Uint8Array): string {
  return bytesToBase64(bytes).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

export function fromBase64Url(str: string): Uint8Array {
  const s = String(str || '').replace(/-/g, '+').replace(/_/g, '/');
  const pad = s.length % 4 === 0 ? '' : '='.repeat(4 - (s.length % 4));
  return base64ToBytes(s + pad);
}

export function encryptedHoldSize(plainLen: number, chunkSize = BIH1_DEFAULT_CHUNK_SIZE): number {
  const cs = Math.max(1, chunkSize);
  const chunks = plainLen === 0 ? 1 : Math.ceil(plainLen / cs);
  return BIH1_HEADER_LEN + plainLen + chunks * (4 + BIH1_TAG_LEN);
}

export interface HoldManifestItem {
  id: string;
  kind: 'file' | 'folder' | 'text' | 'url';
  name: string;
  relPath: string;
  sizeBytes: number;
  mime?: string;
  blobId?: string;
  fileDekB64?: string;
  text?: string;
  url?: string;
}

export interface HoldManifest {
  version: number;
  label: string;
  senderName: string;
  createdUnix: number;
  expiresUnix?: number;
  burnAfterRead?: boolean;
  items: HoldManifestItem[];
}

export function sealHoldManifest(key: Uint8Array, manifest: HoldManifest): string {
  return sealJsonB64(key, manifest as unknown as Record<string, unknown>);
}

export function openHoldManifest(key: Uint8Array, b64: string): HoldManifest {
  return openJsonB64<HoldManifest>(key, b64);
}

/**
 * Encrypts a Blob/File into a streaming BIH1 chunked AEAD Blob (1 MiB chunks).
 * Keeps peak RAM tiny even on 50 MiB packages on mobile WebViews.
 */
export async function encryptHoldFileToBlob(
  fileDek: Uint8Array,
  blob: Blob,
  chunkSize = BIH1_DEFAULT_CHUNK_SIZE,
  saltOverride?: Uint8Array,
  onProgress?: (done: number, total: number) => void
): Promise<Blob> {
  const saltPrefix = saltOverride && saltOverride.length === 12 ? saltOverride : randomBytes(12);
  const header = new Uint8Array(BIH1_HEADER_LEN);
  header.set(BIH1_MAGIC, 0);
  writeU32BE(header, 4, chunkSize);
  header.set(saltPrefix, 8);

  const parts: BlobPart[] = [header];
  const total = blob.size;
  const numChunks = total === 0 ? 1 : Math.ceil(total / chunkSize);

  for (let i = 0; i < numChunks; i += 1) {
    const start = i * chunkSize;
    const end = Math.min(total, start + chunkSize);
    const plain = total === 0 ? new Uint8Array(0) : new Uint8Array(await blob.slice(start, end).arrayBuffer());
    const isFinal = i === numChunks - 1;
    const idx = BigInt(i);
    const nonce = buildChunkNonce(saltPrefix, idx);
    const aad = buildChunkAad(idx, isFinal);
    const ct = chacha20poly1305(fileDek, nonce, aad).encrypt(plain);
    const lenBuf = new Uint8Array(4);
    writeU32BE(lenBuf, 0, ct.length);
    parts.push(lenBuf, ct as unknown as Uint8Array<ArrayBuffer>);
    onProgress?.(end, total);
  }
  return new Blob(parts, { type: 'application/octet-stream' });
}

/**
 * Streams and decrypts a BIH1 Response body chunk-by-chunk, invoking `onChunk(plainBytes, offset)`
 * without buffering the entire encrypted or plaintext file in memory.
 */
export async function decryptHoldStreamReader(
  fileDek: Uint8Array,
  stream: ReadableStream<Uint8Array>,
  onChunk: (plain: Uint8Array, offset: number) => Promise<void> | void
): Promise<number> {
  const reader = stream.getReader();
  let buf = new Uint8Array(0);
  let eof = false;

  const append = (chunk: Uint8Array) => {
    const next = new Uint8Array(buf.length + chunk.length);
    next.set(buf, 0);
    next.set(chunk, buf.length);
    buf = next;
  };

  const ensureBytes = async (n: number): Promise<boolean> => {
    while (buf.length < n && !eof) {
      const { value, done } = await reader.read();
      if (done) {
        eof = true;
      } else if (value && value.length > 0) {
        append(value);
      }
    }
    return buf.length >= n;
  };

  const takeBytes = (n: number): Uint8Array => {
    const slice = buf.slice(0, n);
    buf = buf.slice(n);
    return slice;
  };

  if (!(await ensureBytes(BIH1_HEADER_LEN))) {
    throw new Error('Truncated BIH1 header');
  }
  const header = takeBytes(BIH1_HEADER_LEN);
  for (let i = 0; i < 4; i += 1) {
    if (header[i] !== BIH1_MAGIC[i]) throw new Error('Invalid BIH1 magic header');
  }
  const chunkSize = readU32BE(header, 4);
  if (chunkSize === 0 || chunkSize > 16 * 1024 * 1024) {
    throw new Error('Invalid BIH1 chunk size');
  }
  const saltPrefix = header.slice(8, 20);
  const maxCtLen = chunkSize + BIH1_TAG_LEN;

  const readFrame = async (): Promise<Uint8Array | null> => {
    const hasLen = await ensureBytes(4);
    if (!hasLen) {
      if (buf.length === 0) return null;
      throw new Error('Truncated BIH1 chunk length');
    }
    const ctLen = readU32BE(takeBytes(4), 0);
    if (ctLen < BIH1_TAG_LEN || ctLen > maxCtLen) {
      throw new Error('Invalid BIH1 chunk length');
    }
    if (!(await ensureBytes(ctLen))) {
      throw new Error('Truncated BIH1 chunk payload');
    }
    return takeBytes(ctLen);
  };

  let curCt = await readFrame();
  if (!curCt) throw new Error('BIH1 stream contains no chunks');

  let chunkIdx = 0n;
  let offset = 0;
  while (curCt) {
    const nextCt = await readFrame();
    const isFinal = nextCt === null;
    const nonce = buildChunkNonce(saltPrefix, chunkIdx);
    const aad = buildChunkAad(chunkIdx, isFinal);
    const plain = chacha20poly1305(fileDek, nonce, aad).decrypt(curCt);
    await onChunk(plain, offset);
    offset += plain.length;
    curCt = nextCt;
    chunkIdx += 1n;
  }
  return offset;
}

export async function decryptHoldBytes(fileDek: Uint8Array, bytes: Uint8Array): Promise<Uint8Array> {
  const chunks: Uint8Array[] = [];
  let total = 0;
  const stream = new ReadableStream<Uint8Array>({
    start(ctrl) {
      ctrl.enqueue(bytes);
      ctrl.close();
    },
  });
  await decryptHoldStreamReader(fileDek, stream, (plain) => {
    chunks.push(plain);
    total += plain.length;
  });
  const out = new Uint8Array(total);
  let pos = 0;
  for (const c of chunks) {
    out.set(c, pos);
    pos += c.length;
  }
  return out;
}
