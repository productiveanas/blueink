export type AcousticBand = 'ultrasonic' | 'audible';

export interface AcousticDetection {
  code: string;
  band: AcousticBand;
}

const BAND_CONFIG: Record<AcousticBand, { baseHz: number; stepHz: number; gain: number }> = {
  ultrasonic: { baseHz: 16500, stepHz: 110, gain: 0.28 },
  audible: { baseHz: 2200, stepHz: 110, gain: 0.16 },
};

const BIN_PREAMBLE_A = 0;
const BIN_PREAMBLE_B = 1;
const BIN_DATA_OFFSET = 2;
const BIN_STOP = 18;
const NUM_BINS = 19;

const SYMBOL_SEC = 0.09; // 90 ms per symbol -> 0.90 s per 10-symbol frame
const FRAME_GAP_SEC = 0.45; // quiet gap between repeated broadcasts
const WINDOW_SEC = 0.064; // inner Goertzel window avoids edge bleed
const HOP_SEC = 0.015; // 15 ms scan step

function crc8(bytes: number[]): number {
  let crc = 0x00;
  for (const b of bytes) {
    crc ^= b & 0xff;
    for (let i = 0; i < 8; i += 1) {
      crc = (crc & 0x80) !== 0 ? ((crc << 1) ^ 0x07) & 0xff : (crc << 1) & 0xff;
    }
  }
  return crc & 0xff;
}

function encodeCodeToSymbols(code6: string): number[] {
  const digits = String(code6 || '').replace(/\D/g, '');
  if (digits.length !== 6) throw new Error('Acoustic code must be exactly 6 digits');
  const n = Number.parseInt(digits, 10);
  const b0 = (n >> 16) & 0x0f;
  const b1 = (n >> 8) & 0xff;
  const b2 = n & 0xff;
  const c = crc8([b0, b1, b2]);
  const nibbles = [
    b0,
    (b1 >> 4) & 0x0f,
    b1 & 0x0f,
    (b2 >> 4) & 0x0f,
    b2 & 0x0f,
    (c >> 4) & 0x0f,
    c & 0x0f,
  ];
  return [BIN_PREAMBLE_A, BIN_PREAMBLE_B, ...nibbles.map((v) => v + BIN_DATA_OFFSET), BIN_STOP];
}

function decodeNibbles(nibbles: number[]): string | null {
  if (nibbles.length !== 7) return null;
  const b0 = nibbles[0] & 0x0f;
  const b1 = ((nibbles[1] & 0x0f) << 4) | (nibbles[2] & 0x0f);
  const b2 = ((nibbles[3] & 0x0f) << 4) | (nibbles[4] & 0x0f);
  const gotCrc = ((nibbles[5] & 0x0f) << 4) | (nibbles[6] & 0x0f);
  if (crc8([b0, b1, b2]) !== gotCrc) return null;
  const num = (b0 << 16) | (b1 << 8) | b2;
  if (num < 0 || num > 999999) return null;
  return String(num).padStart(6, '0');
}

export function encodeCodeToPcm(
  code6: string,
  sampleRate = 48000,
  band: AcousticBand = 'ultrasonic',
  includeGap = true
): Float32Array {
  const cfg = BAND_CONFIG[band];
  const symbols = encodeCodeToSymbols(code6);
  const symSamples = Math.round(sampleRate * SYMBOL_SEC);
  const gapSamples = includeGap ? Math.round(sampleRate * FRAME_GAP_SEC) : 0;
  const out = new Float32Array(symbols.length * symSamples + gapSamples);
  const fade = Math.max(16, Math.round(sampleRate * 0.008));

  for (let s = 0; s < symbols.length; s += 1) {
    const freq = cfg.baseHz + symbols[s] * cfg.stepHz;
    const omega = (2 * Math.PI * freq) / sampleRate;
    const start = s * symSamples;
    for (let i = 0; i < symSamples; i += 1) {
      let env = 1;
      if (i < fade) env = 0.5 - 0.5 * Math.cos((Math.PI * i) / fade);
      else if (i >= symSamples - fade) {
        env = 0.5 - 0.5 * Math.cos((Math.PI * (symSamples - 1 - i)) / fade);
      }
      out[start + i] = Math.sin(omega * i) * env * cfg.gain;
    }
  }
  return out;
}

function goertzelPower(samples: Float32Array, offset: number, len: number, freq: number, sampleRate: number): number {
  const coeff = 2 * Math.cos((2 * Math.PI * freq) / sampleRate);
  let q0 = 0;
  let q1 = 0;
  let q2 = 0;
  for (let i = 0; i < len; i += 1) {
    const w = 0.5 - 0.5 * Math.cos((2 * Math.PI * i) / (len - 1));
    q0 = coeff * q1 - q2 + samples[offset + i] * w;
    q2 = q1;
    q1 = q0;
  }
  return q1 * q1 + q2 * q2 - q1 * q2 * coeff;
}

function analyzeBand(samples: Float32Array, sampleRate: number, band: AcousticBand): string | null {
  const cfg = BAND_CONFIG[band];
  if (cfg.baseHz + (NUM_BINS - 1) * cfg.stepHz >= sampleRate * 0.49) return null;

  const winLen = Math.round(sampleRate * WINDOW_SEC);
  const hopLen = Math.round(sampleRate * HOP_SEC);
  const symHops = Math.round(SYMBOL_SEC / HOP_SEC); // 6
  const numSymbols = 10;
  const totalNeed = (numSymbols - 1) * symHops + 1;
  const numFrames = Math.floor((samples.length - winLen) / hopLen) + 1;
  if (numFrames < totalNeed) return null;

  const energies = new Float32Array(numFrames * NUM_BINS);
  const bestBin = new Int8Array(numFrames);
  const bestRatio = new Float32Array(numFrames);
  const tmp = new Float32Array(NUM_BINS);

  for (let f = 0; f < numFrames; f += 1) {
    const off = f * hopLen;
    let maxVal = 0;
    let maxIdx = 0;
    let sumOther = 0;
    for (let b = 0; b < NUM_BINS; b += 1) {
      const p = goertzelPower(samples, off, winLen, cfg.baseHz + b * cfg.stepHz, sampleRate);
      tmp[b] = p;
      energies[f * NUM_BINS + b] = p;
      if (p > maxVal) {
        maxVal = p;
        maxIdx = b;
      }
      sumOther += p;
    }
    const avgOther = Math.max(1e-12, (sumOther - maxVal) / (NUM_BINS - 1));
    bestBin[f] = maxIdx;
    bestRatio[f] = maxVal > 1e-4 ? maxVal / avgOther : 0;
  }

  for (let start = 0; start <= numFrames - totalNeed; start += 1) {
    if (bestBin[start] !== BIN_PREAMBLE_A || bestRatio[start] < 4.0) continue;

    // Pick best alignment center around `start` using Preamble A + Preamble B energy
    let bestStart = start;
    let bestScore = -1;
    const lo = Math.max(0, start - 2);
    const hi = Math.min(numFrames - totalNeed, start + 2);
    for (let s = lo; s <= hi; s += 1) {
      if (bestBin[s] !== BIN_PREAMBLE_A) continue;
      if (bestBin[s + symHops] !== BIN_PREAMBLE_B) continue;
      const score = energies[s * NUM_BINS + BIN_PREAMBLE_A] + energies[(s + symHops) * NUM_BINS + BIN_PREAMBLE_B];
      if (score > bestScore) {
        bestScore = score;
        bestStart = s;
      }
    }
    if (bestScore <= 0) continue;

    const stopIdx = bestStart + (numSymbols - 1) * symHops;
    if (bestBin[stopIdx] !== BIN_STOP || bestRatio[stopIdx] < 3.0) continue;

    const nibbles: number[] = [];
    let valid = true;
    for (let k = 0; k < 7; k += 1) {
      const idx = bestStart + (k + 2) * symHops;
      const bin = bestBin[idx];
      if (bin < BIN_DATA_OFFSET || bin >= BIN_STOP || bestRatio[idx] < 2.8) {
        valid = false;
        break;
      }
      nibbles.push(bin - BIN_DATA_OFFSET);
    }
    if (!valid) continue;
    const decoded = decodeNibbles(nibbles);
    if (decoded) return decoded;
  }
  return null;
}

export function decodePcmBuffer(samples: Float32Array, sampleRate = 48000): AcousticDetection | null {
  const ultra = analyzeBand(samples, sampleRate, 'ultrasonic');
  if (ultra) return { code: ultra, band: 'ultrasonic' };
  const aud = analyzeBand(samples, sampleRate, 'audible');
  if (aud) return { code: aud, band: 'audible' };
  return null;
}

export interface AcousticBroadcaster {
  stop: () => void;
}

export function createUnlockedAudioContext(): AudioContext | null {
  const AudioCtx =
    window.AudioContext ||
    (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext;
  if (!AudioCtx) return null;
  try {
    const ctx = new AudioCtx();
    if (ctx.state === 'suspended') {
      ctx.resume().catch(() => {});
    }
    return ctx;
  } catch {
    return null;
  }
}

export async function startAcousticBroadcast(
  code6: string,
  band: AcousticBand = 'ultrasonic',
  existingCtx: AudioContext | null = null
): Promise<AcousticBroadcaster> {
  const AudioCtx =
    window.AudioContext ||
    (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext;
  if (!AudioCtx && !existingCtx) throw new Error('Audio playback is not supported in this browser.');
  const ctx = existingCtx && existingCtx.state !== 'closed' ? existingCtx : new AudioCtx();
  try {
    if (ctx.state === 'suspended') {
      await ctx.resume();
    }
    if (ctx.state !== 'running') {
      throw new Error('Audio playback was blocked by the system. Try again with sound unmuted.');
    }
    const pcm = encodeCodeToPcm(code6, ctx.sampleRate, band, true);
    const buf = ctx.createBuffer(1, pcm.length, ctx.sampleRate);
    buf.getChannelData(0).set(pcm);
    const src = ctx.createBufferSource();
    src.buffer = buf;
    src.loop = true;
    src.connect(ctx.destination);
    src.start();
    return {
      stop: () => {
        try { src.stop(); } catch {}
        try { src.disconnect(); } catch {}
        try { ctx.close(); } catch {}
      },
    };
  } catch (err) {
    try { ctx.close(); } catch {}
    throw err;
  }
}

export interface AcousticListenerOptions {
  onDetected: (detection: AcousticDetection) => void;
  onLevel?: (level: number) => void;
  onError?: (message: string) => void;
  timeoutMs?: number;
}

export interface AcousticListener {
  stop: () => void;
}

export async function startAcousticListener({
  onDetected,
  onLevel,
  onError,
  timeoutMs = 15000,
}: AcousticListenerOptions): Promise<AcousticListener> {
  if (!navigator.mediaDevices?.getUserMedia) {
    onError?.('Microphone access is not available on this device.');
    return { stop: () => {} };
  }

  let stream: MediaStream;
  try {
    stream = await navigator.mediaDevices.getUserMedia({
      audio: {
        echoCancellation: false,
        noiseSuppression: false,
        autoGainControl: false,
      },
    });
  } catch {
    onError?.('Allow microphone permission to detect a nearby device.');
    return { stop: () => {} };
  }

  const AudioCtx =
    window.AudioContext ||
    (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext;
  const ctx = new AudioCtx();
  if (ctx.state === 'suspended') {
    await ctx.resume().catch(() => {});
  }

  const source = ctx.createMediaStreamSource(stream);
  const processor = ctx.createScriptProcessor(4096, 1, 1);
  const ringLen = Math.round(ctx.sampleRate * 2.4);
  const ring = new Float32Array(ringLen);
  let writePos = 0;
  let filled = 0;
  let stopped = false;

  const stop = () => {
    if (stopped) return;
    stopped = true;
    clearInterval(scanTimer);
    clearTimeout(timeoutTimer);
    try { processor.disconnect(); } catch {}
    try { source.disconnect(); } catch {}
    stream.getTracks().forEach((t) => t.stop());
    try { ctx.close(); } catch {}
  };

  processor.onaudioprocess = (ev) => {
    if (stopped) return;
    const input = ev.inputBuffer.getChannelData(0);
    let peak = 0;
    for (let i = 0; i < input.length; i += 1) {
      const v = input[i];
      ring[writePos] = v;
      writePos = (writePos + 1) % ringLen;
      const av = Math.abs(v);
      if (av > peak) peak = av;
    }
    filled = Math.min(ringLen, filled + input.length);
    onLevel?.(Math.min(1, peak * 3.5));
  };

  source.connect(processor);
  processor.connect(ctx.destination);

  const scanTimer = window.setInterval(() => {
    if (stopped || filled < Math.round(ctx.sampleRate * 1.0)) return;
    const linear = new Float32Array(filled);
    const startIdx = (writePos - filled + ringLen) % ringLen;
    for (let i = 0; i < filled; i += 1) {
      linear[i] = ring[(startIdx + i) % ringLen];
    }
    const found = decodePcmBuffer(linear, ctx.sampleRate);
    if (found) {
      stop();
      onDetected(found);
    }
  }, 240);

  const timeoutTimer = window.setTimeout(() => {
    if (!stopped) {
      stop();
      onError?.('No nearby device detected. Try Soft Chime or move closer.');
    }
  }, timeoutMs);

  return { stop };
}
