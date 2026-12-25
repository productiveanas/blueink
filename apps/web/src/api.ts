import type {
  AnywhereStatus,
  DaemonStatus,
  FileEntry,
  NetworkAdapter,
  PendingConsentRequest,
  SharedSpace,
  ShareLinkItem,
  SpacePermission,
} from './types';

declare global {
  interface Window {
    __TAURI_INTERNALS__?: {
      invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
    };
  }
}

let apiBase = '';

export function isTauriDesktop(): boolean {
  return Boolean(typeof window !== 'undefined' && window.__TAURI_INTERNALS__?.invoke);
}

export async function initApiBase(): Promise<void> {
  if (!isTauriDesktop()) {
    apiBase = '';
    return;
  }
  try {
    const info = (await window.__TAURI_INTERNALS__!.invoke('get_daemon_info')) as {
      apiBase?: string;
    };
    if (info?.apiBase) {
      apiBase = info.apiBase.replace(/\/$/, '');
    }
  } catch {
    apiBase = 'http://127.0.0.1:4310';
  }
}

export function getApiBase(): string {
  return apiBase;
}

export function apiUrl(path: string): string {
  return `${apiBase}${path}`;
}

export async function pickNativeFolder(): Promise<string | null> {
  if (!isTauriDesktop()) return null;
  try {
    const res = await window.__TAURI_INTERNALS__!.invoke('pick_folder');
    return typeof res === 'string' && res.trim() ? res : null;
  } catch {
    return null;
  }
}

async function reqJson<T>(path: string, init?: RequestInit): Promise<{ status: number; data: T }> {
  const res = await fetch(apiUrl(path), {
    credentials: 'include',
    ...init,
    headers: {
      'Content-Type': 'application/json',
      ...(init?.headers || {}),
    },
  });
  const data = (await res.json().catch(() => ({}))) as T;
  return { status: res.status, data };
}

export const api = {
  getStatus: (space?: string, sub?: string) => {
    const qs = new URLSearchParams();
    if (space) qs.set('space', space);
    if (sub) qs.set('sub', sub);
    const q = qs.toString();
    return reqJson<DaemonStatus>(`/api/status${q ? `?${q}` : ''}`);
  },
  getFiles: (space?: string, sub?: string) => {
    const qs = new URLSearchParams();
    if (space) qs.set('space', space);
    if (sub) qs.set('sub', sub);
    return reqJson<{ ok: boolean; spaceId: string; permission: SpacePermission; currentSub: string; files: FileEntry[] }>(
      `/api/files?${qs.toString()}`
    );
  },
  deleteFile: (space: string, path: string) =>
    reqJson<{ ok: boolean; error?: string }>(
      `/api/files?space=${encodeURIComponent(space)}&path=${encodeURIComponent(path)}`,
      { method: 'DELETE' }
    ),
  getNetwork: () =>
    reqJson<{
      ok: boolean;
      activeIp: string;
      port: number;
      isDefaultHttpPort: boolean;
      localPhrase: string;
      mdnsUrl: string;
      lanUrl: string;
      adapters: NetworkAdapter[];
      firewall: { platform: string; status: string; rule_name: string; message: string };
    }>('/api/network'),
  selectAdapter: (ip: string) =>
    reqJson<{ ok: boolean; activeIp: string; lanUrl: string; mdnsUrl: string }>('/api/network/select', {
      method: 'POST',
      body: JSON.stringify({ ip }),
    }),
  allowFirewall: () =>
    reqJson<{ ok: boolean; message?: string; error?: string }>('/api/network/firewall', { method: 'POST' }),
  shufflePhrase: () =>
    reqJson<{ ok: boolean; localPhrase: string; mdnsUrl: string }>('/api/phrase/shuffle', { method: 'POST' }),
  setPhrase: (phrase: string) =>
    reqJson<{ ok: boolean; localPhrase: string; mdnsUrl: string }>('/api/phrase/set', {
      method: 'POST',
      body: JSON.stringify({ phrase }),
    }),
  connectByWord: (word: string) =>
    reqJson<{ ok: boolean; method?: string; url?: string; mdnsUrl?: string; deviceName?: string; error?: string }>(
      '/api/connect/word',
      { method: 'POST', body: JSON.stringify({ word }) }
    ),
  pairWithPin: (pin: string) =>
    reqJson<{ ok: boolean; error?: string }>('/api/pair', {
      method: 'POST',
      body: JSON.stringify({ pin }),
    }),
  rotatePin: () => reqJson<{ ok: boolean; pairPin: string }>('/api/pin/rotate', { method: 'POST' }),
  revokeSessions: () => reqJson<{ ok: boolean; revoked: number }>('/api/sessions/revoke', { method: 'POST' }),
  requestPair: (deviceName: string, osLabel: string, mode: 'pair' | 'transfer' = 'pair', summary = '') =>
    reqJson<{ ok: boolean; reqId: string; status: string }>('/api/pair/request', {
      method: 'POST',
      body: JSON.stringify({ deviceName, osLabel, mode, summary }),
    }),
  pollPair: (reqId: string) =>
    reqJson<{ ok: boolean; status: 'pending' | 'accepted' | 'declined' | 'expired' }>(`/api/pair/poll/${reqId}`),
  getPendingConsent: () =>
    reqJson<{ ok: boolean; pending: PendingConsentRequest[] }>('/api/pair/pending'),
  respondConsent: (reqId: string, accept: boolean) =>
    reqJson<{ ok: boolean; status: string }>('/api/pair/respond', {
      method: 'POST',
      body: JSON.stringify({ reqId, accept }),
    }),
  createSpace: (name: string, rootPath: string, permission: SpacePermission) =>
    reqJson<{ ok: boolean; space?: SharedSpace; spaces?: SharedSpace[]; error?: string }>('/api/spaces', {
      method: 'POST',
      body: JSON.stringify({ name, rootPath, permission }),
    }),
  updateSpace: (id: string, patch: { name?: string; permission?: SpacePermission }) =>
    reqJson<{ ok: boolean; space?: SharedSpace; error?: string }>(`/api/spaces/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(patch),
    }),
  deleteSpace: (id: string) =>
    reqJson<{ ok: boolean; spaces?: SharedSpace[]; error?: string }>(`/api/spaces/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  getShareLinks: () => reqJson<{ ok: boolean; links: ShareLinkItem[] }>('/api/share-links'),
  createShareLink: (payload: {
    spaceId: string;
    relPath: string;
    permission: SpacePermission;
    pin?: string;
    expiresIn?: string;
  }) =>
    reqJson<{ ok: boolean; code: string; url: string; ipUrl: string; error?: string }>('/api/share-links', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  deleteShareLink: (code: string) =>
    reqJson<{ ok: boolean }>(`/api/share-links/${encodeURIComponent(code)}`, { method: 'DELETE' }),
  getShareMeta: (code: string) =>
    reqJson<{
      ok: boolean;
      code: string;
      spaceName: string;
      relPath: string;
      permission: SpacePermission;
      requiresPin: boolean;
      expiresUnix: number | null;
      deviceName: string;
      error?: string;
    }>(`/api/share/${encodeURIComponent(code)}/meta`),
  unlockShare: (code: string, pin: string) =>
    reqJson<{ ok: boolean; spaceId: string; relPath: string; permission: SpacePermission; error?: string }>(
      `/api/share/${encodeURIComponent(code)}/unlock`,
      { method: 'POST', body: JSON.stringify({ pin }) }
    ),
  toggleAnywhere: (enabled: boolean) =>
    reqJson<{ ok: boolean; anywhere: AnywhereStatus }>('/api/anywhere/toggle', {
      method: 'POST',
      body: JSON.stringify({ enabled }),
    }),
  shuffleAnywhere: () =>
    reqJson<{ ok: boolean; anywhere: AnywhereStatus }>('/api/anywhere/shuffle', { method: 'POST' }),
  updateAnywherePhrase: (phrase: string, relayUrl?: string) =>
    reqJson<{ ok: boolean; anywhere: AnywhereStatus }>('/api/anywhere/phrase', {
      method: 'POST',
      body: JSON.stringify({ phrase, relayUrl }),
    }),
  sendClipboard: (text: string) =>
    reqJson<{ ok: boolean; clipboard: string }>('/api/clipboard', {
      method: 'POST',
      body: JSON.stringify({ text }),
    }),
  getManifest: (space: string, relPath: string) =>
    reqJson<{ root_blake3_hex?: string; total_bytes?: number; blake3?: string; file_blake3?: string }>(
      `/api/manifest?space=${encodeURIComponent(space)}&path=${encodeURIComponent(relPath)}`
    ),
  logout: () => reqJson<{ ok: boolean }>('/api/logout', { method: 'POST' }),
};

export function uploadFileWithProgress(
  file: File,
  spaceId: string,
  relPath: string,
  onProgress: (loaded: number, speedBps: number) => void,
  onXhr: (xhr: XMLHttpRequest) => void
): Promise<{ ok: boolean; blake3?: string; error?: string }> {
  return new Promise((resolve) => {
    const xhr = new XMLHttpRequest();
    onXhr(xhr);
    const qs = new URLSearchParams({ space: spaceId, relPath });
    xhr.open('POST', apiUrl(`/api/upload?${qs.toString()}`), true);
    xhr.withCredentials = true;
    const startTime = performance.now();
    xhr.upload.onprogress = (ev) => {
      if (ev.lengthComputable) {
        const elapsed = Math.max(0.05, (performance.now() - startTime) / 1000);
        onProgress(ev.loaded, ev.loaded / elapsed);
      }
    };
    xhr.onload = () => {
      try {
        const j = JSON.parse(xhr.responseText || '{}');
        if (xhr.status >= 200 && xhr.status < 300 && j.ok) {
          resolve({ ok: true, blake3: j.blake3 });
        } else {
          resolve({ ok: false, error: j.error || `Upload failed (${xhr.status})` });
        }
      } catch {
        resolve({ ok: false, error: `Upload failed (${xhr.status})` });
      }
    };
    xhr.onerror = () => resolve({ ok: false, error: 'Network error during upload' });
    xhr.onabort = () => resolve({ ok: false, error: 'Cancelled' });
    xhr.send(file);
  });
}
