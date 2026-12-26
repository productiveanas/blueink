/**
 * Plain-HTTP-safe browser capability wrappers so embedded offline hotspot UIs
 * (`http://<LAN_IP>:4310`, where `window.isSecureContext === false`) never throw
 * unhandled permission rejections or break copy/paste workflows.
 */

export function isSecureBrowserContext(): boolean {
  if (typeof window === 'undefined') return false;
  return Boolean(window.isSecureContext);
}

export function canUseMicrophone(): boolean {
  return (
    isSecureBrowserContext() &&
    typeof navigator !== 'undefined' &&
    Boolean(navigator.mediaDevices && typeof navigator.mediaDevices.getUserMedia === 'function')
  );
}

export function canWriteClipboardImage(): boolean {
  return (
    isSecureBrowserContext() &&
    typeof navigator !== 'undefined' &&
    Boolean(navigator.clipboard && typeof navigator.clipboard.write === 'function') &&
    typeof window !== 'undefined' &&
    typeof window.ClipboardItem !== 'undefined'
  );
}

function legacyCopyFallback(text: string): boolean {
  if (typeof document === 'undefined') return false;
  const ta = document.createElement('textarea');
  ta.value = text;
  ta.setAttribute('readonly', '');
  ta.style.position = 'fixed';
  ta.style.top = '-9999px';
  ta.style.left = '-9999px';
  ta.style.opacity = '0';
  document.body.appendChild(ta);
  try {
    ta.focus();
    ta.select();
    ta.setSelectionRange(0, text.length);
    return document.execCommand('copy');
  } catch {
    return false;
  } finally {
    document.body.removeChild(ta);
  }
}

export async function safeCopyText(text: string): Promise<boolean> {
  if (
    isSecureBrowserContext() &&
    typeof navigator !== 'undefined' &&
    navigator.clipboard &&
    typeof navigator.clipboard.writeText === 'function'
  ) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Fall through to execCommand fallback
    }
  }
  return legacyCopyFallback(text);
}

export async function safeReadClipboardText(): Promise<{
  ok: boolean;
  text: string;
  reason?: string;
}> {
  if (
    !isSecureBrowserContext() ||
    typeof navigator === 'undefined' ||
    !navigator.clipboard ||
    typeof navigator.clipboard.readText !== 'function'
  ) {
    return {
      ok: false,
      text: '',
      reason: 'Press Ctrl+V (or long-press Paste) inside the box on plain Wi-Fi connections.',
    };
  }
  try {
    const text = await navigator.clipboard.readText();
    if (!text) {
      return { ok: false, text: '', reason: 'Your clipboard is empty right now.' };
    }
    return { ok: true, text };
  } catch {
    return {
      ok: false,
      text: '',
      reason: 'Clipboard read was blocked. Press Ctrl+V inside the box instead.',
    };
  }
}

export interface WakeLockGuard {
  release: () => Promise<void>;
}

export async function acquireWakeLockSafe(): Promise<WakeLockGuard> {
  if (!isSecureBrowserContext() || typeof navigator === 'undefined') {
    return { release: async () => {} };
  }
  const nav = navigator as Navigator & {
    wakeLock?: { request: (type: 'screen') => Promise<{ release: () => Promise<void> }> };
  };
  if (!nav.wakeLock || typeof nav.wakeLock.request !== 'function') {
    return { release: async () => {} };
  }
  try {
    const sentinel = await nav.wakeLock.request('screen');
    return {
      release: async () => {
        try {
          await sentinel.release();
        } catch {
          // ignore
        }
      },
    };
  } catch {
    return { release: async () => {} };
  }
}
