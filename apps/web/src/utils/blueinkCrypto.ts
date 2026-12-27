import { x25519 } from '@noble/curves/ed25519.js';
import { chacha20poly1305 } from '@noble/ciphers/chacha.js';
import { blake3 } from '@noble/hashes/blake3.js';
import { bytesToHex, hexToBytes, utf8ToBytes } from '@noble/hashes/utils.js';

const RELAY_MAGIC = new Uint8Array([0x42, 0x49, 0x52, 0x31]); // "BIR1"
const RELAY_NONCE_LEN = 12;
const KDF_CONTEXT = utf8ToBytes('blueink-anywhere-relay-e2ee-v1');
const SAS_CONTEXT = utf8ToBytes('blueink-sas-code-v1');

export interface RelayKeypair {
  secret: Uint8Array;
  pub: Uint8Array;
  pubHex: string;
}

export function deriveVerificationCode(sessionKey: Uint8Array | null | undefined): string {
  if (!sessionKey || sessionKey.length !== 32) return '';
  const digest = blake3(sessionKey, { context: SAS_CONTEXT });
  const hex = bytesToHex(digest.subarray(0, 4)).toUpperCase();
  return `${hex.slice(0, 4)} · ${hex.slice(4, 8)}`;
}

export function sanitizePhrase(raw = ''): string {
  return String(raw || '')
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9-]+/g, '-')
    .replace(/-+/g, '-')
    .replace(/^-|-$/g, '')
    .slice(0, 48);
}

export function normalizeRoomCode(raw = ''): string {
  const s = String(raw || '').trim();
  const digits = s.replace(/\s+/g, '');
  if (/^\d{6}$/.test(digits)) return `pair-${digits}`;
  return sanitizePhrase(s);
}

export function randomBytes(len: number): Uint8Array {
  const out = new Uint8Array(len);
  crypto.getRandomValues(out);
  return out;
}

export function bytesToBase64(bytes: Uint8Array): string {
  let bin = '';
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    bin += String.fromCharCode.apply(null, Array.from(bytes.subarray(i, i + chunk)));
  }
  return btoa(bin);
}

export function base64ToBytes(b64: string): Uint8Array {
  const bin = atob(String(b64 || ''));
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) {
    out[i] = bin.charCodeAt(i);
  }
  return out;
}

export function generateRelayKeypair(): RelayKeypair {
  const utils = x25519.utils as unknown as {
    randomSecretKey?: () => Uint8Array;
    randomPrivateKey?: () => Uint8Array;
  };
  const secret = utils.randomSecretKey
    ? utils.randomSecretKey()
    : utils.randomPrivateKey
    ? utils.randomPrivateKey()
    : randomBytes(32);
  const pub = x25519.getPublicKey(secret);
  return {
    secret,
    pub,
    pubHex: bytesToHex(pub),
  };
}

export function getOrCreatePersistentKeypair(storageKey = 'blueink_mobile_kp_v1'): RelayKeypair {
  try {
    if (typeof localStorage !== 'undefined') {
      const saved = localStorage.getItem(storageKey);
      if (saved && /^[0-9a-f]{64}$/i.test(saved.trim())) {
        const secret = hexToBytes(saved.trim());
        const pub = x25519.getPublicKey(secret);
        return { secret, pub, pubHex: bytesToHex(pub) };
      }
      const kp = generateRelayKeypair();
      localStorage.setItem(storageKey, bytesToHex(kp.secret));
      return kp;
    }
  } catch {
    // ignore storage failures
  }
  return generateRelayKeypair();
}

export function deriveSessionKey(
  mySecretBytes: Uint8Array,
  peerPubHex: string,
  roomPhrase: string
): Uint8Array {
  const peerPub = hexToBytes(String(peerPubHex || '').trim());
  const shared = x25519.getSharedSecret(mySecretBytes, peerPub);
  const phraseBytes = utf8ToBytes(String(roomPhrase || '').trim().toLowerCase());
  const material = new Uint8Array(shared.length + 1 + phraseBytes.length);
  material.set(shared, 0);
  material[shared.length] = 0x7c; // '|'
  material.set(phraseBytes, shared.length + 1);
  return blake3(material, { context: KDF_CONTEXT });
}

export function sealFrameB64(key: Uint8Array, plaintextBytes: Uint8Array): string {
  const nonce = randomBytes(RELAY_NONCE_LEN);
  const ct = chacha20poly1305(key, nonce).encrypt(plaintextBytes);
  const out = new Uint8Array(RELAY_MAGIC.length + RELAY_NONCE_LEN + ct.length);
  out.set(RELAY_MAGIC, 0);
  out.set(nonce, RELAY_MAGIC.length);
  out.set(ct, RELAY_MAGIC.length + RELAY_NONCE_LEN);
  return bytesToBase64(out);
}

export function openFrameB64(key: Uint8Array, b64: string): Uint8Array {
  const raw = base64ToBytes(b64);
  if (raw.length < RELAY_MAGIC.length + RELAY_NONCE_LEN + 16) {
    throw new Error('Truncated encrypted frame');
  }
  for (let i = 0; i < 4; i += 1) {
    if (raw[i] !== RELAY_MAGIC[i]) {
      throw new Error('Invalid encrypted frame header');
    }
  }
  const nonce = raw.subarray(4, 16);
  const ct = raw.subarray(16);
  return chacha20poly1305(key, nonce).decrypt(ct);
}

export function sealJsonB64(key: Uint8Array, obj: Record<string, unknown>): string {
  return sealFrameB64(key, utf8ToBytes(JSON.stringify(obj)));
}

export function openJsonB64<T = Record<string, unknown>>(key: Uint8Array, b64: string): T {
  const plain = openFrameB64(key, b64);
  return JSON.parse(new TextDecoder().decode(plain)) as T;
}
