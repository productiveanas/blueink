import { useCallback, useEffect, useRef, useState } from 'react';
import {
  Check,
  Clipboard,
  Clock,
  Copy,
  Download,
  ExternalLink,
  Flame,
  FolderOpen,
  FolderUp,
  Laptop,
  Lock,
  Menu,
  Moon,
  Plus,
  Radio,
  RefreshCw,
  Search,
  Send,
  Settings,
  ShieldAlert,
  ShieldCheck,
  Smartphone,
  Sun,
  Volume2,
} from 'lucide-react';
import {
  api,
  apiUrl,
  checkDesktopUpdate,
  getAutostart,
  initApiBase,
  installDesktopUpdate,
  isAndroidApp,
  isTauriDesktop,
  openExternalSafeUrl,
  pickNativeFiles,
  pickNativeFolder,
  setAutostart,
  getClipboardAutoSync,
  setClipboardAutoSync,
  setClipboardAutoSyncPaused,
  takePendingSendPaths,
} from './api';
import type {
  ActiveTab,
  ClipboardAutoSyncStatus,
  DaemonStatus,
  DiscoveredPeer,
  NetworkAdapter,
  OutboxPackage,
  PairedDevice,
  PendingConsentRequest,
  ShareLinkItem,
  SpacePermission,
  TransferBatch,
  UpdateInfo,
} from './types';
import { startDesktopRtcBridge } from './utils/blueinkRtc';
import { extractDroppedFiles, isMobileBrowser } from './utils/dropEntries';
import {
  startAcousticBroadcast,
  startAcousticListener,
  type AcousticBand,
  type AcousticBroadcaster,
  type AcousticListener,
} from './utils/acousticPair';
import { canUseMicrophone, canWriteClipboardImage, safeCopyText } from './utils/safeBrowser';
import { BlueInkLogo } from './components/BlueInkLogo';
import { NativeDialog } from './components/NativeDialog';
import { ModernSelect } from './components/ModernSelect';
import { DevicesView } from './components/DevicesView';
import { TransferView } from './components/TransferView';
import { OutboxView } from './components/OutboxView';
import { SendLaterModal } from './components/SendLaterModal';
import { ApprovalSheet } from './components/ApprovalSheet';
import { FoldersView } from './components/FoldersView';
import { ClipboardView } from './components/ClipboardView';
import { AutomationPanel } from './components/AutomationPanel';
import { MobileApp } from './components/MobileApp';
import { ToastHost, type ToastItem, type ToastTone } from './components/ToastHost';
import { formatBytes } from './utils/format';

const FOLDER_PERM_OPTIONS: { value: SpacePermission; label: string; description: string }[] = [
  { value: 'view_only', label: 'View only', description: 'Preview files without downloading' },
  { value: 'read_download', label: 'View & download', description: 'Allow saving files and folders' },
  { value: 'drop_two_way', label: 'Allow uploads', description: 'Devices can also add files to this folder' },
];

function getEffectiveScheme(): 'light' | 'dark' {
  const meta = document.querySelector('meta[name="color-scheme"]')?.getAttribute('content');
  if (meta === 'dark' || meta === 'light') return meta;
  return window.matchMedia?.('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
}

function formatSixDigitCode(code: string): string {
  const d = String(code || '').replace(/\D/g, '').slice(0, 6);
  return d.length === 6 ? `${d.slice(0, 3)} ${d.slice(3)}` : d;
}

export default function App() {
  const [ready, setReady] = useState(false);
  const [status, setStatus] = useState<DaemonStatus | null>(null);
  const [authNeeded, setAuthNeeded] = useState<{ deviceName: string } | null>(null);

  const [tab, setTab] = useState<ActiveTab>('devices');
  const [railOpen, setRailOpen] = useState(false);
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const toastTimersRef = useRef<Record<string, ReturnType<typeof setTimeout>>>({});
  const [theme, setTheme] = useState<'light' | 'dark'>(() => getEffectiveScheme());

  const [adapters, setAdapters] = useState<NetworkAdapter[]>([]);
  const [pendingConsent, setPendingConsent] = useState<PendingConsentRequest[]>([]);
  const [transfers, setTransfers] = useState<TransferBatch[]>([]);
  const [outboxPackages, setOutboxPackages] = useState<OutboxPackage[]>([]);
  const [sendLaterOpen, setSendLaterOpen] = useState(false);
  const [approvalPkg, setApprovalPkg] = useState<OutboxPackage | null>(null);
  const seenReadyOutboxRef = useRef<Set<string>>(new Set());

  // Dialogs
  const [pairOpen, setPairOpen] = useState(false);
  const [pairMode, setPairMode] = useState<'anywhere' | 'lan'>('anywhere');
  const [pairSession, setPairSession] = useState<{ code: string; connectUrl: string; lanUrl: string; connected: boolean; lastError?: string | null } | null>(null);
  const [pairBusy, setPairBusy] = useState(false);
  const [copiedLink, setCopiedLink] = useState(false);
  const [copiedTap, setCopiedTap] = useState(false);
  const [connectingPeerFp, setConnectingPeerFp] = useState<string | null>(null);
  const [soundBand, setSoundBand] = useState<AcousticBand>('ultrasonic');
  const [soundBroadcasting, setSoundBroadcasting] = useState(false);
  const [acousticListening, setAcousticListening] = useState(false);
  const [pairFallbackNote, setPairFallbackNote] = useState('');
  const [pendingSendPaths, setPendingSendPaths] = useState<string[]>([]);
  const broadcasterRef = useRef<AcousticBroadcaster | null>(null);
  const listenerRef = useRef<AcousticListener | null>(null);
  const sendBatchTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const [settingsOpen, setSettingsOpen] = useState(false);
  const [autostartOn, setAutostartOn] = useState(false);
  const [clipAutoSync, setClipAutoSync] = useState<ClipboardAutoSyncStatus>({ enabled: false, paused: false });
  const [rtcMode, setRtcMode] = useState<'p2p' | 'relay'>('relay');
  const [shareLinks, setShareLinks] = useState<ShareLinkItem[]>([]);
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const [updating, setUpdating] = useState(false);
  const [checkingUpdate, setCheckingUpdate] = useState(false);

  const [addFolderOpen, setAddFolderOpen] = useState(false);
  const [newFolderName, setNewFolderName] = useState('');
  const [newFolderPath, setNewFolderPath] = useState('');
  const [newFolderPerm, setNewFolderPerm] = useState<SpacePermission>('read_download');
  const [newFolderDeviceIds, setNewFolderDeviceIds] = useState<string[]>([]);

  // v1.6.0 Drag-and-Drop & Ctrl+K Command Palette + v2.0.0 Handoff & Burn
  const [dragActive, setDragActive] = useState(false);
  const [cmdOpen, setCmdOpen] = useState(false);
  const [cmdQuery, setCmdQuery] = useState('');
  const [handoffTarget, setHandoffTarget] = useState<PairedDevice | null>(null);
  const [handoffUrlDraft, setHandoffUrlDraft] = useState('');
  const [quickSendBurn, setQuickSendBurn] = useState(false);
  const autoOpenedHandoffsRef = useRef<Set<string>>(new Set());
  const hiddenFolderRef = useRef<HTMLInputElement | null>(null);

  const [permDevice, setPermDevice] = useState<PairedDevice | null>(null);
  const [renameDraft, setRenameDraft] = useState('');
  const [clipDraft, setClipDraft] = useState('');

  const lastClipSeqRef = useRef<number>(0);
  const lastTransferTopIdRef = useRef<string | null>(null);
  const initialLoadedRef = useRef(false);

  // Guest pairing inputs
  const [pinInput, setPinInput] = useState('');
  const [pinError, setPinError] = useState('');
  const [pairRequestStatus, setPairRequestStatus] = useState('');

  const hiddenSendRef = useRef<HTMLInputElement | null>(null);
  const sendTargetRef = useRef<PairedDevice | null>(null);

  const dismissToast = useCallback((id: string) => {
    const timer = toastTimersRef.current[id];
    if (timer) {
      clearTimeout(timer);
      delete toastTimersRef.current[id];
    }
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }, []);

  const showToast = useCallback(
    (msg: string, tone: ToastTone = 'info', action?: { label: string; onClick: () => void }) => {
      const id = `t_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`;
      const item: ToastItem = {
        id,
        message: msg,
        tone,
        actionLabel: action?.label,
        onAction: action?.onClick,
      };
      setToasts((prev) => [...prev.slice(-2), item]);
      if (tone !== 'loading') {
        toastTimersRef.current[id] = setTimeout(() => {
          dismissToast(id);
        }, tone === 'error' ? 4800 : 3200);
      }
      return id;
    },
    [dismissToast]
  );

  useEffect(() => () => {
    Object.values(toastTimersRef.current).forEach(clearTimeout);
    toastTimersRef.current = {};
  }, []);

  const toggleTheme = () => {
    const sys = window.matchMedia?.('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
    const next = theme === 'dark' ? 'light' : 'dark';
    const meta = document.querySelector('meta[name="color-scheme"]');
    try {
      if (next === sys) {
        localStorage.removeItem('blueink-color-scheme');
        if (meta) meta.setAttribute('content', 'light dark');
      } else {
        localStorage.setItem('blueink-color-scheme', next);
        if (meta) meta.setAttribute('content', next);
      }
    } catch {
      if (meta) meta.setAttribute('content', next);
    }
    setTheme(next);
  };

  const refreshStatus = useCallback(async () => {
    const { status: code, data } = await api.getStatus();
    if (code === 401) {
      const errObj = data as unknown as { deviceName?: string };
      setAuthNeeded({ deviceName: errObj.deviceName || 'BlueInk' });
      setStatus(null);
      return;
    }
    if (data?.ok) {
      setAuthNeeded(null);
      setStatus(data);
      const nextSeq = Number(data.clipboardSeq || 0);
      if (!initialLoadedRef.current) {
        lastClipSeqRef.current = nextSeq;
        lastTransferTopIdRef.current = data.transfers?.[0]?.id || null;
        setClipDraft(data.clipboard || '');
        initialLoadedRef.current = true;
      } else {
        if (nextSeq > lastClipSeqRef.current) {
          lastClipSeqRef.current = nextSeq;
          setClipDraft(data.clipboard || '');
          const topClip = data.clipboardHistory?.[0];
          if (topClip && topClip.sender_name && topClip.sender_name !== data.deviceName) {
            showToast(`Clipboard updated from ${topClip.sender_name}`);
          }
        }
        const topTx = data.transfers?.[0];
        if (topTx && topTx.id !== lastTransferTopIdRef.current) {
          lastTransferTopIdRef.current = topTx.id;
          if (topTx.direction === 'received') {
            showToast(`Received ${topTx.file_name} from ${topTx.device_name}`);
          }
        }
      }
      if (data.isHostPc) {
        api.listOutbox().then(({ data: r }) => {
          if (r?.ok && Array.isArray(r.packages)) {
            setOutboxPackages(r.packages);
            for (const p of r.readyApprovals || []) {
              if (!seenReadyOutboxRef.current.has(p.id)) {
                seenReadyOutboxRef.current.add(p.id);
                setApprovalPkg((cur) => cur || p);
              }
            }
          }
        }).catch(() => {});
      }
    }
  }, [showToast]);

  const refreshNetwork = useCallback(async () => {
    const res = await api.getNetwork();
    if (res.data.ok) setAdapters(res.data.adapters || []);
  }, []);

  const refreshShareLinks = useCallback(async () => {
    const res = await api.getShareLinks();
    if (res.data.ok) setShareLinks(res.data.links || []);
  }, []);

  useEffect(() => {
    const boot = async () => {
      await initApiBase();
      await refreshStatus();
      if (isTauriDesktop()) {
        getAutostart().then(setAutostartOn).catch(() => {});
        getClipboardAutoSync().then(setClipAutoSync).catch(() => {});
        checkDesktopUpdate().then((info) => {
          if (info.available) setUpdateInfo(info);
        }).catch(() => {});
      }
      setReady(true);
    };
    boot();
  }, [refreshStatus]);

  useEffect(() => {
    if (!status?.isHostPc) return undefined;
    refreshShareLinks();
    const bridge = startDesktopRtcBridge(setRtcMode);
    return () => bridge.stop();
  }, [status?.isHostPc, refreshShareLinks]);

  const hasActiveTransfers = (status?.activeTransfers?.length || 0) > 0;
  useEffect(() => {
    if (!status) return;
    const intervalMs = hasActiveTransfers ? 600 : 3000;
    const t = setInterval(async () => {
      refreshStatus();
      if (status.isHostPc) {
        const p = await api.getPendingConsent();
        if (p.data.ok) setPendingConsent(p.data.pending || []);
      }
    }, intervalMs);
    return () => clearInterval(t);
  }, [status, hasActiveTransfers, refreshStatus]);

  useEffect(() => {
    if (status?.isHostPc) refreshNetwork();
  }, [status?.isHostPc, refreshNetwork]);

  // Immediate refresh when returning from hotspot sleep / tab background / offline recovery
  useEffect(() => {
    const onWake = () => {
      if (document.visibilityState === 'visible') refreshStatus();
    };
    const onOnline = () => refreshStatus();
    document.addEventListener('visibilitychange', onWake);
    window.addEventListener('online', onOnline);
    return () => {
      document.removeEventListener('visibilitychange', onWake);
      window.removeEventListener('online', onOnline);
    };
  }, [refreshStatus]);

  // Windows Explorer right-click "Send with BlueInk" batch collector (250ms debounce)
  useEffect(() => {
    if (!isTauriDesktop()) return;
    let active = true;
    const drain = async () => {
      const incoming = await takePendingSendPaths();
      if (!active || incoming.length === 0) return;
      setPendingSendPaths((prev) => {
        const merged = [...prev];
        for (const p of incoming) if (!merged.includes(p)) merged.push(p);
        return merged;
      });
    };
    const scheduleDrain = () => {
      if (sendBatchTimerRef.current) clearTimeout(sendBatchTimerRef.current);
      sendBatchTimerRef.current = setTimeout(() => { drain(); }, 180);
    };
    const onFocusDrain = () => { scheduleDrain(); };
    drain();
    window.addEventListener('focus', onFocusDrain);
    document.addEventListener('visibilitychange', onFocusDrain);
    let unlisten: (() => void) | undefined;
    const listenFn = window.__TAURI__?.event?.listen;
    if (listenFn) {
      listenFn('blueink://send-files', scheduleDrain)
        .then((fn) => { unlisten = fn; })
        .catch(() => {});
    }
    return () => {
      active = false;
      window.removeEventListener('focus', onFocusDrain);
      document.removeEventListener('visibilitychange', onFocusDrain);
      if (sendBatchTimerRef.current) clearTimeout(sendBatchTimerRef.current);
      unlisten?.();
    };
  }, []);

  // Native Android Share Sheet & Folder Picker listeners
  useEffect(() => {
    if (!isAndroidApp()) return undefined;
    const drainAndroidShare = () => {
      try {
        const raw = window.BlueInkAndroid?.takePendingSharedItems?.();
        if (!raw) return;
        const items = JSON.parse(raw) as { type: string; path?: string; url?: string; text?: string }[];
        const paths = items.filter((i) => i.type === 'file' && i.path).map((i) => i.path!);
        const urlItem = items.find((i) => i.type === 'url' && i.url);
        if (paths.length > 0) {
          setPendingSendPaths((prev) => [...new Set([...prev, ...paths])]);
        }
        if (urlItem?.url) {
          setHandoffUrlDraft(urlItem.url);
          const firstDev = status?.devices?.find((d) => d.online) || status?.devices?.[0];
          if (firstDev) setHandoffTarget(firstDev);
        }
      } catch {
        // ignore transient errors
      }
    };
    const onFolderDone = (ev: Event) => {
      const detail = (ev as CustomEvent<{ ok?: boolean; cancelled?: boolean; count?: number; folder?: string; error?: string }>).detail;
      if (detail?.cancelled) return;
      if (detail?.ok) {
        refreshStatus();
        showToast(`Queued ${detail.count} file(s) from ${detail.folder || 'folder'}`);
      } else if (detail?.error) {
        showToast(detail.error);
      }
    };
    drainAndroidShare();
    window.addEventListener('blueink-android-share', drainAndroidShare);
    window.addEventListener('blueink-android-folder-done', onFolderDone);
    return () => {
      window.removeEventListener('blueink-android-share', drainAndroidShare);
      window.removeEventListener('blueink-android-folder-done', onFolderDone);
    };
  }, [refreshStatus, showToast, status?.devices]);

  // Auto-open opt-in incoming Handoff links (strictly http/https only)
  useEffect(() => {
    const incoming = status?.pendingHandoffs || [];
    for (const h of incoming) {
      if (h.auto_open && !autoOpenedHandoffsRef.current.has(h.id)) {
        autoOpenedHandoffsRef.current.add(h.id);
        openExternalSafeUrl(h.url).then((ok) => {
          if (ok) api.dismissHandoff(h.id).then(refreshStatus);
        });
      }
    }
  }, [status?.pendingHandoffs, refreshStatus]);

  const handleOpenPair = async (mode: 'anywhere' | 'lan' = 'anywhere') => {
    setPairMode(mode);
    setPairFallbackNote('');
    setPairOpen(true);
    setPairBusy(true);
    setPairSession(null);
    const res = await api.startPairingSession();
    setPairBusy(false);
    if (res.data.ok) {
      setPairSession(res.data);
      if (mode === 'anywhere' && res.data.connected === false) {
        setPairMode('lan');
        setPairFallbackNote('No internet detected — showing direct offline Wi-Fi QR.');
      }
      refreshStatus();
    } else {
      showToast('Could not start pairing session');
    }
  };

  const handleSendFiles = async (device: PairedDevice, files?: FileList | null) => {
    if (!files && isTauriDesktop()) {
      const paths = await pickNativeFiles();
      if (paths.length === 0) return;
      const r = await api.sendPathsToDevice(device.id, paths);
      if (r.data.ok) {
        refreshStatus();
        showToast(`Sent ${paths.length} file${paths.length === 1 ? '' : 's'} to ${device.name}`);
      } else {
        showToast(r.data.error || 'Could not send files');
      }
      return;
    }
    if (!files) {
      sendTargetRef.current = device;
      hiddenSendRef.current?.click();
      return;
    }
    const list = Array.from(files);
    for (const f of list) {
      await api.sendRawFileToDevice(device.id, f);
    }
    refreshStatus();
    showToast(`Sent ${list.length} file${list.length === 1 ? '' : 's'} to ${device.name}`);
  };

  // Native Tauri v2 OS Drag-and-Drop (real file & folder paths straight to Rust daemon)
  useEffect(() => {
    if (!isTauriDesktop()) return undefined;
    let unlisten: (() => void) | undefined;
    const listenFn = window.__TAURI__?.event?.listen;
    if (!listenFn) return undefined;
    listenFn('blueink://drag-drop', (ev) => {
      const payload = (ev.payload || {}) as { type?: string; paths?: string[] };
      if (payload.type === 'enter' || payload.type === 'over') {
        setDragActive(true);
      } else if (payload.type === 'leave') {
        setDragActive(false);
      } else if (payload.type === 'drop') {
        setDragActive(false);
        const dropped = Array.isArray(payload.paths) ? payload.paths.filter(Boolean) : [];
        if (dropped.length > 0) {
          setPendingSendPaths((prev) => {
            const merged = [...prev];
            for (const p of dropped) if (!merged.includes(p)) merged.push(p);
            return merged;
          });
        }
      }
    })
      .then((fn) => { unlisten = fn; })
      .catch(() => {});
    return () => { unlisten?.(); };
  }, []);

  // Global Ctrl+K / Cmd+K Command Palette shortcut
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setCmdQuery('');
        setCmdOpen((v) => !v);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  const handleSendFolder = async (device: PairedDevice) => {
    if (isAndroidApp() && window.BlueInkAndroid?.pickFolderAndSend) {
      window.BlueInkAndroid.pickFolderAndSend(device.id);
      return;
    }
    if (isTauriDesktop()) {
      const folder = await pickNativeFolder();
      if (!folder) return;
      const r = await api.sendPathsToDevice(device.id, [folder]);
      if (r.data.ok) {
        refreshStatus();
        showToast(`Queued folder for ${device.name}`);
      } else {
        showToast(r.data.error || 'Could not send folder');
      }
      return;
    }
    if (isMobileBrowser()) {
      showToast('On mobile browsers, select multiple files or a .zip archive.');
      return;
    }
    sendTargetRef.current = device;
    hiddenFolderRef.current?.click();
  };

  const handleAddFolderOpen = async () => {
    setNewFolderName('');
    setNewFolderPath('');
    setNewFolderPerm('read_download');
    setNewFolderDeviceIds((status?.devices || []).map((d) => d.id));
    if (isTauriDesktop()) {
      const picked = await pickNativeFolder();
      if (picked) {
        setNewFolderPath(picked);
        setNewFolderName(picked.split(/[\\/]/).filter(Boolean).pop() || 'Shared Folder');
      }
    }
    setAddFolderOpen(true);
  };

  const handleCreateFolder = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newFolderPath.trim()) return;
    const res = await api.createSpace(newFolderName.trim(), newFolderPath.trim(), newFolderPerm);
    if (res.data.ok) {
      const createdId = res.data.space?.id;
      if (createdId && newFolderDeviceIds.length > 0 && status?.devices) {
        for (const dev of status.devices) {
          if (newFolderDeviceIds.includes(dev.id) && !dev.allowedFolderIds.includes(createdId)) {
            await api.updateDevice(dev.id, { allowedFolderIds: [...dev.allowedFolderIds, createdId] });
          }
        }
      }
      setAddFolderOpen(false);
      await refreshStatus();
      showToast(`Shared "${res.data.space?.name || newFolderName}"`);
    } else {
      showToast(res.data.error || 'Could not share folder');
    }
  };

  const handleCheckUpdate = async () => {
    setCheckingUpdate(true);
    const info = await checkDesktopUpdate();
    setCheckingUpdate(false);
    setUpdateInfo(info);
    if (info.available) showToast(`BlueInk v${info.version} is ready`);
    else if (info.error) showToast('Could not check for updates');
    else showToast('You are on the latest version');
  };

  const handleInstallUpdate = async () => {
    setUpdating(true);
    const r = await installDesktopUpdate();
    if (!r.ok) {
      setUpdating(false);
      showToast(r.error || 'Update failed');
    }
  };

  const handleToggleDeviceFolder = async (device: PairedDevice, spaceId: string) => {
    const exists = device.allowedFolderIds.includes(spaceId);
    const next = exists
      ? device.allowedFolderIds.filter((x) => x !== spaceId)
      : [...device.allowedFolderIds, spaceId];
    const r = await api.updateDevice(device.id, { allowedFolderIds: next });
    if (r.data.ok && r.data.device) {
      if (permDevice?.id === device.id) setPermDevice(r.data.device);
      refreshStatus();
    }
  };

  const stopSoundBroadcast = useCallback(() => {
    broadcasterRef.current?.stop();
    broadcasterRef.current = null;
    setSoundBroadcasting(false);
  }, []);

  const stopAcousticListen = useCallback(() => {
    listenerRef.current?.stop();
    listenerRef.current = null;
    setAcousticListening(false);
  }, []);

  useEffect(() => {
    if (!pairOpen || pairMode !== 'anywhere') {
      stopSoundBroadcast();
    }
  }, [pairOpen, pairMode, stopSoundBroadcast]);

  useEffect(() => () => {
    stopSoundBroadcast();
    stopAcousticListen();
  }, [stopSoundBroadcast, stopAcousticListen]);

  const handleToggleAcousticListen = async () => {
    if (acousticListening) {
      stopAcousticListen();
      return;
    }
    if (!canUseMicrophone()) {
      showToast('Microphone listening requires a secure app or HTTPS connection.');
      return;
    }
    setAcousticListening(true);
    showToast('Listening for a nearby BlueInk device…');
    listenerRef.current = await startAcousticListener({
      timeoutMs: 20000,
      onDetected: async (det) => {
        stopAcousticListen();
        showToast(`Detected nearby code ${formatSixDigitCode(det.code)}`);
        const res = await api.pairWithPin(det.code);
        if (res.data.ok) {
          refreshStatus();
          showToast('Connected to nearby device');
        } else {
          // Open the detected pairing code in the web companion for relay-based pairing
          window.open(`https://blueink.redlineseal.com?code=${encodeURIComponent(det.code)}`, '_blank', 'noopener,noreferrer');
        }
      },
      onError: (msg) => {
        stopAcousticListen();
        showToast(msg);
      },
    });
  };

  const handleToggleSoundBroadcast = async (bandOverride?: AcousticBand) => {
    const targetBand = bandOverride || soundBand;
    if (bandOverride) setSoundBand(bandOverride);
    if (!pairSession?.code) return;
    if (soundBroadcasting && !bandOverride) {
      stopSoundBroadcast();
      return;
    }
    try {
      stopSoundBroadcast();
      broadcasterRef.current = await startAcousticBroadcast(pairSession.code, targetBand);
      setSoundBroadcasting(true);
      showToast(targetBand === 'ultrasonic' ? 'Broadcasting near-silent tone' : 'Broadcasting Soft Chime');
    } catch (err) {
      setSoundBroadcasting(false);
      showToast(err instanceof Error ? err.message : 'Audio broadcast unavailable on this device');
    }
  };

  const handleConnectLanPeer = async (peer: DiscoveredPeer) => {
    setConnectingPeerFp(peer.fingerprint);
    const res = await api.connectLanPeer(peer.lan_url, peer.device_name, peer.os_label);
    if (!res.data.ok || !res.data.reqId) {
      setConnectingPeerFp(null);
      showToast(
        res.data.error || `Could not reach ${peer.device_name} — check Wi-Fi or use a 6-digit code.`,
        'error'
      );
      return;
    }
    const waitId = showToast(`Waiting for ${peer.device_name} to accept…`, 'loading');
    const reqId = res.data.reqId;
    let attempts = 0;
    const poll = setInterval(async () => {
      attempts += 1;
      const pr = await api.pollLanPeer(peer.lan_url, reqId);
      if (pr.data.status === 'accepted') {
        clearInterval(poll);
        dismissToast(waitId);
        setConnectingPeerFp(null);
        setTab('devices');
        await refreshStatus();
        showToast(`Connected to ${pr.data.device?.name || peer.device_name}`, 'success');
      } else if (pr.data.status === 'declined' || pr.data.status === 'expired' || attempts >= 40) {
        clearInterval(poll);
        dismissToast(waitId);
        setConnectingPeerFp(null);
        showToast(
          pr.data.status === 'declined'
            ? `${peer.device_name} declined the request`
            : `Connection to ${peer.device_name} timed out — check Wi-Fi or try a 6-digit code.`,
          'error'
        );
      }
    }, 1200);
  };

  const handleRespondConsent = async (req: PendingConsentRequest, accept: boolean) => {
    const r = await api.respondConsent(req.reqId, accept);
    setPendingConsent((prev) => prev.filter((x) => x.reqId !== req.reqId));
    if (accept && r.data.ok) {
      stopSoundBroadcast();
      setPairOpen(false);
      setTab('devices');
      await refreshStatus();
      showToast(`Connected to ${req.deviceName}`);
    }
  };

  if (!ready) {
    return (
      <div className="pair-shell">
        <div style={{ display: 'flex', flexDirection: 'column', alignItems: 'center', gap: 12 }}>
          <BlueInkLogo size={44} />
          <div style={{ fontSize: '0.86rem', color: 'var(--text-secondary)', fontWeight: 600 }}>Starting BlueInk…</div>
        </div>
      </div>
    );
  }

  // Dedicated Mobile-First Android App shell (never renders the desktop sidebar UI on Android)
  if (isAndroidApp() && status) {
    return (
      <>
        <MobileApp status={status} onRefreshStatus={refreshStatus} onToast={showToast} />
        <ToastHost toasts={toasts} variant="mobile" onDismiss={dismissToast} />
      </>
    );
  }

  // Guest browser pairing gate (only when visiting host PC directly over Wi-Fi)
  if (authNeeded || !status) {
    return (
      <div className="pair-shell">
        <div className="pair-card">
          <div style={{ display: 'flex', justifyContent: 'center' }}><BlueInkLogo size={48} /></div>
          <div>
            <h1 style={{ margin: 0, fontSize: '1.25rem', fontWeight: 800 }}>Connect to {authNeeded?.deviceName || 'BlueInk'}</h1>
            <p style={{ margin: '6px 0 0', fontSize: '0.84rem', color: 'var(--text-secondary)' }}>
              Request approval on the computer or enter the 6-digit code.
            </p>
          </div>
          <button
            type="button"
            className="btn primary"
            style={{ height: 42, width: '100%' }}
            onClick={async () => {
              setPairRequestStatus('Waiting for approval…');
              const ua = navigator.userAgent;
              const os = /android|iphone|ipad/i.test(ua) ? 'mobile' : /mac/i.test(ua) ? 'macos' : /win/i.test(ua) ? 'windows' : 'desktop';
              const devName = /iphone/i.test(ua) ? 'iPhone' : /ipad/i.test(ua) ? 'iPad' : /android/i.test(ua) ? 'Android Phone' : 'Web Browser';
              const req = await api.requestPair(devName, os);
              if (!req.data.ok) {
                setPairRequestStatus('Could not send request.');
                return;
              }
              const poll = setInterval(async () => {
                const r = await api.pollPair(req.data.reqId);
                if (r.data.status === 'accepted') {
                  clearInterval(poll);
                  setPairRequestStatus('');
                  refreshStatus();
                } else if (r.data.status === 'declined' || r.data.status === 'expired') {
                  clearInterval(poll);
                  setPairRequestStatus('Request declined.');
                }
              }, 1500);
            }}
          >
            Request Connection
          </button>
          {pairRequestStatus && <div style={{ fontSize: '0.8rem', color: 'var(--accent-text)', fontWeight: 600 }}>{pairRequestStatus}</div>}
          <form
            onSubmit={async (e) => {
              e.preventDefault();
              setPinError('');
              const r = await api.pairWithPin(pinInput.trim());
              if (r.data.ok) { setPinInput(''); refreshStatus(); }
              else setPinError(r.data.error || 'Incorrect code');
            }}
            style={{ display: 'flex', flexDirection: 'column', gap: 10, width: '100%' }}
          >
            <input
              className="text-input mono"
              placeholder="000 000"
              maxLength={6}
              inputMode="numeric"
              value={pinInput}
              onChange={(e) => setPinInput(e.target.value.replace(/\D/g, ''))}
              style={{ textAlign: 'center', fontSize: '1.35rem', letterSpacing: '0.28em' }}
            />
            {pinError && <div style={{ color: 'var(--danger-text)', fontSize: '0.8rem', fontWeight: 600 }}>{pinError}</div>}
            <button type="submit" className="btn" style={{ height: 40, width: '100%' }}>Connect with Code</button>
          </form>
        </div>
      </div>
    );
  }

  const onlineCount = (status.devices || []).filter((d) => d.online).length;
  const fwMissing = status.firewall?.platform === 'windows' && status.firewall.status === 'missing';
  const adapterOptions = adapters.map((ad) => ({
    value: ad.ip,
    label: ad.name,
    description: ad.ip,
    badge: ad.ip === status.activeIp ? 'Active' : ad.is_virtual ? 'Virtual' : undefined,
  }));

  const cmdActions = [
    { id: 'pair', label: 'Pair a Device', action: () => handleOpenPair(pairMode) },
    { id: 'share-folder', label: 'Share a Folder', action: () => handleAddFolderOpen() },
    { id: 'nav-devices', label: 'Go to Devices', action: () => setTab('devices') },
    { id: 'nav-transfers', label: 'Go to Transfers', action: () => setTab('transfers') },
    { id: 'nav-outbox', label: 'Go to Waiting & Share Links', action: () => setTab('outbox') },
    { id: 'act-send-later', label: 'Send Offline / Create Share Link', action: () => setSendLaterOpen(true) },
    { id: 'nav-clipboard', label: 'Go to Clipboard', action: () => setTab('clipboard') },
    { id: 'nav-folders', label: 'Go to Shared Folders', action: () => setTab('folders') },
    ...(isTauriDesktop()
      ? [
          {
            id: 'toggle-autosync',
            label: clipAutoSync.enabled ? 'Turn Off Auto-Sync PC Clipboard' : 'Turn On Auto-Sync PC Clipboard',
            action: async () => {
              const next = await setClipboardAutoSync(!clipAutoSync.enabled);
              setClipAutoSync(next);
              showToast(next.enabled ? 'Auto-sync PC clipboard enabled' : 'Auto-sync PC clipboard off');
            },
          },
        ]
      : []),
    { id: 'theme', label: theme === 'dark' ? 'Switch to Light Theme' : 'Switch to Dark Theme', action: () => toggleTheme() },
    { id: 'settings', label: 'Open Settings', action: () => { refreshNetwork(); setSettingsOpen(true); } },
  ].filter((a) => !cmdQuery.trim() || a.label.toLowerCase().includes(cmdQuery.trim().toLowerCase()));

  const handleBrowserDragOver = (e: React.DragEvent) => {
    if (isTauriDesktop()) return;
    if (!e.dataTransfer?.types?.includes('Files')) return;
    e.preventDefault();
    setDragActive(true);
  };

  const handleBrowserDragLeave = (e: React.DragEvent) => {
    if (isTauriDesktop()) return;
    if (e.currentTarget.contains(e.relatedTarget as Node)) return;
    setDragActive(false);
  };

  const handleBrowserDrop = async (e: React.DragEvent) => {
    if (isTauriDesktop()) return;
    e.preventDefault();
    setDragActive(false);
    const items = await extractDroppedFiles(e.dataTransfer);
    if (items.length === 0) return;
    const target = status.devices.find((d) => d.online) || status.devices[0];
    if (!target) {
      showToast('Pair a device first to send dropped files.');
      return;
    }
    for (const it of items) {
      await api.sendRawFileToDevice(target.id, it.file);
    }
    refreshStatus();
    showToast(`Sent ${items.length} item${items.length === 1 ? '' : 's'} to ${target.name}`);
  };

  return (
    <>
      <input
        ref={hiddenSendRef}
        type="file"
        multiple
        hidden
        onChange={(e) => {
          const target = sendTargetRef.current;
          if (target && e.target.files?.length) handleSendFiles(target, e.target.files);
          e.target.value = '';
        }}
      />
      <input
        ref={hiddenFolderRef}
        type="file"
        multiple
        hidden
        {...({ webkitdirectory: '' } as Record<string, string>)}
        onChange={(e) => {
          const target = sendTargetRef.current;
          if (target && e.target.files?.length) handleSendFiles(target, e.target.files);
          e.target.value = '';
        }}
      />

      {railOpen && <div className="rail-backdrop" onClick={() => setRailOpen(false)} />}

      {dragActive && (
        <div className="global-drop-overlay" aria-live="polite">
          <FolderUp size={38} color="var(--accent-text)" />
          <div style={{ fontSize: '1.15rem', fontWeight: 800 }}>Drop files or folders to send</div>
          <div style={{ fontSize: '0.84rem', color: 'var(--text-secondary)' }}>
            Folders pack cleanly as streaming .zip archives
          </div>
        </div>
      )}

      <div
        className="app-shell"
        onDragOver={handleBrowserDragOver}
        onDragLeave={handleBrowserDragLeave}
        onDrop={handleBrowserDrop}
      >
        {/* Adaptive Left Rail (232px wide / 68px compact icon rail / fixed drawer < 640px) */}
        <aside className={`rail ${railOpen ? 'open' : ''}`}>
          <div className="brand-row">
            <div className="brand-left">
              <BlueInkLogo size={30} />
              <div>
                <div className="brand-title">Blue<span>Ink</span></div>
                <span className="brand-ver">v{status.version}</span>
              </div>
            </div>
            <div className="brand-actions">
              <button
                type="button"
                className="icon-btn"
                onClick={toggleTheme}
                title={theme === 'dark' ? 'Light theme' : 'Dark theme'}
                aria-label={theme === 'dark' ? 'Light theme' : 'Dark theme'}
              >
                {theme === 'dark' ? <Sun size={15} /> : <Moon size={15} />}
              </button>
              <button
                type="button"
                className="icon-btn"
                onClick={() => { refreshNetwork(); setSettingsOpen(true); }}
                title="Settings"
                aria-label="Settings"
              >
                <Settings size={15} />
              </button>
            </div>
          </div>

          <button
            type="button"
            className="cmd-k-trigger"
            title="Quick actions (Ctrl+K)"
            onClick={() => { setCmdQuery(''); setCmdOpen(true); }}
          >
            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
              <Search size={13} />
              <span className="cmd-k-label">Quick actions</span>
            </span>
            <kbd className="cmd-k-kbd">Ctrl K</kbd>
          </button>

          <nav className="nav-section" aria-label="Main navigation">
            <button type="button" title="Devices" className={`nav-btn ${tab === 'devices' ? 'active' : ''}`} onClick={() => { setTab('devices'); setRailOpen(false); }}>
              <div className="nav-btn-left"><Smartphone size={16} /><span>Devices</span></div>
              <span className={`count-badge ${onlineCount > 0 ? 'accent' : ''}`}>{status.devices.length}</span>
            </button>
            <button type="button" title="Transfers" className={`nav-btn ${tab === 'transfers' ? 'active' : ''}`} onClick={() => { setTab('transfers'); setRailOpen(false); }}>
              <div className="nav-btn-left"><Send size={16} /><span>Transfers</span></div>
              {status.transfers.length > 0 && <span className="count-badge">{status.transfers.length}</span>}
            </button>
            <button type="button" title="Waiting" className={`nav-btn ${tab === 'outbox' ? 'active' : ''}`} onClick={() => { setTab('outbox'); setRailOpen(false); }}>
              <div className="nav-btn-left"><Clock size={16} /><span>Waiting</span></div>
              {(status.outboxCount || 0) > 0 && (
                <span className={`count-badge ${(status.outboxReadyCount || 0) > 0 ? 'accent' : ''}`}>
                  {status.outboxCount}
                </span>
              )}
            </button>
            <button type="button" title="Clipboard" className={`nav-btn ${tab === 'clipboard' ? 'active' : ''}`} onClick={() => { setTab('clipboard'); setRailOpen(false); }}>
              <div className="nav-btn-left"><Clipboard size={16} /><span>Clipboard</span></div>
              {(status.clipboardHistory?.length || 0) > 0 && <span className="count-badge">{status.clipboardHistory?.length}</span>}
            </button>
            <button type="button" title="Shared Folders" className={`nav-btn ${tab === 'folders' ? 'active' : ''}`} onClick={() => { setTab('folders'); setRailOpen(false); }}>
              <div className="nav-btn-left"><FolderOpen size={16} /><span>Shared Folders</span></div>
              {status.spaces.length > 0 && <span className="count-badge">{status.spaces.length}</span>}
            </button>
          </nav>

          <div className="rail-footer">
            {(status.activeTransfers || []).length > 0 && (() => {
              const tx = status.activeTransfers![0];
              const pct = tx.totalBytes > 0 ? Math.min(100, Math.round((tx.bytesDone / tx.totalBytes) * 100)) : 0;
              return (
                <button
                  type="button"
                  className="rail-live-transfer"
                  title="View live transfer"
                  onClick={() => { setTab('transfers'); setRailOpen(false); }}
                >
                  <div className="rail-live-row">
                    <span className="rail-live-name">{tx.direction === 'incoming' ? '↓' : '↑'} {tx.fileName}</span>
                    <span className="tabular">{pct}%</span>
                  </div>
                  <div className="progress-track" style={{ height: 4 }}>
                    <div className="progress-fill" style={{ width: `${pct}%` }} />
                  </div>
                  {tx.speedBps > 0 && (
                    <div className="rail-live-speed tabular">{formatBytes(tx.speedBps)}/s</div>
                  )}
                </button>
              );
            })()}
            {fwMissing && (
              <button
                type="button"
                className="firewall-cta"
                title="Allow BlueInk on Wi-Fi"
                onClick={async () => {
                  const r = await api.allowFirewall();
                  showToast(r.data.ok ? 'Firewall updated' : (r.data.error || 'Cancelled'));
                  refreshStatus();
                }}
              >
                <ShieldAlert size={13} /> <span className="rail-fw-label">Allow on Wi-Fi</span>
              </button>
            )}
            <button
              type="button"
              title="Pair Device"
              className="btn primary rail-pair-btn"
              style={{ width: '100%', height: 40 }}
              onClick={() => handleOpenPair(pairMode)}
            >
              <Plus size={16} /> <span className="rail-pair-label">Pair Device</span>
            </button>
          </div>
        </aside>

      {/* Main Content */}
      <main className="workspace">
        {updateInfo?.available && (
          <div className="update-banner">
            <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
              <Download size={15} />
              <span>BlueInk <strong>v{updateInfo.version}</strong> is available.</span>
            </div>
            <button type="button" className="btn sm primary" disabled={updating} onClick={handleInstallUpdate}>
              {updating ? 'Installing…' : 'Update & Restart'}
            </button>
          </div>
        )}

        <header className="topbar mobile-only-bar">
          <button type="button" className="icon-btn bordered" aria-label="Open menu" onClick={() => setRailOpen(true)}>
            <Menu size={17} />
          </button>
          <span style={{ fontWeight: 800, fontSize: '0.96rem' }}>
            {tab === 'devices' ? 'Devices' : tab === 'transfers' ? 'Transfers' : tab === 'outbox' ? 'Waiting' : tab === 'clipboard' ? 'Clipboard' : 'Shared Folders'}
          </span>
          <button type="button" className="btn sm primary" onClick={() => handleOpenPair(pairMode)}>
            <Plus size={14} /> Pair
          </button>
        </header>

        <div className="content-scroll">
          {(status.pendingHandoffs || []).length > 0 && (
            <div className="panel-card" style={{ marginBottom: 14, display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 10, flexWrap: 'wrap', borderColor: 'var(--accent)' }}>
              <div style={{ minWidth: 0 }}>
                <div style={{ fontWeight: 700, fontSize: '0.84rem' }}>
                  Link from {status.pendingHandoffs![0].sender_name}
                </div>
                <div style={{ fontSize: '0.76rem', color: 'var(--text-secondary)', wordBreak: 'break-all' }}>
                  {status.pendingHandoffs![0].url}
                </div>
              </div>
              <div style={{ display: 'flex', gap: 8, flexShrink: 0 }}>
                <button
                  type="button"
                  className="btn sm primary"
                  onClick={async () => {
                    const ho = status.pendingHandoffs![0];
                    await openExternalSafeUrl(ho.url);
                    await api.dismissHandoff(ho.id);
                    refreshStatus();
                  }}
                >
                  <ExternalLink size={13} /> Open Link
                </button>
                <button
                  type="button"
                  className="btn sm"
                  onClick={async () => {
                    await api.dismissHandoff(status.pendingHandoffs![0].id);
                    refreshStatus();
                  }}
                >
                  Dismiss
                </button>
              </div>
            </div>
          )}

          {tab === 'devices' && (
            <DevicesView
              devices={status.devices}
              peers={status.peers}
              connectingPeerFp={connectingPeerFp}
              spaces={status.spaces}
              pendingOfferCounts={status.pendingOfferCounts}
              isHostPc={status.isHostPc}
              rtcMode={rtcMode}
              canListenAcoustic={canUseMicrophone()}
              acousticListening={acousticListening}
              onToggleAcousticListen={handleToggleAcousticListen}
              onPairDevice={() => handleOpenPair(pairMode)}
              onOpenSendLater={() => setSendLaterOpen(true)}
              onConnectPeer={handleConnectLanPeer}
              onSendFiles={handleSendFiles}
              onSendFolder={handleSendFolder}
              onSendLink={(d) => { setHandoffUrlDraft(''); setHandoffTarget(d); }}
              onOpenPermissions={(d) => { setRenameDraft(d.name); setPermDevice(d); }}
              onOpenClipboard={async (d) => {
                if (!d.allowClipboard) {
                  await api.updateDevice(d.id, { allowClipboard: true });
                  await refreshStatus();
                  showToast(`Clipboard enabled for ${d.name}`);
                }
                setTab('clipboard');
              }}
              onRemoveDevice={async (d) => {
                await api.removeDevice(d.id);
                refreshStatus();
                showToast(`Disconnected ${d.name}`);
              }}
            />
          )}

          {tab === 'transfers' && (
            <TransferView
              activeTransfers={status.activeTransfers || []}
              batches={transfers}
              history={status.transfers}
              receivedDir={status.receivedDir}
              onOpenReceived={(p) => api.openReceivedFolder(p)}
              onClearDone={() => setTransfers([])}
              onClearHistory={async () => {
                await api.clearTransfers();
                lastTransferTopIdRef.current = null;
                refreshStatus();
                showToast('Transfer history cleared');
              }}
            />
          )}

          {tab === 'outbox' && (
            <OutboxView
              packages={outboxPackages}
              onOpenSendLater={() => setSendLaterOpen(true)}
              onOpenApproval={(pkg) => setApprovalPkg(pkg)}
              onDelete={async (id) => {
                await api.deleteOutbox(id);
                seenReadyOutboxRef.current.delete(id);
                const { data: r } = await api.listOutbox();
                if (r?.ok) setOutboxPackages(r.packages);
                refreshStatus();
                showToast('Removed from Outbox');
              }}
              onToast={showToast}
            />
          )}

          {tab === 'clipboard' && (
            <ClipboardView
              draft={clipDraft}
              onDraftChange={setClipDraft}
              history={status.clipboardHistory || []}
              devices={status.devices}
              isDesktop={isTauriDesktop()}
              autoSyncEnabled={clipAutoSync.enabled}
              autoSyncPaused={clipAutoSync.paused}
              onToggleAutoSync={async (enabled) => {
                const next = await setClipboardAutoSync(enabled);
                setClipAutoSync(next);
                showToast(next.enabled ? 'Auto-sync PC clipboard enabled' : 'Auto-sync PC clipboard off');
              }}
              onToggleAutoSyncPaused={async (paused) => {
                const next = await setClipboardAutoSyncPaused(paused);
                setClipAutoSync(next);
                showToast(next.paused ? 'Auto-sync paused' : 'Auto-sync resumed');
              }}
              onSend={async (text, burnAfterRead = false) => {
                const r = await api.sendClipboard(text, burnAfterRead);
                if (r.data.ok) {
                  if (typeof r.data.clipboardSeq === 'number') lastClipSeqRef.current = r.data.clipboardSeq;
                  await refreshStatus();
                  showToast(burnAfterRead ? 'One-time secret sent (5m TTL)' : 'Sent to synced devices');
                }
              }}
              onReadBurn={async (burnId) => {
                const r = await api.readBurnSecret(burnId);
                if (r.data.ok) {
                  await refreshStatus();
                  showToast('Secret revealed & permanently burned');
                  return { ok: true, text: r.data.text };
                }
                await refreshStatus();
                showToast(r.data.error || 'Secret already burned or expired');
                return { ok: false, error: r.data.error };
              }}
              onHandoffUrl={async (url) => {
                const target = status.devices.find((d) => d.online) || status.devices[0];
                if (!target) {
                  showToast('Pair a device first to open a link remotely.');
                  return;
                }
                setHandoffUrlDraft(url);
                setHandoffTarget(target);
              }}
              onSendImage={async (file, fileName) => {
                const r = await api.sendClipboardImage(file, fileName);
                if (r.ok) {
                  if (typeof r.clipboardSeq === 'number') lastClipSeqRef.current = r.clipboardSeq;
                  await refreshStatus();
                  showToast('Screenshot sent to synced devices');
                } else {
                  showToast(r.error || 'Could not send image');
                }
              }}
              onCopy={async (text) => {
                const ok = await safeCopyText(text);
                showToast(ok ? 'Copied to clipboard' : 'Select and copy the text manually');
              }}
              onCopyImage={async (entry) => {
                if (!entry.image_id || !canWriteClipboardImage()) {
                  showToast('Use Save to download this image.');
                  return;
                }
                try {
                  const res = await fetch(apiUrl(`/api/clipboard/image/${encodeURIComponent(entry.image_id)}`), {
                    credentials: 'include',
                  });
                  const blob = await res.blob();
                  const mime = blob.type || entry.mime || 'image/png';
                  await navigator.clipboard.write([new window.ClipboardItem({ [mime]: blob })]);
                  showToast('Image copied to clipboard');
                } catch {
                  showToast('Could not copy image. Click Save instead.');
                }
              }}
              onClear={async () => {
                await api.clearClipboard();
                setClipDraft('');
                await refreshStatus();
                showToast('Clipboard history cleared');
              }}
              onToggleDeviceClipboard={async (dev) => {
                await api.updateDevice(dev.id, { allowClipboard: !dev.allowClipboard });
                await refreshStatus();
                showToast(`Clipboard ${!dev.allowClipboard ? 'enabled' : 'disabled'} for ${dev.name}`);
              }}
            />
          )}

          {tab === 'folders' && (
            <FoldersView
              spaces={status.spaces}
              devices={status.devices}
              shareLinks={shareLinks}
              onAddFolder={handleAddFolderOpen}
              onUpdatePerm={async (id, permission) => {
                await api.updateSpace(id, { permission });
                refreshStatus();
                showToast('Folder access updated');
              }}
              onRemoveFolder={async (sp) => {
                await api.deleteSpace(sp.id);
                refreshStatus();
                refreshShareLinks();
                showToast(`Stopped sharing ${sp.name}`);
              }}
              onToggleDeviceFolder={handleToggleDeviceFolder}
              onCreateShareLink={async (payload) => {
                const r = await api.createShareLink(payload);
                if (r.data.ok) {
                  await refreshShareLinks();
                  const copyUrl = r.data.dropUrl || r.data.url || r.data.ipUrl;
                  if (copyUrl) await safeCopyText(copyUrl);
                  showToast(payload.mode === 'drop_box' ? 'Blind Drop Box link created & copied' : 'Private link created & copied');
                } else {
                  showToast(r.data.error || 'Could not create link');
                }
              }}
              syncRules={status.syncRules || []}
              onRefreshSync={() => { refreshStatus(); }}
              onToast={showToast}
              onDeleteShareLink={async (code) => {
                await api.deleteShareLink(code);
                await refreshShareLinks();
                showToast('Private link revoked');
              }}
            />
          )}
        </div>
      </main>
      </div>

      {/* Unified 1-Step Pair Device Dialog */}
      <NativeDialog open={pairOpen} title="Pair a Device" onClose={() => setPairOpen(false)}>
        <div style={{ display: 'flex', flexDirection: 'column', alignItems: 'center', gap: 14, textAlign: 'center' }}>
          <div className="segmented-pair" role="tablist" aria-label="Connection mode">
            <button
              type="button"
              role="tab"
              aria-selected={pairMode === 'anywhere'}
              className={pairMode === 'anywhere' ? 'active' : ''}
              onClick={() => { setPairFallbackNote(''); setPairMode('anywhere'); }}
            >
              Any Network
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={pairMode === 'lan'}
              className={pairMode === 'lan' ? 'active' : ''}
              onClick={() => setPairMode('lan')}
            >
              Same Wi-Fi (Offline)
            </button>
          </div>

          {pairFallbackNote && <div className="pair-fallback-banner">{pairFallbackNote}</div>}

          {pairBusy ? (
            <div style={{ padding: '44px 0', color: 'var(--text-secondary)', fontSize: '0.86rem' }}>
              Preparing pairing code…
            </div>
          ) : pairSession ? (
            pairMode === 'anywhere' ? (
              <>
                <img
                  src={apiUrl(`/api/qr.svg?mode=pair&c=${encodeURIComponent(pairSession.code)}`)}
                  alt="Scan QR code to pair device"
                  width={188}
                  height={188}
                  style={{ borderRadius: 14, border: '1px solid var(--border)', background: '#fff', padding: 8 }}
                />
                <div>
                  <div className="pair-code-digits">{formatSixDigitCode(pairSession.code)}</div>
                  <div style={{ fontSize: '0.82rem', color: 'var(--text-secondary)', marginTop: 4 }}>
                    Scan with your camera, or open <strong style={{ color: 'var(--text-primary)' }}>blueink.redlineseal.com</strong>
                  </div>
                </div>

                <div style={{ display: 'flex', gap: 8, width: '100%' }}>
                  <button
                    type="button"
                    className="btn"
                    style={{ flex: 1 }}
                    onClick={async () => {
                      const ok = await safeCopyText(pairSession.connectUrl);
                      setCopiedLink(ok);
                      setTimeout(() => setCopiedLink(false), 1500);
                      showToast(ok ? 'Link copied' : 'Copy link manually');
                    }}
                  >
                    {copiedLink ? <Check size={14} /> : <Copy size={14} />} {copiedLink ? 'Copied' : 'Copy Link'}
                  </button>
                  <button type="button" className="btn" onClick={() => handleOpenPair('anywhere')}>
                    <RefreshCw size={14} /> New Code
                  </button>
                </div>

                <div className={`sound-pair-panel ${soundBroadcasting ? 'active' : ''}`}>
                  <div className="sound-band-row">
                    <button
                      type="button"
                      className={`btn sm ${soundBroadcasting ? 'primary' : ''}`}
                      style={{ flex: 1 }}
                      onClick={() => handleToggleSoundBroadcast()}
                    >
                      {soundBroadcasting ? <Volume2 size={14} /> : <Radio size={14} />}
                      {soundBroadcasting ? 'Stop Nearby Sound' : 'Broadcast Nearby Sound'}
                    </button>
                  </div>
                  <div className="segmented-pair" role="radiogroup" aria-label="Nearby sound mode">
                    <button
                      type="button"
                      role="radio"
                      aria-checked={soundBand === 'ultrasonic'}
                      className={soundBand === 'ultrasonic' ? 'active' : ''}
                      onClick={() => {
                        setSoundBand('ultrasonic');
                        if (soundBroadcasting) handleToggleSoundBroadcast('ultrasonic');
                      }}
                    >
                      Near-Silent
                    </button>
                    <button
                      type="button"
                      role="radio"
                      aria-checked={soundBand === 'audible'}
                      className={soundBand === 'audible' ? 'active' : ''}
                      onClick={() => {
                        setSoundBand('audible');
                        if (soundBroadcasting) handleToggleSoundBroadcast('audible');
                      }}
                    >
                      Soft Chime
                    </button>
                  </div>
                </div>

                <div className="pair-status-row">
                  <span className={`status-dot ${pairSession.connected ? 'ok' : 'warn'}`} />
                  <span>
                    {pairSession.connected
                      ? 'Waiting for device to connect…'
                      : 'Direct link unavailable — switch to Same Wi-Fi or check internet'}
                  </span>
                </div>
              </>
            ) : (
              <>
                <img
                  src={apiUrl(`/api/qr.svg?mode=lan&c=${encodeURIComponent(pairSession.code)}`)}
                  alt="Scan QR code over local Wi-Fi"
                  width={188}
                  height={188}
                  style={{ borderRadius: 14, border: '1px solid var(--border)', background: '#fff', padding: 8 }}
                />
                <div style={{ width: '100%', display: 'flex', flexDirection: 'column', gap: 8 }}>
                  <div style={{ fontSize: '0.82rem', color: 'var(--text-secondary)' }}>
                    Connect on the same Wi-Fi network without internet:
                  </div>
                  <div className="pair-lan-box">{pairSession.lanUrl}</div>
                  <div className="pair-code-digits" style={{ fontSize: '1.5rem' }}>{formatSixDigitCode(pairSession.code)}</div>
                </div>
                <div style={{ display: 'flex', gap: 8, width: '100%' }}>
                  <button
                    type="button"
                    className="btn"
                    style={{ flex: 1 }}
                    onClick={async () => {
                      const ok = await safeCopyText(pairSession.lanUrl);
                      setCopiedLink(ok);
                      setTimeout(() => setCopiedLink(false), 1500);
                      showToast(ok ? 'Wi-Fi address copied' : 'Copy address manually');
                    }}
                  >
                    {copiedLink ? <Check size={14} /> : <Copy size={14} />} {copiedLink ? 'Copied' : 'Copy Address'}
                  </button>
                  <button type="button" className="btn" onClick={() => handleOpenPair('lan')}>
                    <RefreshCw size={14} /> New Code
                  </button>
                </div>
              </>
            )
          ) : null}
        </div>
      </NativeDialog>

      {/* Incoming Connection Consent Dialog */}
      <NativeDialog
        open={pendingConsent.length > 0}
        title="Connection Request"
        closedBy="none"
        onClose={() => {}}
      >
        {pendingConsent[0] && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 14, textAlign: 'center', alignItems: 'center' }}>
            <div className="device-avatar online" style={{ width: 54, height: 54 }}>
              {/mobile|ios|android/i.test(pendingConsent[0].osLabel) ? <Smartphone size={26} /> : <Laptop size={26} />}
            </div>
            <div>
              <div style={{ fontWeight: 800, fontSize: '1.08rem' }}>{pendingConsent[0].deviceName}</div>
              <div style={{ fontSize: '0.84rem', color: 'var(--text-secondary)', marginTop: 4 }}>
                wants to pair with this computer. No folders are shared automatically.
              </div>
            </div>
            {pendingConsent[0].verificationCode && (
              <div className="verify-popover" style={{ width: '100%' }}>
                <div className="verify-popover-label" style={{ justifyContent: 'center' }}>
                  <Lock size={12} />
                  <span>Verification code</span>
                </div>
                <div className="verify-code-mono">{pendingConsent[0].verificationCode}</div>
              </div>
            )}
            <div style={{ display: 'flex', gap: 10, width: '100%' }}>
              <button type="button" className="btn" style={{ flex: 1, height: 42 }} onClick={() => handleRespondConsent(pendingConsent[0], false)}>
                Decline
              </button>
              <button type="button" className="btn primary" style={{ flex: 1, height: 42 }} onClick={() => handleRespondConsent(pendingConsent[0], true)}>
                Accept
              </button>
            </div>
          </div>
        )}
      </NativeDialog>

      {/* Per-Device Permissions Dialog */}
      <NativeDialog
        open={Boolean(permDevice)}
        title={permDevice ? `${permDevice.name} Settings` : 'Device Settings'}
        onClose={() => setPermDevice(null)}
      >
        {permDevice && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
            <form
              className="form-field"
              onSubmit={async (e) => {
                e.preventDefault();
                const clean = renameDraft.trim();
                if (!clean) return;
                const r = await api.updateDevice(permDevice.id, { name: clean });
                if (r.data.ok && r.data.device) {
                  setPermDevice(r.data.device);
                  refreshStatus();
                  showToast('Device renamed');
                }
              }}
            >
              <label htmlFor="dev-rename">Device name</label>
              <div style={{ display: 'flex', gap: 8 }}>
                <input
                  id="dev-rename"
                  className="text-input"
                  value={renameDraft}
                  onChange={(e) => setRenameDraft(e.target.value)}
                  maxLength={64}
                  placeholder="e.g. My Phone"
                />
                <button type="submit" className="btn" disabled={!renameDraft.trim() || renameDraft.trim() === permDevice.name}>
                  Save
                </button>
              </div>
            </form>

            <div className="perm-row">
              <div>
                <div style={{ fontWeight: 700, fontSize: '0.88rem' }}>Clipboard sync</div>
                <div style={{ fontSize: '0.76rem', color: 'var(--text-secondary)' }}>Share copied text with this device</div>
              </div>
              <button
                type="button"
                role="switch"
                className="toggle-switch"
                aria-checked={permDevice.allowClipboard}
                aria-label="Allow clipboard sync"
                onClick={async () => {
                  const r = await api.updateDevice(permDevice.id, { allowClipboard: !permDevice.allowClipboard });
                  if (r.data.ok && r.data.device) {
                    setPermDevice(r.data.device);
                    refreshStatus();
                  }
                }}
              />
            </div>

            <div className="perm-row">
              <div>
                <div style={{ fontWeight: 700, fontSize: '0.88rem' }}>Auto-open links from this device</div>
                <div style={{ fontSize: '0.76rem', color: 'var(--text-secondary)' }}>Off by default (shows a safe 1-click prompt instead)</div>
              </div>
              <button
                type="button"
                role="switch"
                className="toggle-switch"
                aria-checked={Boolean(permDevice.autoOpenLinks)}
                aria-label="Auto-open links from this device"
                onClick={async () => {
                  const r = await api.updateDevice(permDevice.id, { autoOpenLinks: !permDevice.autoOpenLinks });
                  if (r.data.ok && r.data.device) {
                    setPermDevice(r.data.device);
                    refreshStatus();
                  }
                }}
              />
            </div>

            <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
              <div style={{ fontSize: '0.76rem', fontWeight: 700, color: 'var(--text-muted)', textTransform: 'uppercase', letterSpacing: '0.05em' }}>
                Shared folders
              </div>
              {status.spaces.length === 0 ? (
                <div style={{ fontSize: '0.82rem', color: 'var(--text-secondary)' }}>
                  No folders are shared yet. Add one under <strong>Shared Folders</strong>.
                </div>
              ) : (
                status.spaces.map((sp) => {
                  const allowed = permDevice.allowedFolderIds.includes(sp.id);
                  return (
                    <div key={sp.id} className="perm-row">
                      <div style={{ minWidth: 0 }}>
                        <div style={{ fontWeight: 650, fontSize: '0.86rem' }}>{sp.name}</div>
                        <div style={{ fontSize: '0.73rem', color: 'var(--text-muted)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{sp.root_path}</div>
                      </div>
                      <button
                        type="button"
                        role="switch"
                        className="toggle-switch"
                        aria-checked={allowed}
                        aria-label={`Allow ${sp.name}`}
                        onClick={() => handleToggleDeviceFolder(permDevice, sp.id)}
                      />
                    </div>
                  );
                })
              )}
            </div>
          </div>
        )}
      </NativeDialog>

      {/* Share a Folder Dialog */}
      <NativeDialog open={addFolderOpen} title="Share a Folder" onClose={() => setAddFolderOpen(false)}>
        <form onSubmit={handleCreateFolder} style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
          <div className="form-field">
            <label htmlFor="sh-name">Display name</label>
            <input id="sh-name" className="text-input" placeholder="e.g. Photos" value={newFolderName} onChange={(e) => setNewFolderName(e.target.value)} required />
          </div>
          <div className="form-field">
            <label htmlFor="sh-path">Folder on this computer</label>
            <div style={{ display: 'flex', gap: 8 }}>
              <input id="sh-path" className="text-input" placeholder="Choose a folder…" value={newFolderPath} onChange={(e) => setNewFolderPath(e.target.value)} required />
              {isTauriDesktop() && (
                <button
                  type="button"
                  className="btn"
                  onClick={async () => {
                    const p = await pickNativeFolder();
                    if (p) {
                      setNewFolderPath(p);
                      if (!newFolderName) setNewFolderName(p.split(/[\\/]/).filter(Boolean).pop() || 'Shared Folder');
                    }
                  }}
                >
                  Browse
                </button>
              )}
            </div>
          </div>
          <ModernSelect<SpacePermission>
            label="What paired devices can do"
            value={newFolderPerm}
            options={FOLDER_PERM_OPTIONS}
            onChange={setNewFolderPerm}
          />
          {status.devices.length > 0 && (
            <div className="form-field">
              <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                <label>Share with paired devices</label>
                <button
                  type="button"
                  style={{ background: 'none', border: 'none', color: 'var(--accent-text)', fontSize: '0.74rem', fontWeight: 700, padding: 0 }}
                  onClick={() => setNewFolderDeviceIds(
                    newFolderDeviceIds.length === status.devices.length ? [] : status.devices.map((d) => d.id)
                  )}
                >
                  {newFolderDeviceIds.length === status.devices.length ? 'Clear all' : 'Select all'}
                </button>
              </div>
              <div className="folder-device-chips">
                {status.devices.map((dev) => {
                  const checked = newFolderDeviceIds.includes(dev.id);
                  return (
                    <button
                      key={dev.id}
                      type="button"
                      className={`chip-toggle ${checked ? 'active' : ''}`}
                      aria-pressed={checked}
                      onClick={() => setNewFolderDeviceIds((prev) =>
                        prev.includes(dev.id) ? prev.filter((id) => id !== dev.id) : [...prev, dev.id]
                      )}
                    >
                      {dev.name}
                    </button>
                  );
                })}
              </div>
            </div>
          )}
          <button type="submit" className="btn primary" style={{ height: 42 }}>Add Folder</button>
        </form>
      </NativeDialog>

      {/* Settings Dialog */}
      <NativeDialog open={settingsOpen} title="Settings" onClose={() => setSettingsOpen(false)}>
        <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
          {isTauriDesktop() && (
            <div className="perm-row">
              <div>
                <div style={{ fontWeight: 700, fontSize: '0.88rem' }}>Start on login</div>
                <div style={{ fontSize: '0.76rem', color: 'var(--text-secondary)' }}>Open quietly in the background when you sign in</div>
              </div>
              <button
                type="button"
                role="switch"
                className="toggle-switch"
                aria-checked={autostartOn}
                aria-label="Start on login"
                onClick={async () => {
                  const next = await setAutostart(!autostartOn);
                  setAutostartOn(next);
                }}
              />
            </div>
          )}

          {status.isHostPc && (
            <div className="perm-row">
              <div>
                <div style={{ fontWeight: 700, fontSize: '0.88rem' }}>Visible to nearby devices on this Wi-Fi</div>
                <div style={{ fontSize: '0.76rem', color: 'var(--text-secondary)' }}>Let devices on your Wi-Fi spot this computer automatically without typing a code</div>
              </div>
              <button
                type="button"
                role="switch"
                className="toggle-switch"
                aria-checked={status.nearbyVisible !== false}
                aria-label="Visible to nearby devices on this Wi-Fi"
                onClick={async () => {
                  const next = status.nearbyVisible === false;
                  const r = await api.setNearbyVisible(next);
                  if (r.data.ok) {
                    refreshStatus();
                    showToast(next ? 'Visible on this Wi-Fi' : 'Hidden from nearby discovery');
                  }
                }}
              />
            </div>
          )}

          {adapterOptions.length > 0 && (
            <ModernSelect
              label="Active Wi-Fi network"
              value={status.activeIp}
              options={adapterOptions}
              onChange={async (ip) => {
                await api.selectAdapter(ip);
                refreshStatus();
                showToast('Network updated');
              }}
            />
          )}

          {status.firewall?.platform === 'windows' && (
            <button
              type="button"
              className="btn"
              onClick={async () => {
                const r = await api.allowFirewall();
                showToast(r.data.ok ? 'Firewall updated' : (r.data.error || 'Cancelled'));
                refreshStatus();
              }}
            >
              <ShieldCheck size={15} /> {status.firewall.status === 'allowed' ? 'Re-verify Windows Firewall' : 'Allow in Windows Firewall'}
            </button>
          )}

          {status.tapLink && (
            <div className="tap-link-card">
              <div className="perm-row" style={{ padding: 0, border: 'none', background: 'transparent' }}>
                <div>
                  <div style={{ fontWeight: 700, fontSize: '0.88rem' }}>NFC Sticker / Tap Link</div>
                  <div style={{ fontSize: '0.75rem', color: 'var(--text-secondary)' }}>
                    Write to a sticker on your laptop. Tapping any phone asks you to Accept here.
                  </div>
                </div>
                <button
                  type="button"
                  role="switch"
                  className="toggle-switch"
                  aria-checked={status.tapLink.enabled}
                  aria-label="Enable NFC Sticker Tap Link"
                  onClick={async () => {
                    const r = await api.setTapLink(!status.tapLink?.enabled);
                    if (r.data.ok) {
                      refreshStatus();
                      showToast(r.data.tapLink.enabled ? 'Tap Link enabled' : 'Tap Link disabled');
                    }
                  }}
                />
              </div>
              {status.tapLink.enabled && (
                <>
                  <div className="tap-link-url">{status.tapLink.url}</div>
                  <div style={{ display: 'flex', gap: 8 }}>
                    <button
                      type="button"
                      className="btn sm"
                      style={{ flex: 1 }}
                      onClick={async () => {
                        const ok = await safeCopyText(status.tapLink?.url || '');
                        setCopiedTap(ok);
                        setTimeout(() => setCopiedTap(false), 1500);
                        showToast(ok ? 'Tap link copied' : 'Copy tap link manually');
                      }}
                    >
                      {copiedTap ? <Check size={13} /> : <Copy size={13} />} {copiedTap ? 'Copied' : 'Copy Link'}
                    </button>
                    <button
                      type="button"
                      className="btn sm"
                      onClick={async () => {
                        const r = await api.rotateTapLink();
                        if (r.data.ok) {
                          refreshStatus();
                          showToast('New Tap Link created');
                        }
                      }}
                    >
                      <RefreshCw size={13} /> Rotate
                    </button>
                  </div>
                </>
              )}
            </div>
          )}

          {isTauriDesktop() && (
            <AutomationPanel
              hooks={status.hooks || []}
              onChanged={() => { refreshStatus(); }}
              onToast={showToast}
            />
          )}

          {isTauriDesktop() && (
            <div className="perm-row">
              <div>
                <div style={{ fontWeight: 700, fontSize: '0.88rem' }}>BlueInk v{status.version}</div>
                <div style={{ fontSize: '0.76rem', color: 'var(--text-secondary)' }}>
                  {updateInfo?.available ? `Version ${updateInfo.version} ready to install` : 'Updates install right inside the app'}
                </div>
              </div>
              {updateInfo?.available ? (
                <button type="button" className="btn sm primary" disabled={updating} onClick={handleInstallUpdate}>
                  {updating ? 'Installing…' : 'Update'}
                </button>
              ) : (
                <button type="button" className="btn sm" disabled={checkingUpdate} onClick={handleCheckUpdate}>
                  {checkingUpdate ? 'Checking…' : 'Check'}
                </button>
              )}
            </div>
          )}
        </div>
      </NativeDialog>

      {/* Windows Explorer Right-Click "Send with BlueInk" Dialog */}
      <NativeDialog
        open={pendingSendPaths.length > 0}
        title={`Send ${pendingSendPaths.length} item${pendingSendPaths.length === 1 ? '' : 's'}`}
        onClose={() => setPendingSendPaths([])}
      >
        <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <div style={{ fontSize: '0.82rem', color: 'var(--text-secondary)' }}>
            Choose a paired device to receive{' '}
            <strong style={{ color: 'var(--text-primary)' }}>
              {pendingSendPaths.length === 1
                ? pendingSendPaths[0].split(/[\\/]/).pop()
                : `${pendingSendPaths.length} selected files`}
            </strong>
            .
          </div>
          <div className="perm-row" style={{ gap: 10 }}>
            <div>
              <div style={{ fontWeight: 700, fontSize: '0.82rem', display: 'flex', alignItems: 'center', gap: 5 }}>
                <Flame size={13} /> Burn After Read
              </div>
              <div style={{ fontSize: '0.72rem', color: 'var(--text-secondary)' }}>Delete staged offer right after first download</div>
            </div>
            <button
              type="button"
              role="switch"
              className="toggle-switch"
              aria-checked={quickSendBurn}
              aria-label="Burn After Read"
              onClick={() => setQuickSendBurn((v) => !v)}
            />
          </div>
          {status.devices.length === 0 ? (
            <button
              type="button"
              className="btn primary"
              onClick={() => {
                handleOpenPair(pairMode);
              }}
            >
              <Plus size={15} /> Pair a Device First
            </button>
          ) : (
            <div className="quick-send-list">
              {status.devices.map((dev) => (
                <button
                  key={dev.id}
                  type="button"
                  className="quick-send-device"
                  onClick={async () => {
                    const paths = pendingSendPaths;
                    const burnNow = quickSendBurn;
                    setPendingSendPaths([]);
                    setQuickSendBurn(false);
                    const r = await api.sendPathsToDevice(dev.id, paths, burnNow);
                    if (r.data.ok) {
                      refreshStatus();
                      showToast(`Queued ${paths.length} item${paths.length === 1 ? '' : 's'} for ${dev.name}`);
                    } else {
                      showToast(r.data.error || 'Could not queue files');
                    }
                  }}
                >
                  <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
                    {/mobile|ios|android/i.test(dev.osLabel) ? <Smartphone size={18} /> : <Laptop size={18} />}
                    <div>
                      <div style={{ fontWeight: 700, fontSize: '0.88rem' }}>{dev.name}</div>
                      <div style={{ fontSize: '0.73rem', color: 'var(--text-secondary)' }}>
                        {dev.online ? 'Connected' : 'Waiting to reconnect'}
                      </div>
                    </div>
                  </div>
                  <Send size={15} />
                </button>
              ))}
            </div>
          )}
        </div>
      </NativeDialog>

      {/* Cross-OS Instant Handoff Dialog */}
      <NativeDialog
        open={Boolean(handoffTarget)}
        title={handoffTarget ? `Open Link on ${handoffTarget.name}` : 'Open Link on Device'}
        onClose={() => setHandoffTarget(null)}
      >
        <form
          onSubmit={async (e) => {
            e.preventDefault();
            if (!handoffTarget) return;
            const url = handoffUrlDraft.trim();
            if (!/^https?:\/\/\S+$/i.test(url)) {
              showToast('Only http:// and https:// links are allowed.');
              return;
            }
            const r = await api.sendHandoffUrl(handoffTarget.id, url);
            if (r.data.ok) {
              setHandoffTarget(null);
              setHandoffUrlDraft('');
              showToast(`Link sent to ${handoffTarget.name}`);
            } else {
              showToast(r.data.error || 'Could not send link');
            }
          }}
          style={{ display: 'flex', flexDirection: 'column', gap: 12 }}
        >
          <div className="form-field">
            <label htmlFor="ho-url">Link (https:// or http://)</label>
            <input
              id="ho-url"
              className="text-input"
              type="url"
              placeholder="https://example.com"
              value={handoffUrlDraft}
              onChange={(e) => setHandoffUrlDraft(e.target.value)}
              required
            />
          </div>
          <button type="submit" className="btn primary" style={{ height: 40 }}>
            <Send size={14} /> Send to {handoffTarget?.name}
          </button>
        </form>
      </NativeDialog>

      {/* Ctrl+K Command Palette */}
      <NativeDialog open={cmdOpen} title="Quick Actions" onClose={() => setCmdOpen(false)}>
        <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <input
            className="text-input"
            autoFocus
            placeholder="Type a command…"
            value={cmdQuery}
            onChange={(e) => setCmdQuery(e.target.value)}
          />
          <div className="cmd-palette-list">
            {cmdActions.map((act) => (
              <button
                key={act.id}
                type="button"
                className="cmd-palette-item"
                onClick={() => { setCmdOpen(false); act.action(); }}
              >
                <span>{act.label}</span>
              </button>
            ))}
          </div>
        </div>
      </NativeDialog>

      {/* Mobile Bottom Navigation (<= 639px only) */}
      <nav className="mobile-nav" aria-label="Mobile navigation">
        <button type="button" className={tab === 'devices' ? 'active' : ''} onClick={() => setTab('devices')}>
          <Smartphone size={18} /><span>Devices</span>
        </button>
        <button type="button" className={tab === 'transfers' ? 'active' : ''} onClick={() => setTab('transfers')}>
          <Send size={18} /><span>Transfers</span>
        </button>
        <button type="button" className={tab === 'outbox' ? 'active' : ''} onClick={() => setTab('outbox')}>
          <Clock size={18} /><span>Waiting</span>
        </button>
        <button type="button" className={tab === 'clipboard' ? 'active' : ''} onClick={() => setTab('clipboard')}>
          <Clipboard size={18} /><span>Clipboard</span>
        </button>
        <button type="button" className={tab === 'folders' ? 'active' : ''} onClick={() => setTab('folders')}>
          <FolderOpen size={18} /><span>Folders</span>
        </button>
      </nav>

      <SendLaterModal
        open={sendLaterOpen}
        onClose={() => setSendLaterOpen(false)}
        pairedDevices={status.devices}
        defaultRelayUrl={status.anywhere?.relayUrl}
        senderName={status.deviceName}
        onCreated={(pkg) => {
          setOutboxPackages((prev) => [pkg, ...prev]);
          setTab('outbox');
          if (pkg.pickupUrl) {
            void safeCopyText(pkg.pickupUrl);
            showToast('Share link created & copied');
          } else {
            showToast('Saved to Waiting');
          }
          refreshStatus();
        }}
        onToast={showToast}
      />

      <ApprovalSheet
        pkg={approvalPkg}
        onClose={() => setApprovalPkg(null)}
        onApprove={async (pkgId, selectedItemIds, rememberDevice) => {
          const { data: r } = await api.approveOutbox(pkgId, selectedItemIds, rememberDevice);
          if (r?.ok) {
            showToast(`Sending ${r.deliveredCount || selectedItemIds.length} approved item(s)`);
            const { data: list } = await api.listOutbox();
            if (list?.ok) setOutboxPackages(list.packages);
            refreshStatus();
          } else {
            showToast(r?.error || 'Could not release items', 'error');
          }
        }}
        onDecline={async (pkgId) => {
          await api.declineOutbox(pkgId);
          seenReadyOutboxRef.current.delete(pkgId);
          const { data: list } = await api.listOutbox();
          if (list?.ok) setOutboxPackages(list.packages);
          refreshStatus();
          showToast('Pickup request declined');
        }}
      />

      <ToastHost toasts={toasts} variant="desktop" onDismiss={dismissToast} />
    </>
  );
}
