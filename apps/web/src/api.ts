import type {
  AutomationHook,
  BleNearbyPeer,
  ClipboardAutoSyncStatus,
  ClipboardEntry,
  DaemonStatus,
  FileEntry,
  NetworkAdapter,
  OutboxPackage,
  PairedDevice,
  PendingConsentRequest,
  SharedSpace,
  ShareLinkItem,
  SpacePermission,
  SyncRule,
  TapLinkInfo,
  UpdateInfo,
} from './types';

declare global {
  interface Window {
    __TAURI_INTERNALS__?: {
      invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
    };
    __TAURI__?: {
      event?: {
        listen: (event: string, handler: (ev: { payload: unknown }) => void) => Promise<() => void>;
      };
    };
    BlueInkAndroid?: {
      isAndroidApp: () => boolean;
      getDeviceName?: () => string;
      getAppVersion?: () => string;
      pickFolderAndSend: (deviceId: string) => void;
      pickFolderAndPush?: (targetJson: string) => void;
      takePendingSharedItems: () => string;
      startTransferForeground: (title: string, body: string) => void;
      updateTransferForeground: (title: string, body: string, progress: number) => void;
      stopTransferForeground: () => void;
      saveToPublicDownloads?: (sourcePath: string, fileName: string, mime: string) => string;
      saveBase64ToDownloads?: (fileName: string, mime: string, dataB64: string) => string;
      downloadLanUrlToDownloads?: (txId: string, localProxyUrl: string, fileName: string, mime: string, expectedBytes: number) => void;
      beginDownloadStream?: (fileName: string, mime: string) => string;
      writeDownloadChunkB64?: (streamId: string, offset: number, dataB64: string) => boolean;
      finishDownloadStream?: (streamId: string, fileName: string, mime: string) => string;
      abortDownloadStream?: (streamId: string) => void;
      openSavedFile?: (uriOrPath: string, mime: string) => boolean;
      downloadAndInstallUpdate?: (apkUrl: string, expectedSha256: string, version: string) => void;
      isBleSupported?: () => boolean;
      startBleProximity?: (pairCode: string, fingerprintHex: string) => boolean;
      stopBleProximity?: () => void;
      openExternalUrl: (url: string) => boolean;
      pickFilesForOutbox?: (packageId: string) => void;
      pickFolderForOutbox?: (packageId: string) => void;
      cleanupOutboxStage?: (packageId: string) => void;
      showNativeNotification?: (title: string, body: string) => void;
    };
    __blueinkHandleBack?: () => boolean;
  }
}

let apiBase = '';

export function isAndroidApp(): boolean {
  try {
    return Boolean(typeof window !== 'undefined' && window.BlueInkAndroid?.isAndroidApp?.());
  } catch {
    return false;
  }
}

export function isTauriDesktop(): boolean {
  return Boolean(typeof window !== 'undefined' && window.__TAURI_INTERNALS__?.invoke && !isAndroidApp());
}

export function isTauriShell(): boolean {
  return Boolean(typeof window !== 'undefined' && window.__TAURI_INTERNALS__?.invoke);
}

export async function openExternalSafeUrl(url: string): Promise<boolean> {
  const s = url.trim();
  if (!/^https?:\/\/\S+$/i.test(s)) return false;
  if (isAndroidApp() && window.BlueInkAndroid?.openExternalUrl) {
    return window.BlueInkAndroid.openExternalUrl(s);
  }
  if (isTauriDesktop() && window.__TAURI_INTERNALS__?.invoke) {
    try {
      await window.__TAURI_INTERNALS__.invoke('open_handoff_url', { url: s });
      return true;
    } catch {
      return false;
    }
  }
  window.open(s, '_blank', 'noopener,noreferrer');
  return true;
}

export async function initApiBase(): Promise<void> {
  if (!isTauriShell()) {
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

export async function pickNativeFiles(): Promise<string[]> {
  if (!isTauriDesktop()) return [];
  try {
    const res = await window.__TAURI_INTERNALS__!.invoke('pick_files');
    return Array.isArray(res) ? res.filter((x): x is string => typeof x === 'string' && x.length > 0) : [];
  } catch {
    return [];
  }
}

export async function takePendingSendPaths(): Promise<string[]> {
  if (!isTauriDesktop()) return [];
  try {
    const res = await window.__TAURI_INTERNALS__!.invoke('take_pending_send_paths');
    return Array.isArray(res) ? res.filter((x): x is string => typeof x === 'string' && x.length > 0) : [];
  } catch {
    return [];
  }
}

export async function getAutostart(): Promise<boolean> {
  if (!isTauriDesktop()) return false;
  try {
    return Boolean(await window.__TAURI_INTERNALS__!.invoke('get_autostart'));
  } catch {
    return false;
  }
}

export async function setAutostart(enabled: boolean): Promise<boolean> {
  if (!isTauriDesktop()) return false;
  try {
    return Boolean(await window.__TAURI_INTERNALS__!.invoke('set_autostart', { enabled }));
  } catch {
    return false;
  }
}

export async function getClipboardAutoSync(): Promise<ClipboardAutoSyncStatus> {
  if (!isTauriDesktop()) return { enabled: false, paused: false };
  try {
    const res = (await window.__TAURI_INTERNALS__!.invoke('get_clipboard_autosync')) as ClipboardAutoSyncStatus;
    return res || { enabled: false, paused: false };
  } catch {
    return { enabled: false, paused: false };
  }
}

export async function setClipboardAutoSync(enabled: boolean): Promise<ClipboardAutoSyncStatus> {
  if (!isTauriDesktop()) return { enabled: false, paused: false };
  try {
    const res = (await window.__TAURI_INTERNALS__!.invoke('set_clipboard_autosync', { enabled })) as ClipboardAutoSyncStatus;
    return res || { enabled, paused: false };
  } catch {
    return { enabled: false, paused: false };
  }
}

export async function setClipboardAutoSyncPaused(paused: boolean): Promise<ClipboardAutoSyncStatus> {
  if (!isTauriDesktop()) return { enabled: false, paused: false };
  try {
    const res = (await window.__TAURI_INTERNALS__!.invoke('set_clipboard_autosync_paused', { paused })) as ClipboardAutoSyncStatus;
    return res || { enabled: false, paused };
  } catch {
    return { enabled: false, paused: false };
  }
}

export async function checkDesktopUpdate(): Promise<UpdateInfo> {
  if (!isTauriDesktop()) return { available: false };
  try {
    const res = (await window.__TAURI_INTERNALS__!.invoke('check_update')) as UpdateInfo;
    return res || { available: false };
  } catch (e) {
    return { available: false, error: String(e) };
  }
}

export async function installDesktopUpdate(): Promise<{ ok: boolean; error?: string }> {
  if (!isTauriDesktop()) return { ok: false, error: 'Updates run inside the desktop app.' };
  try {
    await window.__TAURI_INTERNALS__!.invoke('install_update');
    return { ok: true };
  } catch (e) {
    return { ok: false, error: String(e) };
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
      lanUrl: string;
      adapters: NetworkAdapter[];
      firewall: { platform: string; status: string; rule_name: string; message: string };
    }>('/api/network'),
  selectAdapter: (ip: string) =>
    reqJson<{ ok: boolean; activeIp: string; lanUrl: string }>('/api/network/select', {
      method: 'POST',
      body: JSON.stringify({ ip }),
    }),
  allowFirewall: () =>
    reqJson<{ ok: boolean; message?: string; error?: string }>('/api/network/firewall', { method: 'POST' }),
  startPairingSession: () =>
    reqJson<{ ok: boolean; code: string; connectUrl: string; lanUrl: string; connected: boolean; lastError?: string | null }>(
      '/api/pair/session/start',
      { method: 'POST' }
    ),
  pairWithPin: (pin: string) =>
    reqJson<{ ok: boolean; error?: string }>('/api/pair', {
      method: 'POST',
      body: JSON.stringify({ pin }),
    }),
  requestPair: (deviceName: string, osLabel: string) =>
    reqJson<{ ok: boolean; reqId: string; status: string }>('/api/pair/request', {
      method: 'POST',
      body: JSON.stringify({ deviceName, osLabel, mode: 'pair', summary: 'Wants to connect' }),
    }),
  pollPair: (reqId: string) =>
    reqJson<{ ok: boolean; status: 'pending' | 'accepted' | 'declined' | 'expired' }>(`/api/pair/poll/${reqId}`),
  getPendingConsent: () =>
    reqJson<{ ok: boolean; pending: PendingConsentRequest[] }>('/api/pair/pending'),
  respondConsent: (reqId: string, accept: boolean) =>
    reqJson<{ ok: boolean; status: string; device?: PairedDevice }>('/api/pair/respond', {
      method: 'POST',
      body: JSON.stringify({ reqId, accept }),
    }),
  updateDevice: (id: string, patch: { name?: string; allowClipboard?: boolean; autoOpenLinks?: boolean; allowedFolderIds?: string[] }) =>
    reqJson<{ ok: boolean; device?: PairedDevice; error?: string }>(`/api/devices/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(patch),
    }),
  removeDevice: (id: string) =>
    reqJson<{ ok: boolean }>(`/api/devices/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  sendPathsToDevice: (id: string, paths: string[], burnAfterRead = false) =>
    reqJson<{ ok: boolean; offers?: string[]; error?: string }>(`/api/devices/${encodeURIComponent(id)}/send`, {
      method: 'POST',
      body: JSON.stringify({ paths, burnAfterRead }),
    }),
  sendRawFileToDevice: async (id: string, file: File, burnAfterRead = false): Promise<{ ok: boolean; error?: string }> => {
    const res = await fetch(
      apiUrl(`/api/devices/${encodeURIComponent(id)}/send?name=${encodeURIComponent(file.name)}${burnAfterRead ? '&burn=1' : ''}`),
      {
        method: 'POST',
        credentials: 'include',
        body: file,
      }
    );
    return (await res.json().catch(() => ({ ok: res.ok }))) as { ok: boolean; error?: string };
  },
  sendHandoffUrl: (deviceId: string, url: string) =>
    reqJson<{ ok: boolean; error?: string }>(`/api/devices/${encodeURIComponent(deviceId)}/handoff`, {
      method: 'POST',
      body: JSON.stringify({ url }),
    }),
  dismissHandoff: (handoffId: string) =>
    reqJson<{ ok: boolean }>(`/api/handoff/${encodeURIComponent(handoffId)}/dismiss`, { method: 'POST' }),
  readBurnSecret: (burnId: string) =>
    reqJson<{ ok: boolean; text?: string; senderName?: string; burned?: boolean; error?: string }>(
      `/api/burn/${encodeURIComponent(burnId)}/read`,
      { method: 'POST' }
    ),
  openReceivedFolder: (relPath?: string) =>
    reqJson<{ ok: boolean }>('/api/open-received', {
      method: 'POST',
      body: JSON.stringify({ path: relPath || '' }),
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
    mode?: 'share' | 'drop_box';
    burnAfterRead?: boolean;
    maxUploadMb?: number;
    pin?: string;
    expiresIn?: string;
  }) =>
    reqJson<{ ok: boolean; code: string; mode?: string; url: string; ipUrl: string; dropUrl?: string | null; error?: string }>('/api/share-links', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  deleteShareLink: (code: string) =>
    reqJson<{ ok: boolean }>(`/api/share-links/${encodeURIComponent(code)}`, { method: 'DELETE' }),
  setNearbyVisible: (enabled: boolean) =>
    reqJson<{ ok: boolean; nearbyVisible: boolean }>('/api/nearby-visible', {
      method: 'POST',
      body: JSON.stringify({ enabled }),
    }),
  getRtcInbox: () =>
    reqJson<{ ok: boolean; signals: { sessionId: string; signal: Record<string, unknown> }[] }>('/api/rtc/inbox'),
  sendRtcSignal: (sessionId: string, signal: Record<string, unknown>) =>
    reqJson<{ ok: boolean; seq?: number }>('/api/rtc/signal', {
      method: 'POST',
      body: JSON.stringify({ sessionId, signal }),
    }),
  sendClipboard: (text: string, burnAfterRead = false) =>
    reqJson<{ ok: boolean; burnAfterRead?: boolean; burnId?: string; clipboard?: string; clipboardSeq?: number; clipboardHistory?: ClipboardEntry[] }>('/api/clipboard', {
      method: 'POST',
      body: JSON.stringify({ text, burnAfterRead }),
    }),
  sendClipboardImage: async (file: File | Blob, fileName?: string): Promise<{ ok: boolean; entry?: ClipboardEntry; clipboardSeq?: number; error?: string }> => {
    const name = fileName || (file instanceof File ? file.name : 'screenshot.png');
    const res = await fetch(apiUrl(`/api/clipboard/image?name=${encodeURIComponent(name)}`), {
      method: 'POST',
      credentials: 'include',
      headers: {
        'Content-Type': file.type || 'image/png',
        'X-File-Name': encodeURIComponent(name),
      },
      body: file,
    });
    return (await res.json().catch(() => ({ ok: res.ok }))) as { ok: boolean; entry?: ClipboardEntry; clipboardSeq?: number; error?: string };
  },
  clearClipboard: () =>
    reqJson<{ ok: boolean }>('/api/clipboard', { method: 'DELETE' }),
  clearTransfers: () =>
    reqJson<{ ok: boolean }>('/api/transfers', { method: 'DELETE' }),
  setTapLink: (enabled: boolean) =>
    reqJson<{ ok: boolean; tapLink: TapLinkInfo }>('/api/tap-link', {
      method: 'POST',
      body: JSON.stringify({ enabled }),
    }),
  rotateTapLink: () =>
    reqJson<{ ok: boolean; tapLink: TapLinkInfo }>('/api/tap-link/rotate', {
      method: 'POST',
    }),
  connectLanPeer: (lanUrl: string, peerName?: string, osLabel?: string) =>
    reqJson<{ ok: boolean; reqId?: string; lanUrl?: string; error?: string }>('/api/peers/connect', {
      method: 'POST',
      body: JSON.stringify({ lanUrl, peerName, osLabel }),
    }),
  pollLanPeer: (lanUrl: string, reqId: string) =>
    reqJson<{ ok: boolean; status: string; lanUrl?: string; device?: PairedDevice }>(
      `/api/peers/poll?lanUrl=${encodeURIComponent(lanUrl)}&reqId=${encodeURIComponent(reqId)}`
    ),
  mobileRenameSelf: (name: string) =>
    reqJson<{ ok: boolean; deviceName: string }>('/api/mobile/rename-self', {
      method: 'POST',
      body: JSON.stringify({ name }),
    }),
  mobileConnectLan: (payload: { lanUrl: string; pin?: string; deviceName?: string; peerName?: string }) =>
    reqJson<{ ok: boolean; reqId?: string; status?: string; deviceName?: string; lanUrl?: string; authenticated?: boolean; error?: string }>('/api/mobile/connect-lan', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  mobilePollLan: (lanUrl: string) =>
    reqJson<{ ok: boolean; status: string; deviceName?: string; lanUrl?: string; authenticated?: boolean; error?: string }>(
      `/api/mobile/poll-lan?lanUrl=${encodeURIComponent(lanUrl)}`
    ),
  mobileLanProxy: <T = Record<string, unknown>>(payload: {
    lanUrl: string;
    method?: 'GET' | 'POST' | 'DELETE';
    path: string;
    body?: Record<string, unknown>;
  }) =>
    reqJson<T>('/api/mobile/lan-proxy', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  mobileLanDownloadUrl: (lanUrl: string, apiPath: string) =>
    apiUrl(`/api/mobile/lan-download?lanUrl=${encodeURIComponent(lanUrl)}&path=${encodeURIComponent(apiPath)}`),
  mobilePushLanUrl: (opts: {
    lanUrl: string;
    relPath: string;
    sender: string;
    totalBytes?: number;
    space?: string;
  }) => {
    const qs = new URLSearchParams({
      lanUrl: opts.lanUrl,
      relPath: opts.relPath,
      sender: opts.sender,
    });
    if (opts.totalBytes != null && opts.totalBytes >= 0) qs.set('totalBytes', String(opts.totalBytes));
    if (opts.space) qs.set('space', opts.space);
    return apiUrl(`/api/mobile/push-lan?${qs.toString()}`);
  },
  getManifest: (space: string, relPath: string) =>
    reqJson<{ root_blake3_hex?: string; total_bytes?: number; blake3?: string; file_blake3?: string }>(
      `/api/manifest?space=${encodeURIComponent(space)}&path=${encodeURIComponent(relPath)}`
    ),
  getShareMeta: (code: string) =>
    reqJson<{ ok: boolean; code: string; spaceName: string; relPath: string; permission: SpacePermission; requiresPin: boolean }>(
      `/api/share/${encodeURIComponent(code)}/meta`
    ),
  unlockShare: (code: string, pin: string) =>
    reqJson<{ ok: boolean; spaceId: string; relPath: string; permission: SpacePermission; error?: string }>(
      `/api/share/${encodeURIComponent(code)}/unlock`,
      { method: 'POST', body: JSON.stringify({ pin }) }
    ),
  listHooks: () => reqJson<{ ok: boolean; hooks: AutomationHook[] }>('/api/hooks'),
  createHook: (payload: {
    name: string;
    event: 'on_receive' | 'on_pair' | 'on_drop';
    kind: 'webhook' | 'command';
    target: string;
    secret?: string;
    allowLocalNetwork?: boolean;
  }) =>
    reqJson<{ ok: boolean; hook?: AutomationHook; hooks?: AutomationHook[]; error?: string }>('/api/hooks', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  deleteHook: (id: string) =>
    reqJson<{ ok: boolean; hooks?: AutomationHook[] }>(`/api/hooks/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  testHook: (id: string) =>
    reqJson<{ ok: boolean; status?: string; error?: string }>(`/api/hooks/${encodeURIComponent(id)}/test`, {
      method: 'POST',
    }),
  listSyncRules: () => reqJson<{ ok: boolean; rules: SyncRule[] }>('/api/sync/rules'),
  createSyncRule: (payload: {
    name?: string;
    localPath: string;
    peerLanUrl: string;
    peerDeviceId?: string;
    direction?: 'push' | 'two_way';
    intervalSecs?: number;
  }) =>
    reqJson<{ ok: boolean; rule?: SyncRule; rules?: SyncRule[]; error?: string }>('/api/sync/rules', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  deleteSyncRule: (id: string) =>
    reqJson<{ ok: boolean; rules?: SyncRule[] }>(`/api/sync/rules/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  runSyncRule: (id: string) =>
    reqJson<{ ok: boolean; filesSynced?: number; error?: string }>(`/api/sync/run/${encodeURIComponent(id)}`, {
      method: 'POST',
    }),
  bleStatus: () =>
    reqJson<{ ok: boolean; enabled: boolean; serviceUuid: string; nearbyCount: number; nearby: BleNearbyPeer[] }>(
      '/api/ble/status'
    ),
  toggleBle: (enabled: boolean) =>
    reqJson<{ ok: boolean; enabled: boolean }>('/api/ble/toggle', {
      method: 'POST',
      body: JSON.stringify({ enabled }),
    }),
  listOutbox: () =>
    reqJson<{ ok: boolean; packages: OutboxPackage[]; readyApprovals: OutboxPackage[] }>('/api/outbox'),
  createOutbox: (payload: Record<string, unknown>) =>
    reqJson<{ ok: boolean; package?: OutboxPackage; error?: string }>('/api/outbox', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  approveOutbox: (id: string, selectedItemIds: string[], rememberDevice = false, targetDeviceId?: string) =>
    reqJson<{ ok: boolean; deliveredCount?: number; package?: OutboxPackage; error?: string }>(
      `/api/outbox/${encodeURIComponent(id)}/approve`,
      {
        method: 'POST',
        body: JSON.stringify({ selectedItemIds, rememberDevice, targetDeviceId }),
      }
    ),
  declineOutbox: (id: string) =>
    reqJson<{ ok: boolean; package?: OutboxPackage; error?: string }>(
      `/api/outbox/${encodeURIComponent(id)}/decline`,
      { method: 'POST', body: '{}' }
    ),
  deleteOutbox: (id: string) =>
    reqJson<{ ok: boolean }>(`/api/outbox/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
};

export function uploadFileWithProgress(
  file: File,
  spaceId: string,
  relPath: string,
  onProgress: (loaded: number, speedBps: number) => void,
  onXhr: (xhr: XMLHttpRequest) => void
): Promise<{ ok: boolean; error?: string }> {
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
        resolve(xhr.status >= 200 && xhr.status < 300 && j.ok ? { ok: true } : { ok: false, error: j.error || 'Upload failed' });
      } catch {
        resolve({ ok: false, error: 'Upload failed' });
      }
    };
    xhr.onerror = () => resolve({ ok: false, error: 'Network error' });
    xhr.onabort = () => resolve({ ok: false, error: 'Cancelled' });
    xhr.send(file);
  });
}
