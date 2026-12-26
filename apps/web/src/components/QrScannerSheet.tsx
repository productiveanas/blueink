import { useEffect, useRef, useState } from 'react';
import jsQR from 'jsqr';
import { Camera, X } from 'lucide-react';

interface QrScannerSheetProps {
  open: boolean;
  onClose: () => void;
  onDetected: (rawText: string) => void;
}

type BarcodeDetectorCtor = new (opts?: { formats?: string[] }) => {
  detect: (src: ImageBitmapSource) => Promise<{ rawValue: string }[]>;
};

export function QrScannerSheet({ open, onClose, onDetected }: QrScannerSheetProps) {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const streamRef = useRef<MediaStream | null>(null);
  const handledRef = useRef(false);
  const [error, setError] = useState('');
  const [hint, setHint] = useState('Point your camera at the QR code on the computer');

  useEffect(() => {
    if (!open) return undefined;
    handledRef.current = false;
    setError('');
    setHint('Point your camera at the QR code on the computer');

    let stopped = false;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let detector: InstanceType<BarcodeDetectorCtor> | null = null;

    const BD = (window as unknown as { BarcodeDetector?: BarcodeDetectorCtor }).BarcodeDetector;
    if (BD) {
      try {
        detector = new BD({ formats: ['qr_code'] });
      } catch {
        detector = null;
      }
    }

    const stopAll = () => {
      stopped = true;
      if (timer) clearTimeout(timer);
      if (streamRef.current) {
        streamRef.current.getTracks().forEach((t) => {
          try { t.stop(); } catch {}
        });
        streamRef.current = null;
      }
    };

    const scanLoop = async () => {
      if (stopped || handledRef.current) return;
      const video = videoRef.current;
      if (video && video.readyState >= 2 && video.videoWidth > 0) {
        try {
          if (detector) {
            const codes = await detector.detect(video);
            const hit = codes.find((c) => c.rawValue)?.rawValue;
            if (hit && !handledRef.current) {
              handledRef.current = true;
              stopAll();
              onDetected(hit);
              return;
            }
          }
          // Pure-JS fallback via jsQR for Android WebViews without BarcodeDetector
          const canvas = canvasRef.current;
          if (canvas) {
            const w = Math.min(640, video.videoWidth);
            const h = Math.round((video.videoHeight / video.videoWidth) * w);
            canvas.width = w;
            canvas.height = h;
            const ctx = canvas.getContext('2d', { willReadFrequently: true });
            if (ctx) {
              ctx.drawImage(video, 0, 0, w, h);
              const img = ctx.getImageData(0, 0, w, h);
              const res = jsQR(img.data, w, h, { inversionAttempts: 'dontInvert' });
              if (res?.data && !handledRef.current) {
                handledRef.current = true;
                stopAll();
                onDetected(res.data);
                return;
              }
            }
          }
        } catch {
          // keep scanning on transient frame errors
        }
      }
      timer = setTimeout(scanLoop, 160);
    };

    (async () => {
      try {
        if (!navigator.mediaDevices?.getUserMedia) {
          setError('Camera is unavailable here. Enter the 6-digit code instead.');
          return;
        }
        const stream = await navigator.mediaDevices.getUserMedia({
          video: { facingMode: { ideal: 'environment' } },
          audio: false,
        });
        if (stopped) {
          stream.getTracks().forEach((t) => t.stop());
          return;
        }
        streamRef.current = stream;
        if (videoRef.current) {
          videoRef.current.srcObject = stream;
          await videoRef.current.play().catch(() => {});
        }
        if (!detector) setHint('Scanning QR code…');
        scanLoop();
      } catch {
        setError('Camera permission was denied. Allow camera access or enter the 6-digit code.');
      }
    })();

    return stopAll;
  }, [open, onDetected]);

  if (!open) return null;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Scan QR code"
      style={{
        position: 'fixed',
        inset: 0,
        zIndex: 200,
        background: '#05080f',
        display: 'flex',
        flexDirection: 'column',
        justifyContent: 'space-between',
        paddingTop: 'env(safe-area-inset-top)',
        paddingBottom: 'env(safe-area-inset-bottom)',
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', padding: '14px 16px' }}>
        <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8, color: '#f8fafc', fontWeight: 700, fontSize: '0.96rem' }}>
          <Camera size={18} color="#60a5fa" />
          <span>Scan QR Code</span>
        </div>
        <button
          type="button"
          onClick={onClose}
          aria-label="Close scanner"
          style={{
            width: 38,
            height: 38,
            borderRadius: 10,
            border: '1px solid rgba(148,163,184,0.3)',
            background: 'rgba(15,23,42,0.8)',
            color: '#f8fafc',
            display: 'inline-flex',
            alignItems: 'center',
            justifyContent: 'center',
          }}
        >
          <X size={18} />
        </button>
      </div>

      <div style={{ position: 'relative', flex: 1, display: 'flex', alignItems: 'center', justifyContent: 'center', overflow: 'hidden' }}>
        <video
          ref={videoRef}
          playsInline
          muted
          style={{ width: '100%', height: '100%', objectFit: 'cover' }}
        />
        <canvas ref={canvasRef} style={{ display: 'none' }} />
        <div
          style={{
            position: 'absolute',
            width: 230,
            height: 230,
            borderRadius: 22,
            border: '2.5px solid #60a5fa',
            boxShadow: '0 0 0 9999px rgba(5,8,15,0.52)',
            pointerEvents: 'none',
          }}
        />
      </div>

      <div style={{ padding: '16px 20px', textAlign: 'center', color: error ? '#fca5a5' : '#cbd5e1', fontSize: '0.84rem', fontWeight: 550 }}>
        {error || hint}
      </div>
    </div>
  );
}
