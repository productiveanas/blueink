import { useCallback, useEffect, useRef, useState } from 'react';
import {
  Activity,
  ArrowDownLeft,
  ArrowUpRight,
  Camera,
  Check,
  ChevronRight,
  Clipboard,
  Copy,
  Download,
  ExternalLink,
  File as FileIcon,
  Flame,
  Folder,
  FolderDown,
  FolderOpen,
  FolderUp,
  Home,
  Laptop,
  Link2,
  Lock,
  Mic,
  MicOff,
  Moon,
  MoreHorizontal,
  QrCode,
  RefreshCw,
  Send,
  Settings,
  Smartphone,
  Sun,
  Upload,
  Wifi,
  X,
} from 'lucide-react';
import { api, openExternalSafeUrl } from '../api';
import type { ActiveTransfer, DaemonStatus, DiscoveredPeer, OutboxPackage, PendingConsentRequest } from '../types';
import { SendLaterModal } from './SendLaterModal';
import { ApprovalSheet } from './ApprovalSheet';
import { OutboxView } from './OutboxView';
import type { ToastTone } from './ToastHost';
import { BlueInkLogo } from './BlueInkLogo';
import { QrScannerSheet } from './QrScannerSheet';
import { formatBytes } from '../utils/format';
import { safeCopyText } from '../utils/safeBrowser';
import { startAcousticListener, type AcousticListener } from '../utils/acousticPair';
import { bytesToBase64 } from '../utils/blueinkCrypto';
import {
  BlueInkRelayClient,
  DEFAULT_RELAY_BASE,
  loadSavedRelaySession,
  type RelayFileEntry,
  type RelayHandoff,
  type RelayOffer,
  type RelaySpace,
} from '../utils/blueinkRelayClient';

type MobileTab = 'home' | 'folders' | 'clipboard' | 'activity';

interface ConnectedPeerState {
  mode: 'lan' | 'relay';
  name: string;
  lanUrl?: string;
  verificationCode?: string;
  transportLabel: 'Direct Wi-Fi' | 'Direct P2P' | 'Encrypted Relay';
}

interface LocalTxProgress {
  id: string;
  fileName: string;
  direction: 'incoming' | 'outgoing';
  bytesDone: number;
  totalBytes: number;
  speedBps: number;
  transport: string;
}

interface ReceivedItem {
  id: string;
  fileName: string;
  sizeBytes: number;
  savedUri: string;
  mime: string;
  fromName: string;
}

interface MobileAppProps {
  status: DaemonStatus;
  onRefreshStatus: () => Promise<void>;
  onToast: (msg: string, tone?: ToastTone) => void;
}

interface AndroidUpdateState {
  available: boolean;
  version: string;
  apkUrl: string;
  sha256: string;
  status: 'idle' | 'downloading' | 'verified' | 'needs_permission' | 'error';
  progress: number;
  error?: string;
}

const LAN_PEER_KEY = 'blueink_mobile_lan_peer_v1';

function getEffectiveScheme(): 'light' | 'dark' {
  const meta = document.querySelector('meta[name="color-scheme"]')?.getAttribute('content');
  if (meta === 'dark' || meta === 'light') return meta;
  return window.matchMedia?.('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
}

function compareSemver(a: string, b: string): number {
  const pa = a.replace(/^v/i, '').split('.').map((n) => parseInt(n, 10) || 0);
  const pb = b.replace(/^v/i, '').split('.').map((n) => parseInt(n, 10) || 0);
  for (let i = 0; i < 3; i += 1) {
    if ((pa[i] || 0) !== (pb[i] || 0)) return (pa[i] || 0) - (pb[i] || 0);
  }
  return 0;
}

function parseScannedQr(raw: string): { code?: string; lanUrl?: string; pin?: string } {
  const text = raw.trim();
  const sixDigit = text.replace(/\s+/g, '');
  if (/^\d{6}$/.test(sixDigit)) return { code: sixDigit };
  try {
    const u = new URL(text);
    const code = u.searchParams.get('code') || u.searchParams.get('c') || '';
    const pin = u.searchParams.get('pin') || '';
    if (/^https?:$/i.test(u.protocol) && !u.hostname.includes('redlineseal.com')) {
      return { lanUrl: u.origin, pin: pin || code || undefined };
    }
    if (code) return { code: code.replace(/^pair-/i, '').trim() };
  } catch {
    // fallback regex extraction
  }
  const m = text.match(/(\d{6})/);
  return m ? { code: m[1] } : {};
}

function formatEta(done: number, total: number, bps: number): string {
  if (!total || total <= done || bps <= 0) return '';
  const secs = Math.max(1, Math.round((total - done) / bps));
  if (secs < 60) return `${secs}s left`;
  return `${Math.ceil(secs / 60)}m left`;
}

export function MobileApp({ status, onRefreshStatus, onToast }: MobileAppProps) {
  const [tab, setTab] = useState<MobileTab>('home');
  const [moreSheetOpen, setMoreSheetOpen] = useState(false);
  const [scannerOpen, setScannerOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [hostSheetOpen, setHostSheetOpen] = useState(false);
  const [encPopoverOpen, setEncPopoverOpen] = useState(false);
  const [theme, setTheme] = useState<'light' | 'dark'>(() => getEffectiveScheme());

  const [connectedPeer, setConnectedPeer] = useState<ConnectedPeerState | null>(null);
  const [waitingLabel, setWaitingLabel] = useState<string | null>(null);
  const [codeInput, setCodeInput] = useState('');
  const [manualIp, setManualIp] = useState('');
  const [manualPin, setManualPin] = useState('');
  const [connectingLanFp, setConnectingLanFp] = useState<string | null>(null);
  const [pendingConsent, setPendingConsent] = useState<PendingConsentRequest[]>([]);
  const [respondingConsent, setRespondingConsent] = useState(false);
  const [outboxPackages, setOutboxPackages] = useState<OutboxPackage[]>([]);
  const [sendLaterOpen, setSendLaterOpen] = useState(false);
  const [approvalPkg, setApprovalPkg] = useState<OutboxPackage | null>(null);
  const seenReadyRef = useRef<Set<string>>(new Set());

  const refreshOutbox = useCallback(async () => {
    try {
      const { data: r } = await api.listOutbox();
      if (r?.ok && Array.isArray(r.packages)) {
        setOutboxPackages(r.packages);
        for (const p of r.readyApprovals || []) {
          if (!seenReadyRef.current.has(p.id)) {
            seenReadyRef.current.add(p.id);
            setApprovalPkg((cur) => cur || p);
          }
        }
      }
    } catch {
      // ignore offline
    }
  }, []);

  useEffect(() => {
    void refreshOutbox();
    const t = setInterval(() => void refreshOutbox(), 4000);
    return () => clearInterval(t);
  }, [refreshOutbox]);

  const [localTxs, setLocalTxs] = useState<LocalTxProgress[]>([]);
  const [receivedItems, setReceivedItems] = useState<ReceivedItem[]>([]);
  const [pendingHandoffs, setPendingHandoffs] = useState<RelayHandoff[]>([]);

  // Connected PC Shared Folders state
  const [pcSpaces, setPcSpaces] = useState<RelaySpace[]>([]);
  const [activeSpaceId, setActiveSpaceId] = useState('');
  const [folderSub, setFolderSub] = useState('');
  const [pcFiles, setPcFiles] = useState<RelayFileEntry[]>([]);
  const [foldersLoading, setFoldersLoading] = useState(false);

  // Connected PC Clipboard / Burn / Handoff state
  const [clipText, setClipText] = useState('');
  const [pcRemoteClip, setPcRemoteClip] = useState('');
  const [clipBurn, setClipBurn] = useState(false);
  const [lastBurnId, setLastBurnId] = useState('');
  const [revealedBurn, setRevealedBurn] = useState('');
  const [handoffUrl, setHandoffUrl] = useState('');

  const [listening, setListening] = useState(false);
  const [bleEnabled, setBleEnabled] = useState(false);
  const [bleNearby, setBleNearby] = useState<{ fingerprintHex: string; pairCode: string; rssiDbm: number; closeRange: boolean } | null>(null);
  const [updateState, setUpdateState] = useState<AndroidUpdateState | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [pendingSharePaths, setPendingSharePaths] = useState<{ path: string; name: string }[]>([]);
  const [hostCode, setHostCode] = useState('');

  const relayRef = useRef<BlueInkRelayClient | null>(null);
  const handledOffersRef = useRef<Set<string>>(new Set());
  const lanPollTimerRef = useRef<number | null>(null);
  const listenerRef = useRef<AcousticListener | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const folderUploadInputRef = useRef<HTMLInputElement | null>(null);
  const cameraInputRef = useRef<HTMLInputElement | null>(null);

  const myVersion = window.BlueInkAndroid?.getAppVersion?.() || status.version || '2.2.1';
  const myDeviceName = window.BlueInkAndroid?.getDeviceName?.() || status.deviceName || 'Android Phone';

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

  const upsertLocalTx = useCallback((tx: LocalTxProgress) => {
    setLocalTxs((prev) => {
      const rest = prev.filter((x) => x.id !== tx.id);
      return [tx, ...rest];
    });
  }, []);

  const removeLocalTx = useCallback((id: string) => {
    setLocalTxs((prev) => prev.filter((x) => x.id !== id));
  }, []);

  // Poll incoming LAN / Relay connection requests so PC-initiated connections never time out on Android
  useEffect(() => {
    let active = true;
    const pollPending = async () => {
      try {
        const res = await api.getPendingConsent();
        if (active && res.data.ok) {
          setPendingConsent(res.data.pending || []);
        }
      } catch {
        // transient
      }
    };
    void pollPending();
    const timer = window.setInterval(() => { void pollPending(); }, 1800);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, []);

  const handleRespondConsent = async (req: PendingConsentRequest, accept: boolean) => {
    setRespondingConsent(true);
    try {
      const r = await api.respondConsent(req.reqId, accept);
      setPendingConsent((prev) => prev.filter((x) => x.reqId !== req.reqId));
      if (!accept) {
        onToast(`Declined ${req.deviceName}`, 'info');
        return;
      }
      if (!r.data.ok) {
        onToast('Could not accept connection request', 'error');
        return;
      }
      await onRefreshStatus();
      // If PC sent its LAN URL, check if we can talk back directly without opening a second prompt
      if (req.callerLanUrl) {
        const probe = await api.mobilePollLan(req.callerLanUrl).catch(() => null);
        if (probe?.data?.ok && probe.data.status === 'accepted' && probe.data.authenticated) {
          try {
            localStorage.setItem(LAN_PEER_KEY, JSON.stringify({ name: req.deviceName, lanUrl: req.callerLanUrl }));
          } catch { /* ignore */ }
          setConnectedPeer({
            mode: 'lan',
            name: probe.data.deviceName || req.deviceName,
            lanUrl: req.callerLanUrl,
            transportLabel: 'Direct Wi-Fi',
          });
        }
      }
      setMoreSheetOpen(false);
      setTab('home');
      onToast(`Connected to ${req.deviceName}`, 'success');
    } catch {
      onToast('Connection response failed', 'error');
    } finally {
      setRespondingConsent(false);
    }
  };

  // Save incoming file bytes directly to public Downloads/BlueInk on Android (or browser download fallback)
  const saveReceivedBytes = useCallback(
    (bytes: Uint8Array, fileName: string, mime: string, fromName: string) => {
      let savedUri = '';
      try {
        if (window.BlueInkAndroid?.saveBase64ToDownloads) {
          savedUri = window.BlueInkAndroid.saveBase64ToDownloads(fileName, mime || '*/*', bytesToBase64(bytes)) || '';
        }
      } catch {
        savedUri = '';
      }
      if (!savedUri) {
        const copy = new Uint8Array(bytes.byteLength);
        copy.set(bytes);
        const blob = new Blob([copy], { type: mime || 'application/octet-stream' });
        const url = URL.createObjectURL(blob);
        const a = document.createElement('a');
        a.href = url;
        a.download = fileName;
        a.click();
        setTimeout(() => URL.revokeObjectURL(url), 5000);
      }
      setReceivedItems((prev) => [
        {
          id: `rx_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`,
          fileName,
          sizeBytes: bytes.byteLength,
          savedUri,
          mime: mime || '*/*',
          fromName,
        },
        ...prev.slice(0, 29),
      ]);
      onToast(`Saved ${fileName} to Downloads/BlueInk`, 'success');
    },
    [onToast]
  );

  // Guard accidental refresh/pull-to-refresh during active transfers
  const activeTransfers: ActiveTransfer[] = status.activeTransfers || [];
  const hasActiveTx = activeTransfers.length > 0 || localTxs.length > 0;
  useEffect(() => {
    if (!hasActiveTx) return;
    const onBeforeUnload = (e: BeforeUnloadEvent) => {
      e.preventDefault();
      e.returnValue = '';
    };
    window.addEventListener('beforeunload', onBeforeUnload);
    return () => window.removeEventListener('beforeunload', onBeforeUnload);
  }, [hasActiveTx]);

  // Sync real prettified Android model name into local daemon once on mount
  useEffect(() => {
    const realName = window.BlueInkAndroid?.getDeviceName?.();
    if (realName && realName.trim() && status.deviceName === 'Android Phone') {
      api.mobileRenameSelf(realName.trim()).then(() => onRefreshStatus()).catch(() => {});
    }
  }, [status.deviceName, onRefreshStatus]);

  // Native Android zero-OOM streaming LAN download listeners
  const dlMetaRef = useRef<Record<string, { fileName: string; fromName: string; mime: string }>>({});
  useEffect(() => {
    const onProgress = (ev: Event) => {
      const d = (ev as CustomEvent<{ txId: string; bytesDone: number; totalBytes: number; speedBps: number }>).detail;
      if (!d?.txId) return;
      const meta = dlMetaRef.current[d.txId];
      upsertLocalTx({
        id: d.txId,
        fileName: meta?.fileName || 'Downloading…',
        direction: 'incoming',
        bytesDone: Number(d.bytesDone || 0),
        totalBytes: Number(d.totalBytes || 0),
        speedBps: Number(d.speedBps || 0),
        transport: 'Direct Wi-Fi',
      });
    };
    const onDone = (ev: Event) => {
      const d = (ev as CustomEvent<{ txId: string; ok: boolean; savedUri?: string; sizeBytes?: number; fileName?: string; mime?: string; error?: string }>).detail;
      if (!d?.txId) return;
      const meta = dlMetaRef.current[d.txId];
      delete dlMetaRef.current[d.txId];
      removeLocalTx(d.txId);
      if (d.ok) {
        const fname = d.fileName || meta?.fileName || 'file';
        setReceivedItems((prev) => [
          {
            id: `rx_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`,
            fileName: fname,
            sizeBytes: Number(d.sizeBytes || 0),
            savedUri: d.savedUri || '',
            mime: d.mime || meta?.mime || '*/*',
            fromName: meta?.fromName || 'Paired PC',
          },
          ...prev.slice(0, 29),
        ]);
        onToast(`Saved ${fname} to Downloads/BlueInk`, 'success');
      } else {
        onToast(d.error || 'Download failed', 'error');
      }
    };
    window.addEventListener('blueink-android-dl-progress', onProgress);
    window.addEventListener('blueink-android-dl-done', onDone);
    return () => {
      window.removeEventListener('blueink-android-dl-progress', onProgress);
      window.removeEventListener('blueink-android-dl-done', onDone);
    };
  }, [upsertLocalTx, removeLocalTx, onToast]);

  // Zero-OOM helper: streams Relay / WebRTC downloads straight to Android disk via begin/write/finish bridge
  const downloadViaRelayToDownloads = useCallback(
    async (
      txId: string,
      params: { offerId?: string; spaceId?: string; relPath?: string; fileName: string; mime?: string; totalBytes?: number },
      fromName: string
    ) => {
      const client = relayRef.current;
      if (!client?.connected) throw new Error('Not connected to computer');
      const bridge = window.BlueInkAndroid;
      const hasDiskStream = Boolean(
        bridge?.beginDownloadStream && bridge?.writeDownloadChunkB64 && bridge?.finishDownloadStream
      );
      if (hasDiskStream) {
        const streamId = bridge!.beginDownloadStream!(params.fileName, params.mime || 'application/octet-stream');
        if (!streamId) throw new Error('Could not open download file on device');
        try {
          const meta = await client.downloadFileToSink(
            params,
            {
              write: (off, chunk) => {
                const ok = bridge!.writeDownloadChunkB64!(streamId, off, bytesToBase64(chunk));
                if (!ok) throw new Error('Could not write chunk to phone storage');
              },
            },
            (done, total, bps) => {
              upsertLocalTx({
                id: txId,
                fileName: params.fileName,
                direction: 'incoming',
                bytesDone: done,
                totalBytes: total,
                speedBps: bps,
                transport: client.transportMode === 'p2p' ? 'Direct P2P' : 'Encrypted Relay',
              });
            }
          );
          const finalName = meta.fileName || params.fileName;
          const finalMime = meta.mime || params.mime || '*/*';
          const savedUri = bridge!.finishDownloadStream!(streamId, finalName, finalMime);
          if (!savedUri) throw new Error('Could not save file to Downloads/BlueInk');
          setReceivedItems((prev) => [
            {
              id: `rx_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`,
              fileName: finalName,
              sizeBytes: meta.bytesWritten,
              savedUri,
              mime: finalMime,
              fromName,
            },
            ...prev.slice(0, 29),
          ]);
          onToast(`Saved ${finalName} to Downloads/BlueInk`, 'success');
        } catch (err) {
          bridge?.abortDownloadStream?.(streamId);
          throw err;
        }
      } else {
        const dl = await client.downloadFileToBytes(params, (done, total, bps) => {
          upsertLocalTx({
            id: txId,
            fileName: params.fileName,
            direction: 'incoming',
            bytesDone: done,
            totalBytes: total,
            speedBps: bps,
            transport: client.transportMode === 'p2p' ? 'Direct P2P' : 'Encrypted Relay',
          });
        });
        saveReceivedBytes(dl.bytes, dl.fileName || params.fileName, dl.mime || params.mime || '*/*', fromName);
      }
    },
    [upsertLocalTx, saveReceivedBytes, onToast]
  );

  // Restore saved LAN or Relay session cleanly on app restart
  useEffect(() => {
    const savedLan = (() => {
      try {
        const raw = localStorage.getItem(LAN_PEER_KEY);
        return raw ? (JSON.parse(raw) as { name: string; lanUrl: string }) : null;
      } catch {
        return null;
      }
    })();
    if (savedLan?.lanUrl) {
      api.mobilePollLan(savedLan.lanUrl).then((r) => {
        if (r.data.ok && r.data.status === 'accepted' && r.data.authenticated) {
          setConnectedPeer({
            mode: 'lan',
            name: r.data.deviceName || savedLan.name || 'Paired PC',
            lanUrl: savedLan.lanUrl,
            transportLabel: 'Direct Wi-Fi',
          });
        }
      }).catch(() => {});
      return;
    }
    const savedRelay = loadSavedRelaySession();
    if (savedRelay) {
      const client = new BlueInkRelayClient(savedRelay.relayUrl || DEFAULT_RELAY_BASE, {
        onStatus: (st, detail) => {
          if (st === 'connected') {
            setConnectedPeer({
              mode: 'relay',
              name: detail || savedRelay.hostDeviceName || 'Paired PC',
              verificationCode: client.verificationCode,
              transportLabel: client.transportMode === 'p2p' ? 'Direct P2P' : 'Encrypted Relay',
            });
          }
        },
        onTransportChange: (mode) => {
          setConnectedPeer((prev) =>
            prev && prev.mode === 'relay'
              ? { ...prev, transportLabel: mode === 'p2p' ? 'Direct P2P' : 'Encrypted Relay' }
              : prev
          );
        },
        onHandoff: (ho) => setPendingHandoffs((prev) => [ho, ...prev.slice(0, 4)]),
        onClipboard: (txt, burnId) => {
          if (burnId) setLastBurnId(burnId);
          else if (txt) setPcRemoteClip(txt);
        },
      });
      relayRef.current = client;
      client.resume(savedRelay);
    }
  }, []);

  // Listen for native Android BLE proximity handoff events (~30-50 cm)
  useEffect(() => {
    const onNearby = (ev: Event) => {
      const detail = (ev as CustomEvent<{ fingerprintHex: string; pairCode: string; rssiDbm: number; closeRange: boolean }>).detail;
      if (detail?.pairCode) setBleNearby(detail);
    };
    const onBleStatus = (ev: Event) => {
      const detail = (ev as CustomEvent<{ enabled?: boolean; error?: string }>).detail;
      if (typeof detail?.enabled === 'boolean') setBleEnabled(detail.enabled);
      if (detail?.error) onToast(detail.error, 'error');
    };
    window.addEventListener('blueink-ble-nearby', onNearby);
    window.addEventListener('blueink-ble-status', onBleStatus);
    return () => {
      window.removeEventListener('blueink-ble-nearby', onNearby);
      window.removeEventListener('blueink-ble-status', onBleStatus);
    };
  }, [onToast]);

  // Handle Android system Back gesture gracefully
  useEffect(() => {
    window.__blueinkHandleBack = () => {
      if (scannerOpen) { setScannerOpen(false); return true; }
      if (encPopoverOpen) { setEncPopoverOpen(false); return true; }
      if (moreSheetOpen) { setMoreSheetOpen(false); return true; }
      if (settingsOpen) { setSettingsOpen(false); return true; }
      if (hostSheetOpen) { setHostSheetOpen(false); return true; }
      if (tab === 'folders' && folderSub) {
        const parts = folderSub.split('/').filter(Boolean);
        parts.pop();
        setFolderSub(parts.join('/'));
        return true;
      }
      if (tab !== 'home') { setTab('home'); return true; }
      return false;
    };
    return () => {
      delete window.__blueinkHandleBack;
    };
  }, [scannerOpen, encPopoverOpen, moreSheetOpen, settingsOpen, hostSheetOpen, tab, folderSub]);

  // In-app verified Android updater check
  const checkForAndroidUpdate = useCallback(async (silent = true) => {
    setCheckingUpdate(true);
    try {
      const r = await fetch('https://api.github.com/repos/productiveanas/blueink/releases/latest', {
        headers: { Accept: 'application/vnd.github+json' },
      });
      if (!r.ok) {
        if (!silent) onToast('Could not check for updates', 'error');
        return;
      }
      const rel = (await r.json()) as {
        tag_name?: string;
        assets?: { name: string; browser_download_url: string }[];
      };
      const remoteVer = String(rel.tag_name || '').replace(/^v/i, '');
      const apkAsset = (rel.assets || []).find((a) => a.name.toLowerCase().endsWith('_android-arm64.apk'));
      const sumAsset = (rel.assets || []).find((a) => a.name === 'SHA256SUMS.txt');
      if (!remoteVer || !apkAsset) {
        if (!silent) onToast('You are on the latest version', 'success');
        return;
      }
      if (compareSemver(remoteVer, myVersion) > 0) {
        let expectedSha = '';
        if (sumAsset) {
          const sumTxt = await fetch(sumAsset.browser_download_url).then((x) => (x.ok ? x.text() : '')).catch(() => '');
          const line = sumTxt.split('\n').find((l) => l.includes(apkAsset.name));
          if (line) expectedSha = line.trim().split(/\s+/)[0] || '';
        }
        setUpdateState({
          available: true,
          version: remoteVer,
          apkUrl: apkAsset.browser_download_url,
          sha256: expectedSha,
          status: 'idle',
          progress: 0,
        });
        if (!silent) onToast(`BlueInk v${remoteVer} is ready`, 'info');
      } else {
        setUpdateState(null);
        if (!silent) onToast(`You are on the latest version (v${myVersion})`, 'success');
      }
    } catch {
      if (!silent) onToast('Check your internet connection', 'error');
    } finally {
      setCheckingUpdate(false);
    }
  }, [myVersion, onToast]);

  useEffect(() => {
    checkForAndroidUpdate(true);
    const onUpd = (ev: Event) => {
      const d = (ev as CustomEvent<{ status?: string; progress?: number; error?: string }>).detail || {};
      setUpdateState((prev) =>
        prev
          ? {
              ...prev,
              status: (d.status as AndroidUpdateState['status']) || prev.status,
              progress: typeof d.progress === 'number' ? d.progress : prev.progress,
              error: d.error,
            }
          : prev
      );
      if (d.status === 'error' && d.error) onToast(d.error, 'error');
      if (d.status === 'needs_permission') onToast('Allow "Install unknown apps" to complete update', 'info');
    };
    window.addEventListener('blueink-android-update-progress', onUpd);
    return () => window.removeEventListener('blueink-android-update-progress', onUpd);
  }, [checkForAndroidUpdate, onToast]);

  // Android Share Sheet inbox & folder completion listeners
  useEffect(() => {
    const drain = () => {
      try {
        const raw = window.BlueInkAndroid?.takePendingSharedItems?.();
        if (!raw) return;
        const items = JSON.parse(raw) as { type: string; path?: string; name?: string; url?: string }[];
        const files = items.filter((i) => i.type === 'file' && i.path).map((i) => ({ path: i.path!, name: i.name || 'shared_file' }));
        const urlItem = items.find((i) => i.type === 'url' && i.url);
        if (files.length > 0) {
          setPendingSharePaths((prev) => [...prev, ...files]);
          setTab('home');
          onToast(`${files.length} shared item(s) ready to send`, 'info');
        }
        if (urlItem?.url) {
          setHandoffUrl(urlItem.url);
          setTab('clipboard');
          onToast('Shared link ready to open on PC', 'info');
        }
      } catch {
        // ignore parse errors
      }
    };
    const onFolderDone = (ev: Event) => {
      const d = (ev as CustomEvent<{ ok?: boolean; cancelled?: boolean; count?: number; folder?: string; error?: string }>).detail;
      if (d?.cancelled) return;
      if (d?.ok) {
        onRefreshStatus();
        onToast(`Sent ${d.count} file(s) from ${d.folder || 'folder'}`, 'success');
      } else if (d?.error) {
        onToast(d.error, 'error');
      }
    };
    drain();
    window.addEventListener('blueink-android-share', drain);
    window.addEventListener('blueink-android-folder-done', onFolderDone);
    return () => {
      window.removeEventListener('blueink-android-share', drain);
      window.removeEventListener('blueink-android-folder-done', onFolderDone);
    };
  }, [onRefreshStatus, onToast]);

  useEffect(() => () => {
    listenerRef.current?.stop();
    relayRef.current?.stop(false);
    if (lanPollTimerRef.current !== null) window.clearTimeout(lanPollTimerRef.current);
  }, []);

  // Poll connected PC inbox (offers + handoffs + clipboard) across BOTH LAN and Relay
  useEffect(() => {
    if (!connectedPeer) return;
    let cancelled = false;

    const downloadIncomingOffer = async (offer: RelayOffer) => {
      if (handledOffersRef.current.has(offer.offerId)) return;
      handledOffersRef.current.add(offer.offerId);
      const txId = `rx_${offer.offerId}`;
      upsertLocalTx({
        id: txId,
        fileName: offer.fileName,
        direction: 'incoming',
        bytesDone: 0,
        totalBytes: offer.sizeBytes || 0,
        speedBps: 0,
        transport: connectedPeer.transportLabel,
      });
      try {
        if (connectedPeer.mode === 'lan' && connectedPeer.lanUrl) {
          const proxyUrl = api.mobileLanDownloadUrl(connectedPeer.lanUrl, `/api/device/offer/${encodeURIComponent(offer.offerId)}`);
          if (window.BlueInkAndroid?.downloadLanUrlToDownloads) {
            dlMetaRef.current[txId] = { fileName: offer.fileName, fromName: connectedPeer.name, mime: offer.mime || '*/*' };
            window.BlueInkAndroid.downloadLanUrlToDownloads(txId, proxyUrl, offer.fileName, offer.mime || '*/*', offer.sizeBytes || 0);
            return;
          }
          const res = await fetch(proxyUrl);
          if (!res.ok) throw new Error('Could not download file from PC');
          const bytes = new Uint8Array(await res.arrayBuffer());
          saveReceivedBytes(bytes, offer.fileName, offer.mime || '*/*', connectedPeer.name);
        } else if (relayRef.current?.connected) {
          await downloadViaRelayToDownloads(
            txId,
            { offerId: offer.offerId, fileName: offer.fileName, mime: offer.mime, totalBytes: offer.sizeBytes },
            connectedPeer.name
          );
        }
      } catch (e) {
        onToast(e instanceof Error ? e.message : 'Incoming transfer failed', 'error');
      } finally {
        if (!dlMetaRef.current[txId]) removeLocalTx(txId);
      }
    };

    const tick = async () => {
      if (cancelled) return;
      try {
        if (connectedPeer.mode === 'lan' && connectedPeer.lanUrl) {
          const r = await api.mobileLanProxy<{
            ok?: boolean;
            offers?: RelayOffer[];
            pendingHandoffs?: RelayHandoff[];
          }>({
            lanUrl: connectedPeer.lanUrl,
            method: 'GET',
            path: '/api/device/inbox',
          });
          if (r.data?.ok) {
            const offers = Array.isArray(r.data.offers) ? r.data.offers : [];
            const hos = Array.isArray(r.data.pendingHandoffs) ? r.data.pendingHandoffs : [];
            if (hos.length > 0) setPendingHandoffs((prev) => [...hos, ...prev].slice(0, 6));
            for (const o of offers) {
              void downloadIncomingOffer(o);
            }
          }
        } else if (connectedPeer.mode === 'relay' && relayRef.current?.connected) {
          const inbox = await relayRef.current.pollInbox();
          if (inbox.clipboardText) setPcRemoteClip(inbox.clipboardText);
          if (inbox.handoffs.length > 0) setPendingHandoffs((prev) => [...inbox.handoffs, ...prev].slice(0, 6));
          for (const o of inbox.offers) {
            void downloadIncomingOffer(o);
          }
        }
      } catch {
        // transient hiccup
      }
      if (!cancelled) {
        lanPollTimerRef.current = window.setTimeout(tick, connectedPeer.mode === 'lan' ? 2200 : 3500);
      }
    };
    void tick();
    return () => {
      cancelled = true;
      if (lanPollTimerRef.current !== null) window.clearTimeout(lanPollTimerRef.current);
    };
  }, [connectedPeer, upsertLocalTx, removeLocalTx, saveReceivedBytes, downloadViaRelayToDownloads, onToast]);

  // Load PC shared folders whenever Folders tab is opened or path changes
  const loadPcFolders = useCallback(
    async (spaceOverride?: string, subOverride?: string) => {
      if (!connectedPeer) return;
      setFoldersLoading(true);
      try {
        const wantedSpace = spaceOverride !== undefined ? spaceOverride : activeSpaceId;
        const wantedSub = subOverride !== undefined ? subOverride : folderSub;
        if (connectedPeer.mode === 'lan' && connectedPeer.lanUrl) {
          const spRes = await api.mobileLanProxy<{ ok?: boolean; spaces?: RelaySpace[] }>({
            lanUrl: connectedPeer.lanUrl,
            method: 'GET',
            path: '/api/spaces',
          });
          const spaces = Array.isArray(spRes.data?.spaces) ? spRes.data.spaces : [];
          setPcSpaces(spaces);
          const pickId = wantedSpace && spaces.some((s) => s.id === wantedSpace) ? wantedSpace : spaces[0]?.id || '';
          setActiveSpaceId(pickId);
          if (pickId) {
            const fRes = await api.mobileLanProxy<{ ok?: boolean; files?: Record<string, unknown>[]; entries?: Record<string, unknown>[] }>({
              lanUrl: connectedPeer.lanUrl,
              method: 'GET',
              path: `/api/files?space=${encodeURIComponent(pickId)}&sub=${encodeURIComponent(wantedSub)}`,
            });
            const raw = Array.isArray(fRes.data?.files)
              ? fRes.data.files
              : Array.isArray(fRes.data?.entries)
              ? fRes.data.entries
              : [];
            setPcFiles(
              raw.map((o) => ({
                name: String(o.name || ''),
                path: String(o.path || o.relPath || o.name || ''),
                isDir: Boolean(o.isDir ?? o.is_dir),
                sizeBytes: Number(o.sizeBytes ?? o.size_bytes ?? o.size ?? 0),
                modifiedUnix: Number(o.modifiedUnix ?? o.modified_unix ?? 0),
              }))
            );
          } else {
            setPcFiles([]);
          }
        } else if (connectedPeer.mode === 'relay' && relayRef.current?.connected) {
          const spaces = await relayRef.current.listSpaces();
          setPcSpaces(spaces);
          const pickId = wantedSpace && spaces.some((s) => s.id === wantedSpace) ? wantedSpace : spaces[0]?.id || '';
          setActiveSpaceId(pickId);
          if (pickId) {
            const files = await relayRef.current.listFiles(pickId, wantedSub);
            setPcFiles(files);
          } else {
            setPcFiles([]);
          }
        }
      } catch (e) {
        onToast(e instanceof Error ? e.message : 'Could not load PC folders', 'error');
      } finally {
        setFoldersLoading(false);
      }
    },
    [connectedPeer, activeSpaceId, folderSub, onToast]
  );

  useEffect(() => {
    if (tab === 'folders' && connectedPeer) {
      void loadPcFolders();
    }
  }, [tab, connectedPeer, activeSpaceId, folderSub, loadPcFolders]);

  const disconnectPeer = () => {
    relayRef.current?.stop(true);
    relayRef.current = null;
    try { localStorage.removeItem(LAN_PEER_KEY); } catch { /* ignore */ }
    setConnectedPeer(null);
    setPcSpaces([]);
    setPcFiles([]);
    setActiveSpaceId('');
    setFolderSub('');
    setWaitingLabel(null);
    onToast('Disconnected', 'info');
  };

  // Direct Wi-Fi LAN pairing with polling until PC clicks Accept
  const connectOverLan = async (
    lanUrl: string,
    peerName: string,
    pin?: string,
    quietOnUnreachable = false
  ): Promise<'connected' | 'declined' | 'unreachable'> => {
    const cleanUrl = lanUrl.trim().replace(/\/+$/, '');
    if (!/^https?:\/\//i.test(cleanUrl)) {
      if (!quietOnUnreachable) onToast('Enter a valid IP URL like http://192.168.1.25:4310', 'error');
      return 'unreachable';
    }
    setWaitingLabel(pin ? `Pairing with ${peerName}…` : `Waiting for ${peerName} to accept…`);
    try {
      const r = await api.mobileConnectLan({ lanUrl: cleanUrl, pin: pin || undefined, deviceName: myDeviceName, peerName });
      if (!r.data.ok) {
        setWaitingLabel(null);
        if (!quietOnUnreachable) {
          onToast('Direct Wi-Fi timed out — click Allow in Windows Firewall on your PC, or use a 6-digit code.', 'error');
        }
        return 'unreachable';
      }
      if (r.data.status === 'accepted' && r.data.authenticated) {
        const name = r.data.deviceName || peerName;
        try { localStorage.setItem(LAN_PEER_KEY, JSON.stringify({ name, lanUrl: cleanUrl })); } catch { /* ignore */ }
        relayRef.current?.stop(true);
        relayRef.current = null;
        setConnectedPeer({ mode: 'lan', name, lanUrl: cleanUrl, transportLabel: 'Direct Wi-Fi' });
        setWaitingLabel(null);
        setMoreSheetOpen(false);
        setTab('home');
        onToast(`Connected to ${name}`, 'success');
        return 'connected';
      }
      // Poll /api/mobile/poll-lan every 800ms until PC accepts or declines
      const deadline = Date.now() + 60_000;
      while (Date.now() < deadline) {
        await new Promise((res) => setTimeout(res, 800));
        const pr = await api.mobilePollLan(cleanUrl);
        if (pr.data.status === 'accepted' && pr.data.authenticated) {
          const name = pr.data.deviceName || peerName;
          try { localStorage.setItem(LAN_PEER_KEY, JSON.stringify({ name, lanUrl: cleanUrl })); } catch { /* ignore */ }
          relayRef.current?.stop(true);
          relayRef.current = null;
          setConnectedPeer({ mode: 'lan', name, lanUrl: cleanUrl, transportLabel: 'Direct Wi-Fi' });
          setWaitingLabel(null);
          setMoreSheetOpen(false);
          setTab('home');
          onToast(`Connected to ${name}`, 'success');
          return 'connected';
        }
        if (pr.data.status === 'declined' || pr.data.status === 'expired') {
          setWaitingLabel(null);
          onToast(`${peerName} declined the request`, 'error');
          return 'declined';
        }
      }
      setWaitingLabel(null);
      if (!quietOnUnreachable) {
        onToast('Timed out waiting for approval — check your computer screen.', 'error');
      }
      return 'unreachable';
    } catch {
      setWaitingLabel(null);
      if (!quietOnUnreachable) {
        onToast('Direct Wi-Fi timed out — click Allow in Windows Firewall on your PC, or use a 6-digit code.', 'error');
      }
      return 'unreachable';
    }
  };

  // 100% IN-APP E2EE Relay pairing (ZERO Chrome / external browser kick-out!)
  const connectOverRelayInApp = async (rawCode: string) => {
    const clean = rawCode.replace(/\s+/g, '').trim();
    if (!clean) {
      onToast('Enter the 6-digit code from your computer', 'error');
      return;
    }
    relayRef.current?.stop(true);
    const client = new BlueInkRelayClient(DEFAULT_RELAY_BASE, {
      onStatus: (st, detail) => {
        if (st === 'waiting') setWaitingLabel(`Waiting for ${detail || 'computer'} to accept…`);
        if (st === 'declined') setWaitingLabel(null);
      },
      onTransportChange: (mode) => {
        setConnectedPeer((prev) =>
          prev && prev.mode === 'relay'
            ? { ...prev, transportLabel: mode === 'p2p' ? 'Direct P2P' : 'Encrypted Relay' }
            : prev
        );
      },
      onHandoff: (ho) => setPendingHandoffs((prev) => [ho, ...prev.slice(0, 4)]),
      onClipboard: (txt, burnId) => {
        if (burnId) setLastBurnId(burnId);
        else if (txt) setPcRemoteClip(txt);
      },
    });
    relayRef.current = client;
    setWaitingLabel('Connecting securely…');
    const res = await client.connect(clean, myDeviceName, 'android');
    setWaitingLabel(null);
    if (res.ok) {
      try { localStorage.removeItem(LAN_PEER_KEY); } catch { /* ignore */ }
      setConnectedPeer({
        mode: 'relay',
        name: res.hostDeviceName || 'Paired PC',
        verificationCode: res.verificationCode,
        transportLabel: client.transportMode === 'p2p' ? 'Direct P2P' : 'Encrypted Relay',
      });
      setCodeInput('');
      setMoreSheetOpen(false);
      setTab('home');
      onToast(`Connected to ${res.hostDeviceName || 'computer'}`, 'success');
    } else {
      onToast(res.error || 'Could not connect with that code', 'error');
    }
  };

  const handleConnectNearbyPeer = async (peer: DiscoveredPeer) => {
    setConnectingLanFp(peer.fingerprint);
    try {
      const hasFallback = Boolean(
        peer.fallback_lan_url && peer.fallback_lan_url.trimEnd() !== peer.lan_url.trimEnd()
      );
      const hasRelay = Boolean(peer.relay_code && peer.relay_code.trim());
      let outcome = await connectOverLan(peer.lan_url, peer.device_name, undefined, hasFallback || hasRelay);
      if (outcome === 'unreachable' && hasFallback && peer.fallback_lan_url) {
        outcome = await connectOverLan(peer.fallback_lan_url, peer.device_name, undefined, hasRelay);
      }
      if (outcome === 'unreachable' && hasRelay && peer.relay_code) {
        onToast('Direct Wi-Fi blocked — connecting via Encrypted Relay…', 'loading');
        await connectOverRelayInApp(peer.relay_code);
      } else if (outcome === 'unreachable') {
        onToast('Direct Wi-Fi timed out — click Allow in Windows Firewall on your PC, or use a 6-digit code.', 'error');
      }
    } finally {
      setConnectingLanFp(null);
    }
  };

  const handleQrDetected = (raw: string) => {
    setScannerOpen(false);
    const parsed = parseScannedQr(raw);
    if (parsed.lanUrl) {
      void connectOverLan(parsed.lanUrl, 'Paired PC', parsed.pin);
    } else if (parsed.code) {
      setCodeInput(parsed.code);
      void connectOverRelayInApp(parsed.code);
    } else {
      onToast('Not a BlueInk QR code', 'error');
    }
  };

  const handleUploadFiles = async (files: FileList | null, targetSpaceId?: string) => {
    if (!files || !files.length) return;
    if (!connectedPeer) {
      onToast('Connect to a computer first', 'info');
      return;
    }
    const arr = Array.from(files);
    let okCount = 0;
    for (const f of arr) {
      const rel = (f as File & { webkitRelativePath?: string }).webkitRelativePath || f.name;
      const fullRel = targetSpaceId && folderSub ? `${folderSub}/${rel}` : rel;
      const txId = `tx_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`;
      const started = Date.now();
      upsertLocalTx({
        id: txId,
        fileName: f.name,
        direction: 'outgoing',
        bytesDone: 0,
        totalBytes: f.size,
        speedBps: 0,
        transport: connectedPeer.transportLabel,
      });
      try {
        if (connectedPeer.mode === 'lan' && connectedPeer.lanUrl) {
          const url = api.mobilePushLanUrl({
            lanUrl: connectedPeer.lanUrl,
            relPath: fullRel,
            sender: myDeviceName,
            totalBytes: f.size,
            space: targetSpaceId,
          });
          const res = await fetch(url, { method: 'POST', body: f });
          if (!res.ok) throw new Error('Transfer failed');
          const elapsed = Math.max(0.1, (Date.now() - started) / 1000);
          upsertLocalTx({
            id: txId,
            fileName: f.name,
            direction: 'outgoing',
            bytesDone: f.size,
            totalBytes: f.size,
            speedBps: f.size / elapsed,
            transport: 'Direct Wi-Fi',
          });
          okCount += 1;
        } else if (connectedPeer.mode === 'relay' && relayRef.current?.connected) {
          await relayRef.current.uploadFile(f, {
            relPath: fullRel,
            spaceId: targetSpaceId,
            onProgress: (done, total, bps) => {
              upsertLocalTx({
                id: txId,
                fileName: f.name,
                direction: 'outgoing',
                bytesDone: done,
                totalBytes: total,
                speedBps: bps,
                transport: 'Encrypted Relay',
              });
            },
          });
          okCount += 1;
        }
      } catch (e) {
        onToast(e instanceof Error ? e.message : `Failed to send ${f.name}`, 'error');
      } finally {
        removeLocalTx(txId);
      }
    }
    onRefreshStatus();
    if (targetSpaceId) void loadPcFolders();
    if (okCount > 0) onToast(`Sent ${okCount}/${arr.length} file(s) to ${connectedPeer.name}`, 'success');
  };

  const handlePickAndSendFolder = () => {
    if (connectedPeer?.mode === 'lan' && connectedPeer.lanUrl && window.BlueInkAndroid?.pickFolderAndPush) {
      window.BlueInkAndroid.pickFolderAndPush(
        JSON.stringify({ mode: 'lan_push', lanUrl: connectedPeer.lanUrl, sender: myDeviceName })
      );
      return;
    }
    if (!connectedPeer) {
      onToast('Connect to a computer first', 'info');
      return;
    }
    folderUploadInputRef.current?.click();
  };

  const handleDownloadPcFile = async (entry: RelayFileEntry) => {
    if (!connectedPeer || !activeSpaceId) return;
    const txId = `dl_${entry.path}`;
    upsertLocalTx({
      id: txId,
      fileName: entry.name,
      direction: 'incoming',
      bytesDone: 0,
      totalBytes: entry.sizeBytes,
      speedBps: 0,
      transport: connectedPeer.transportLabel,
    });
    try {
      if (connectedPeer.mode === 'lan' && connectedPeer.lanUrl) {
        const dlPath = `/api/download?space=${encodeURIComponent(activeSpaceId)}&path=${encodeURIComponent(entry.path)}`;
        const proxyUrl = api.mobileLanDownloadUrl(connectedPeer.lanUrl, dlPath);
        if (window.BlueInkAndroid?.downloadLanUrlToDownloads) {
          dlMetaRef.current[txId] = { fileName: entry.name, fromName: connectedPeer.name, mime: '*/*' };
          window.BlueInkAndroid.downloadLanUrlToDownloads(txId, proxyUrl, entry.name, '*/*', entry.sizeBytes);
          return;
        }
        const res = await fetch(proxyUrl);
        if (!res.ok) throw new Error('Download failed');
        const bytes = new Uint8Array(await res.arrayBuffer());
        saveReceivedBytes(bytes, entry.name, res.headers.get('content-type') || '*/*', connectedPeer.name);
      } else if (connectedPeer.mode === 'relay' && relayRef.current?.connected) {
        await downloadViaRelayToDownloads(
          txId,
          { spaceId: activeSpaceId, relPath: entry.path, fileName: entry.name, totalBytes: entry.sizeBytes },
          connectedPeer.name
        );
      }
    } catch (e) {
      onToast(e instanceof Error ? e.message : 'Download failed', 'error');
    } finally {
      if (!dlMetaRef.current[txId]) removeLocalTx(txId);
    }
  };

  const handleDownloadFolderZip = async () => {
    if (!connectedPeer || !activeSpaceId) return;
    const zipLabel = `${folderSub.split('/').filter(Boolean).pop() || pcSpaces.find((s) => s.id === activeSpaceId)?.name || 'folder'}.zip`;
    const txId = `zip_${Date.now()}`;
    upsertLocalTx({
      id: txId,
      fileName: zipLabel,
      direction: 'incoming',
      bytesDone: 0,
      totalBytes: 0,
      speedBps: 0,
      transport: connectedPeer.transportLabel,
    });
    try {
      if (connectedPeer.mode === 'lan' && connectedPeer.lanUrl) {
        const zipPath = `/api/download/zip?space=${encodeURIComponent(activeSpaceId)}&path=${encodeURIComponent(folderSub)}`;
        const proxyUrl = api.mobileLanDownloadUrl(connectedPeer.lanUrl, zipPath);
        if (window.BlueInkAndroid?.downloadLanUrlToDownloads) {
          dlMetaRef.current[txId] = { fileName: zipLabel, fromName: connectedPeer.name, mime: 'application/zip' };
          window.BlueInkAndroid.downloadLanUrlToDownloads(txId, proxyUrl, zipLabel, 'application/zip', 0);
          return;
        }
        const res = await fetch(proxyUrl);
        if (!res.ok) throw new Error('Could not download folder ZIP');
        const bytes = new Uint8Array(await res.arrayBuffer());
        saveReceivedBytes(bytes, zipLabel, 'application/zip', connectedPeer.name);
      } else if (connectedPeer.mode === 'relay' && relayRef.current?.connected) {
        onToast('Preparing folder ZIP on PC…', 'loading');
        const prep = await relayRef.current.prepareFolderZip(activeSpaceId, folderSub);
        await downloadViaRelayToDownloads(
          txId,
          { offerId: prep.offerId, fileName: prep.fileName || zipLabel, mime: 'application/zip', totalBytes: prep.sizeBytes },
          connectedPeer.name
        );
      }
    } catch (e) {
      onToast(e instanceof Error ? e.message : 'Folder ZIP failed', 'error');
    } finally {
      if (!dlMetaRef.current[txId]) removeLocalTx(txId);
    }
  };

  const handleSendClipboardToPc = async () => {
    if (!connectedPeer) {
      onToast('Connect to a computer first', 'info');
      setTab('home');
      return;
    }
    const text = clipText.trim();
    if (!text) return;
    try {
      if (connectedPeer.mode === 'lan' && connectedPeer.lanUrl) {
        const r = await api.mobileLanProxy<{ ok?: boolean; burnId?: string; error?: string }>({
          lanUrl: connectedPeer.lanUrl,
          method: 'POST',
          path: '/api/clipboard',
          body: { text, burnAfterRead: clipBurn },
        });
        if (!r.data?.ok) throw new Error(r.data?.error || 'Could not send clipboard');
      } else if (connectedPeer.mode === 'relay' && relayRef.current?.connected) {
        const r = await relayRef.current.setClipboard(text, clipBurn);
        if (r.ok === false) throw new Error(String(r.error || 'Could not send clipboard'));
      }
      if (clipBurn) {
        setClipText('');
        setClipBurn(false);
        onToast(`One-time secret sent to ${connectedPeer.name}`, 'success');
      } else {
        onToast(`Clipboard sent to ${connectedPeer.name}`, 'success');
      }
    } catch (e) {
      onToast(e instanceof Error ? e.message : 'Failed to sync clipboard', 'error');
    }
  };

  const handleRevealBurnSecret = async () => {
    if (!lastBurnId || !connectedPeer) return;
    try {
      if (connectedPeer.mode === 'lan' && connectedPeer.lanUrl) {
        const r = await api.mobileLanProxy<{ ok?: boolean; text?: string; error?: string }>({
          lanUrl: connectedPeer.lanUrl,
          method: 'POST',
          path: `/api/burn/${encodeURIComponent(lastBurnId)}/read`,
        });
        if (r.data?.ok && r.data.text != null) {
          setRevealedBurn(r.data.text);
          setLastBurnId('');
          onToast('Secret revealed & burned', 'success');
        } else {
          onToast(r.data?.error || 'Secret already burned or expired', 'error');
        }
      } else if (relayRef.current?.connected) {
        const r = await relayRef.current.readBurnSecret(lastBurnId);
        if (r.ok && r.text != null) {
          setRevealedBurn(String(r.text));
          setLastBurnId('');
          onToast('Secret revealed & burned', 'success');
        } else {
          onToast(String(r.error || 'Secret already burned or expired'), 'error');
        }
      }
    } catch {
      onToast('Could not read secret', 'error');
    }
  };

  const handleSendHandoffToPc = async () => {
    if (!connectedPeer) {
      onToast('Connect to a computer first', 'info');
      setTab('home');
      return;
    }
    const url = handoffUrl.trim();
    if (!/^https?:\/\/\S+$/i.test(url)) {
      onToast('Only http:// or https:// links are allowed', 'error');
      return;
    }
    try {
      if (connectedPeer.mode === 'lan' && connectedPeer.lanUrl) {
        const r = await api.mobileLanProxy<{ ok?: boolean; error?: string }>({
          lanUrl: connectedPeer.lanUrl,
          method: 'POST',
          path: '/api/handoff',
          body: { url },
        });
        if (!r.data?.ok) throw new Error(r.data?.error || 'Rejected link');
      } else if (relayRef.current?.connected) {
        const r = await relayRef.current.sendHandoffUrl(url);
        if (r.ok === false) throw new Error(String(r.error || 'Rejected link'));
      }
      setHandoffUrl('');
      onToast(`Opened link on ${connectedPeer.name}`, 'success');
    } catch (e) {
      onToast(e instanceof Error ? e.message : 'Failed to send link', 'error');
    }
  };

  const handleToggleSoundListen = async () => {
    if (listening) {
      listenerRef.current?.stop();
      listenerRef.current = null;
      setListening(false);
      return;
    }
    setMoreSheetOpen(false);
    setListening(true);
    onToast('Listening for nearby pairing tone…', 'loading');
    listenerRef.current = await startAcousticListener({
      timeoutMs: 20000,
      onDetected: (det) => {
        listenerRef.current?.stop();
        listenerRef.current = null;
        setListening(false);
        setCodeInput(det.code);
        void connectOverRelayInApp(det.code);
      },
      onError: (msg) => {
        listenerRef.current?.stop();
        listenerRef.current = null;
        setListening(false);
        onToast(msg, 'error');
      },
    });
  };

  const openHostMode = async () => {
    setMoreSheetOpen(false);
    setHostSheetOpen(true);
    const r = await api.startPairingSession();
    if (r.data.ok) setHostCode(r.data.code);
  };

  const allLiveTxs: LocalTxProgress[] = [
    ...localTxs,
    ...activeTransfers.map((t) => ({
      id: t.id,
      fileName: t.fileName,
      direction: (t.direction === 'incoming' ? 'incoming' : 'outgoing') as 'incoming' | 'outgoing',
      bytesDone: t.bytesDone,
      totalBytes: t.totalBytes,
      speedBps: t.speedBps,
      transport: t.transport === 'lan_turbo' ? 'Direct Wi-Fi' : t.transport,
    })),
  ];
  const primaryActive = allLiveTxs[0] || null;
  const activeSpaceObj = pcSpaces.find((s) => s.id === activeSpaceId);
  const canUploadToActiveSpace = activeSpaceObj?.permission === 'drop_two_way';
  const peers = status.peers || [];
  const activeConsent = pendingConsent[0] || null;

  return (
    <div
      className="mobile-app-shell"
      style={{
        overscrollBehaviorY: 'contain',
        paddingTop: 'env(safe-area-inset-top)',
        paddingBottom: 'calc(76px + env(safe-area-inset-bottom))',
      }}
    >
      {/* Hidden shared file/folder/camera inputs */}
      <input
        ref={fileInputRef}
        type="file"
        multiple
        hidden
        onChange={(e) => {
          void handleUploadFiles(e.target.files, tab === 'folders' && canUploadToActiveSpace ? activeSpaceId : undefined);
          e.target.value = '';
        }}
      />
      <input
        ref={folderUploadInputRef}
        type="file"
        multiple
        hidden
        {...({ webkitdirectory: '', directory: '' } as Record<string, string>)}
        onChange={(e) => {
          void handleUploadFiles(e.target.files, tab === 'folders' && canUploadToActiveSpace ? activeSpaceId : undefined);
          e.target.value = '';
        }}
      />
      <input
        ref={cameraInputRef}
        type="file"
        accept="image/*"
        capture="environment"
        hidden
        onChange={(e) => {
          void handleUploadFiles(e.target.files);
          e.target.value = '';
        }}
      />

      {/* Unified Calm Native Header */}
      <header className="mobile-header">
        <div className="bi-header-brand">
          <BlueInkLogo size={28} />
          <div className="bi-brand-text">
            <span className="bi-brand-name">Blue<span>Ink</span></span>
            {connectedPeer ? (
              <span className="bi-brand-sub">
                <span className="bi-status-dot online" />
                {connectedPeer.name} · {connectedPeer.transportLabel}
              </span>
            ) : (
              <span className="bi-brand-sub">{myDeviceName}</span>
            )}
          </div>
        </div>
        <div className="bi-header-actions">
          {connectedPeer && (
            <button
              type="button"
              className="enc-pill"
              onClick={() => setEncPopoverOpen(true)}
              aria-label="Encryption details"
            >
              <Lock size={11} />
              <span>Encrypted</span>
            </button>
          )}
          <button
            type="button"
            className="icon-btn bordered"
            aria-label="Settings"
            onClick={() => setSettingsOpen(true)}
          >
            <Settings size={17} />
          </button>
        </div>
      </header>

      {/* In-app verified Android Update Banner */}
      {updateState?.available && (
        <div className="mobile-update-banner">
          <div className="bi-row-between">
            <div style={{ minWidth: 0 }}>
              <div className="bi-banner-title">Update ready · v{updateState.version}</div>
              <div className="bi-banner-sub">
                {updateState.status === 'downloading'
                  ? `Downloading ${updateState.progress}%…`
                  : updateState.status === 'needs_permission'
                  ? 'Tap Allow unknown apps to finish'
                  : 'Verified SHA-256 · keeps paired devices'}
              </div>
            </div>
            <button
              type="button"
              className="btn sm primary"
              disabled={updateState.status === 'downloading'}
              onClick={() => {
                window.BlueInkAndroid?.downloadAndInstallUpdate?.(
                  updateState.apkUrl,
                  updateState.sha256,
                  updateState.version
                );
              }}
            >
              <Download size={13} />
              {updateState.status === 'downloading' ? `${updateState.progress}%` : 'Update'}
            </button>
          </div>
          {updateState.status === 'downloading' && (
            <div className="progress-track">
              <div className="progress-fill" style={{ width: `${updateState.progress}%` }} />
            </div>
          )}
        </div>
      )}

      {/* Incoming Handoff Link Banner */}
      {pendingHandoffs.length > 0 && (
        <div className="mobile-handoff-banner">
          <div className="bi-handoff-meta">
            <ExternalLink size={15} />
            <span className="bi-truncate">{pendingHandoffs[0].url}</span>
          </div>
          <div className="bi-inline-actions">
            <button
              type="button"
              className="btn sm primary"
              onClick={() => {
                const ho = pendingHandoffs[0];
                setPendingHandoffs((p) => p.slice(1));
                void openExternalSafeUrl(ho.url);
              }}
            >
              Open
            </button>
            <button type="button" className="icon-btn" onClick={() => setPendingHandoffs((p) => p.slice(1))} aria-label="Dismiss link">
              <X size={15} />
            </button>
          </div>
        </div>
      )}

      {/* Waiting for approval indicator */}
      {waitingLabel && (
        <div className="mobile-waiting-bar">
          <RefreshCw size={14} className="bi-spin" />
          <span className="bi-truncate" style={{ flex: 1 }}>{waitingLabel}</span>
          <button
            type="button"
            className="btn sm"
            onClick={() => {
              relayRef.current?.stop(false);
              setWaitingLabel(null);
            }}
          >
            Cancel
          </button>
        </div>
      )}

      {/* Persistent live transfer progress bar visible from any tab */}
      {primaryActive && tab !== 'home' && (
        <button type="button" className="mobile-live-strip" onClick={() => setTab('home')}>
          <div className="bi-row-between" style={{ width: '100%' }}>
            <span className="bi-live-name">
              {primaryActive.direction === 'incoming' ? <ArrowDownLeft size={14} color="#34d399" /> : <ArrowUpRight size={14} color="#60a5fa" />}
              <span className="bi-truncate">{primaryActive.fileName}</span>
            </span>
            <span className="tabular bi-live-stat">
              {primaryActive.totalBytes > 0 ? `${Math.min(100, Math.round((primaryActive.bytesDone / primaryActive.totalBytes) * 100))}%` : '…'} · {formatBytes(primaryActive.speedBps)}/s
            </span>
          </div>
          <div className="progress-track" style={{ width: '100%' }}>
            <div
              className="progress-fill"
              style={{
                width: `${primaryActive.totalBytes > 0 ? Math.min(100, Math.round((primaryActive.bytesDone / primaryActive.totalBytes) * 100)) : 20}%`,
              }}
            />
          </div>
        </button>
      )}

      <main className="mobile-scroll">
        {/* TAB 1: HOME (Calm, uncluttered unified entry + connected workspace) */}
        {tab === 'home' && (
          <div className="bi-stack">
            {/* BLE proximity banner when a close-range device is detected */}
            {bleNearby && (
              <div className="nearby-peer-card" style={{ borderColor: 'var(--ok)' }}>
                <div className="device-avatar online" style={{ width: 38, height: 38 }}><Smartphone size={17} /></div>
                <div style={{ minWidth: 0, flex: 1 }}>
                  <div className="bi-row-title">{bleNearby.closeRange ? 'Device right next to you' : 'Nearby BlueInk device'}</div>
                  <div className="mono bi-row-sub">Code {bleNearby.pairCode} · {bleNearby.rssiDbm} dBm</div>
                </div>
                <button
                  type="button"
                  className="btn sm primary"
                  onClick={() => {
                    const code = bleNearby.pairCode;
                    setBleNearby(null);
                    void connectOverRelayInApp(code);
                  }}
                >
                  Connect
                </button>
              </div>
            )}

            {!connectedPeer ? (
              <>
                {/* 1-Tap Nearby on Wi-Fi */}
                {peers.length > 0 && (
                  <div className="panel-card bi-stack-sm">
                    <div className="bi-row-between">
                      <span className="bi-section-label">Nearby on this Wi-Fi</span>
                      <button type="button" className="icon-btn" onClick={() => onRefreshStatus()} aria-label="Refresh nearby">
                        <RefreshCw size={14} />
                      </button>
                    </div>
                    {peers.map((p) => (
                      <div key={p.fingerprint} className="nearby-peer-card">
                        <div className="device-avatar online" style={{ width: 40, height: 40 }}>
                          {/android|ios/i.test(p.os_label) ? <Smartphone size={18} /> : <Laptop size={18} />}
                        </div>
                        <div style={{ minWidth: 0, flex: 1 }}>
                          <div className="bi-row-title bi-truncate">{p.device_name}</div>
                          <div className="bi-row-sub">{p.os_label} · Direct Wi-Fi</div>
                        </div>
                        <button
                          type="button"
                          className="btn sm primary"
                          disabled={connectingLanFp === p.fingerprint}
                          onClick={() => void handleConnectNearbyPeer(p)}
                        >
                          {connectingLanFp === p.fingerprint ? (
                            <><RefreshCw size={13} className="bi-spin" /> Waiting…</>
                          ) : (
                            'Connect'
                          )}
                        </button>
                      </div>
                    ))}
                  </div>
                )}

                {/* Calm Primary Connect Card */}
                <div className="panel-card bi-empty-connect">
                  <div className="bi-empty-icon"><Laptop size={24} /></div>
                  <div className="bi-card-title">Connect to your computer</div>
                  <div className="bi-muted-copy">
                    Scan the QR code on your computer or enter its 6-digit code to share files privately.
                  </div>
                  <button type="button" className="btn primary bi-touch-lg" onClick={() => setScannerOpen(true)}>
                    <QrCode size={18} /> Scan Computer QR
                  </button>

                  <form
                    className="mobile-code-bar"
                    onSubmit={(e) => {
                      e.preventDefault();
                      void connectOverRelayInApp(codeInput);
                    }}
                  >
                    <input
                      className="mobile-code-input mono"
                      inputMode="numeric"
                      maxLength={6}
                      placeholder="000 000"
                      aria-label="6-digit pairing code"
                      value={codeInput}
                      onChange={(e) => setCodeInput(e.target.value.replace(/\D/g, ''))}
                    />
                    <button type="submit" className="btn sm primary bi-touch-sm" disabled={codeInput.length < 6}>
                      Join
                    </button>
                  </form>

                  <button type="button" className="mobile-more-trigger" onClick={() => setMoreSheetOpen(true)}>
                    <MoreHorizontal size={16} />
                    <span>More ways to connect</span>
                  </button>
                  <button type="button" className="btn bi-touch" style={{ width: '100%' }} onClick={() => setSendLaterOpen(true)}>
                    <Link2 size={15} />
                    <span>
                      Send Offline / Share Link
                      {outboxPackages.filter((p) => p.status === 'waiting' || p.status === 'ready_for_approval').length > 0
                        ? ` (${outboxPackages.filter((p) => p.status === 'waiting' || p.status === 'ready_for_approval').length})`
                        : ''}
                    </span>
                  </button>
                </div>
              </>
            ) : (
              <div className="drop-canvas">
                <div className="bi-row-between" style={{ width: '100%' }}>
                  <div className="bi-conn-chip">
                    <span className="bi-status-dot online" />
                    <Laptop size={14} />
                    <span>{connectedPeer.name}</span>
                  </div>
                  <button type="button" className="btn sm" onClick={disconnectPeer}>Disconnect</button>
                </div>
                <button type="button" className="btn primary bi-touch-lg" style={{ width: '100%' }} onClick={() => fileInputRef.current?.click()}>
                  <Upload size={18} /> Send Files or Photos
                </button>
                <div className="bi-btn-grid-2" style={{ width: '100%' }}>
                  <button type="button" className="btn bi-touch" onClick={handlePickAndSendFolder}>
                    <FolderUp size={17} /> Send Folder
                  </button>
                  <button type="button" className="btn bi-touch" onClick={() => cameraInputRef.current?.click()}>
                    <Camera size={17} /> Take Photo
                  </button>
                </div>
                <button type="button" className="btn bi-touch" style={{ width: '100%' }} onClick={() => setSendLaterOpen(true)}>
                  <Link2 size={16} />
                  <span>
                    Send Offline / Share Link
                    {outboxPackages.filter((p) => p.status === 'waiting' || p.status === 'ready_for_approval').length > 0
                      ? ` (${outboxPackages.filter((p) => p.status === 'waiting' || p.status === 'ready_for_approval').length})`
                      : ''}
                  </span>
                </button>
              </div>
            )}

            {outboxPackages.some((p) => p.status === 'ready_for_approval') && (
              <div className="panel-card bi-row-between" style={{ borderColor: 'var(--accent)' }}>
                <span style={{ fontSize: '0.84rem', fontWeight: 700 }}>
                  Waiting items ready to release
                </span>
                <button
                  type="button"
                  className="btn sm primary"
                  onClick={() => {
                    const ready = outboxPackages.find((p) => p.status === 'ready_for_approval');
                    if (ready) setApprovalPkg(ready);
                  }}
                >
                  Review
                </button>
              </div>
            )}

            {pendingSharePaths.length > 0 && (
              <div className="panel-card bi-row-between" style={{ borderColor: 'var(--accent)' }}>
                <span style={{ fontSize: '0.84rem', fontWeight: 700 }}>{pendingSharePaths.length} shared file(s) ready</span>
                <button
                  type="button"
                  className="btn sm primary"
                  onClick={async () => {
                    const target = status.devices[0];
                    if (target) {
                      await api.sendPathsToDevice(target.id, pendingSharePaths.map((x) => x.path));
                      setPendingSharePaths([]);
                      onRefreshStatus();
                      onToast(`Queued for ${target.name}`, 'success');
                    } else {
                      setMoreSheetOpen(true);
                    }
                  }}
                >
                  Send Now
                </button>
              </div>
            )}

            {/* Live Transfer Progress Tiles */}
            {allLiveTxs.map((tx) => {
              const pct = tx.totalBytes > 0 ? Math.min(100, Math.round((tx.bytesDone / tx.totalBytes) * 100)) : 0;
              const eta = formatEta(tx.bytesDone, tx.totalBytes, tx.speedBps);
              return (
                <div key={tx.id} className="transfer-tile">
                  <div className="bi-row-between">
                    <span className="bi-tx-name">
                      {tx.direction === 'incoming' ? <ArrowDownLeft size={15} color="#34d399" /> : <ArrowUpRight size={15} color="#60a5fa" />}
                      <span className="bi-truncate">{tx.fileName}</span>
                    </span>
                    <span className="status-pill accent tabular">{pct}%</span>
                  </div>
                  <div className="bi-tx-meta tabular">
                    {tx.direction === 'incoming' ? 'Receiving' : 'Sending'} · {formatBytes(tx.bytesDone)} / {formatBytes(tx.totalBytes)} · {formatBytes(tx.speedBps)}/s{eta ? ` · ${eta}` : ''}
                  </div>
                  <div className="progress-track">
                    <div className="progress-fill" style={{ width: `${pct}%` }} />
                  </div>
                </div>
              );
            })}

            {/* Recent items preview when connected or when files arrived */}
            {(connectedPeer || receivedItems.length > 0) && (
              <div className="panel-card bi-stack-sm">
                <div className="bi-row-between">
                  <span className="bi-section-label">Recent Files</span>
                  {(receivedItems.length > 0 || status.transfers.length > 0) && (
                    <button type="button" className="bi-crumb" style={{ color: 'var(--accent-text)', fontSize: '0.76rem' }} onClick={() => setTab('activity')}>
                      See all
                    </button>
                  )}
                </div>
                {receivedItems.length === 0 && status.transfers.length === 0 ? (
                  <div className="bi-muted-copy">
                    Incoming files save automatically to <strong>Downloads/BlueInk</strong>.
                  </div>
                ) : (
                  <>
                    {receivedItems.slice(0, 3).map((it) => (
                      <div key={it.id} className="folder-row">
                        <div className="bi-row-main">
                          <FileIcon size={17} color="var(--ok-text)" />
                          <div style={{ minWidth: 0 }}>
                            <div className="bi-row-title bi-truncate">{it.fileName}</div>
                            <div className="bi-row-sub">From {it.fromName} · {formatBytes(it.sizeBytes)}</div>
                          </div>
                        </div>
                        {it.savedUri && window.BlueInkAndroid?.openSavedFile && (
                          <button
                            type="button"
                            className="btn sm"
                            onClick={() => window.BlueInkAndroid?.openSavedFile?.(it.savedUri, it.mime)}
                          >
                            Open
                          </button>
                        )}
                      </div>
                    ))}
                    {receivedItems.length === 0 && status.transfers.slice(0, 3).map((tr) => (
                      <div key={tr.id} className="folder-row">
                        <div className="bi-row-main">
                          <FileIcon size={16} color="var(--text-muted)" />
                          <div style={{ minWidth: 0 }}>
                            <div className="bi-row-title bi-truncate">{tr.file_name}</div>
                            <div className="bi-row-sub">
                              {tr.direction === 'received' ? 'From' : 'To'} {tr.device_name} · {formatBytes(tr.size_bytes)}
                            </div>
                          </div>
                        </div>
                        {tr.direction === 'received' && window.BlueInkAndroid?.openSavedFile && (
                          <button
                            type="button"
                            className="btn sm"
                            onClick={() => {
                              const saved = window.BlueInkAndroid?.saveToPublicDownloads?.(tr.saved_path, tr.file_name, '*/*');
                              window.BlueInkAndroid?.openSavedFile?.(saved || tr.saved_path, '*/*');
                            }}
                          >
                            Open
                          </button>
                        )}
                      </div>
                    ))}
                  </>
                )}
              </div>
            )}
          </div>
        )}

        {/* TAB 2: PC SHARED FOLDERS */}
        {tab === 'folders' && (
          <div className="bi-stack">
            {!connectedPeer ? (
              <div className="panel-card bi-empty-connect">
                <div className="bi-empty-icon"><FolderOpen size={24} /></div>
                <div className="bi-card-title">Shared PC Folders</div>
                <div className="bi-muted-copy">
                  Connect to a computer to browse its shared folders, download files or ZIPs, and upload directly.
                </div>
                <button type="button" className="btn primary bi-touch" onClick={() => setTab('home')}>
                  Connect to Computer
                </button>
              </div>
            ) : (
              <div className="panel-card bi-stack-sm">
                <div className="bi-row-between">
                  <div className="bi-section-label">{connectedPeer.name} Folders</div>
                  <button type="button" className="icon-btn" onClick={() => void loadPcFolders()} aria-label="Refresh folders">
                    <RefreshCw size={15} className={foldersLoading ? 'bi-spin' : ''} />
                  </button>
                </div>
                {pcSpaces.length === 0 ? (
                  <div className="bi-muted-copy">
                    No folders are shared with this phone yet. On your computer, open this device&apos;s settings and allow a folder.
                  </div>
                ) : (
                  <>
                    <div className="bi-pill-scroll">
                      {pcSpaces.map((sp) => (
                        <button
                          key={sp.id}
                          type="button"
                          className={`bi-space-pill ${activeSpaceId === sp.id ? 'active' : ''}`}
                          onClick={() => { setActiveSpaceId(sp.id); setFolderSub(''); }}
                        >
                          <Folder size={13} /> {sp.name}
                        </button>
                      ))}
                    </div>

                    <div className="bi-row-between" style={{ flexWrap: 'wrap', gap: 8 }}>
                      <div className="bi-breadcrumb">
                        <button type="button" className="bi-crumb" onClick={() => setFolderSub('')}>
                          {activeSpaceObj?.name || 'Root'}
                        </button>
                        {folderSub.split('/').filter(Boolean).map((seg, i, arr) => {
                          const target = arr.slice(0, i + 1).join('/');
                          return (
                            <span key={target} className="bi-crumb-wrap">
                              <ChevronRight size={13} />
                              <button type="button" className="bi-crumb" onClick={() => setFolderSub(target)}>
                                {seg}
                              </button>
                            </span>
                          );
                        })}
                      </div>
                      <div className="bi-inline-actions">
                        {activeSpaceObj?.permission !== 'view_only' && (
                          <button type="button" className="btn sm" onClick={handleDownloadFolderZip}>
                            <FolderDown size={14} /> ZIP
                          </button>
                        )}
                        {canUploadToActiveSpace && (
                          <button type="button" className="btn sm primary" onClick={() => fileInputRef.current?.click()}>
                            <Upload size={14} /> Upload
                          </button>
                        )}
                      </div>
                    </div>

                    <div className="bi-stack-xs">
                      {foldersLoading && pcFiles.length === 0 ? (
                        <div className="bi-muted-copy">Loading folder contents…</div>
                      ) : pcFiles.length === 0 ? (
                        <div className="bi-muted-copy">This folder is empty.</div>
                      ) : (
                        pcFiles.map((entry) => (
                          <div key={entry.path} className="folder-row">
                            <button
                              type="button"
                              className="bi-row-main bi-row-btn"
                              onClick={() => {
                                if (entry.isDir) setFolderSub(entry.path);
                                else void handleDownloadPcFile(entry);
                              }}
                            >
                              {entry.isDir ? <Folder size={18} color="var(--accent-text)" /> : <FileIcon size={17} color="var(--text-secondary)" />}
                              <div style={{ minWidth: 0, textAlign: 'left' }}>
                                <div className="bi-row-title bi-truncate">{entry.name}</div>
                                <div className="bi-row-sub">
                                  {entry.isDir ? 'Folder' : formatBytes(entry.sizeBytes)}
                                </div>
                              </div>
                            </button>
                            {!entry.isDir && activeSpaceObj?.permission !== 'view_only' && (
                              <button type="button" className="icon-btn bordered" onClick={() => void handleDownloadPcFile(entry)} aria-label={`Download ${entry.name}`}>
                                <Download size={15} />
                              </button>
                            )}
                          </div>
                        ))
                      )}
                    </div>
                  </>
                )}
              </div>
            )}
          </div>
        )}

        {/* TAB 3: CLIPBOARD, BURN-AFTER-READ & HANDOFF */}
        {tab === 'clipboard' && (
          <div className="bi-stack">
            {!connectedPeer && (
              <div className="panel-card bi-row-between">
                <span className="bi-muted-copy">Connect to a PC to sync clipboard &amp; open links there.</span>
                <button type="button" className="btn sm primary" onClick={() => setTab('home')}>Connect</button>
              </div>
            )}

            <div className="panel-card bi-stack-sm">
              <div className="bi-section-label">
                {connectedPeer ? `Send to ${connectedPeer.name} Clipboard` : 'Clipboard & Secret'}
              </div>
              <textarea
                className="text-input"
                rows={4}
                value={clipText}
                onChange={(e) => setClipText(e.target.value)}
                placeholder="Paste text, notes, or a one-time secret…"
              />
              <div className="bi-row-between" style={{ flexWrap: 'wrap', gap: 8 }}>
                <label className="bi-burn-toggle" style={{ color: clipBurn ? 'var(--warn-text)' : 'var(--text-secondary)' }}>
                  <input type="checkbox" checked={clipBurn} onChange={(e) => setClipBurn(e.target.checked)} />
                  <Flame size={14} /> Burn After Read (5m)
                </label>
                <div className="bi-inline-actions">
                  <button type="button" className="btn sm" onClick={() => { safeCopyText(clipText); onToast('Copied', 'success'); }}>
                    <Copy size={13} /> Copy
                  </button>
                  <button type="button" className="btn sm primary bi-touch-sm" onClick={() => void handleSendClipboardToPc()}>
                    <Send size={13} /> Send
                  </button>
                </div>
              </div>
            </div>

            {lastBurnId && (
              <div className="panel-card bi-row-between" style={{ borderColor: 'var(--warn)' }}>
                <span style={{ fontSize: '0.84rem', fontWeight: 650 }}>One-time secret waiting</span>
                <button type="button" className="btn sm primary" onClick={() => void handleRevealBurnSecret()}>
                  <Flame size={13} /> Reveal &amp; Burn
                </button>
              </div>
            )}

            {revealedBurn && (
              <div className="panel-card bi-stack-sm" style={{ borderColor: 'var(--ok)' }}>
                <div className="bi-row-between">
                  <span className="bi-section-label">One-Time Secret (Burned)</span>
                  <button type="button" className="btn sm" onClick={() => setRevealedBurn('')}>Hide</button>
                </div>
                <pre className="mono bi-secret-box">{revealedBurn}</pre>
                <button type="button" className="btn sm" onClick={() => { safeCopyText(revealedBurn); onToast('Copied', 'success'); }}>
                  <Copy size={13} /> Copy
                </button>
              </div>
            )}

            {pcRemoteClip && (
              <div className="panel-card bi-stack-sm">
                <div className="bi-row-between">
                  <span className="bi-section-label">From {connectedPeer?.name || 'PC'}</span>
                  <button type="button" className="btn sm" onClick={() => { safeCopyText(pcRemoteClip); onToast('Copied', 'success'); }}>
                    <Copy size={13} /> Copy
                  </button>
                </div>
                <div className="bi-remote-clip">{pcRemoteClip}</div>
              </div>
            )}

            <div className="panel-card bi-stack-sm">
              <div className="bi-section-label">Open Link on {connectedPeer?.name || 'PC'}</div>
              <div className="bi-inline-form">
                <input
                  className="text-input"
                  type="url"
                  placeholder="https://…"
                  value={handoffUrl}
                  onChange={(e) => setHandoffUrl(e.target.value)}
                  style={{ flex: 1 }}
                />
                <button type="button" className="btn primary bi-touch-sm" onClick={() => void handleSendHandoffToPc()} aria-label="Open link on PC">
                  <ExternalLink size={16} />
                </button>
              </div>
            </div>
          </div>
        )}

        {/* TAB 4: ACTIVITY (Waiting & Links + Transfer history + Paired / Nearby devices) */}
        {tab === 'activity' && (
          <div className="bi-stack">
            <OutboxView
              compact
              packages={outboxPackages}
              onOpenSendLater={() => setSendLaterOpen(true)}
              onOpenApproval={(pkg) => setApprovalPkg(pkg)}
              onDelete={async (id) => {
                await api.deleteOutbox(id);
                seenReadyRef.current.delete(id);
                await refreshOutbox();
                await onRefreshStatus();
                onToast('Removed', 'info');
              }}
              onToast={onToast}
            />
            <div className="panel-card bi-stack-sm">
              <div className="bi-section-label">Transfer History</div>
              {receivedItems.length === 0 && status.transfers.length === 0 ? (
                <div className="bi-muted-copy">
                  No transfers yet. Files you receive save automatically to <strong>Downloads/BlueInk</strong>.
                </div>
              ) : (
                <>
                  {receivedItems.map((it) => (
                    <div key={it.id} className="folder-row">
                      <div className="bi-row-main">
                        <ArrowDownLeft size={16} color="var(--ok-text)" />
                        <div style={{ minWidth: 0 }}>
                          <div className="bi-row-title bi-truncate">{it.fileName}</div>
                          <div className="bi-row-sub">From {it.fromName} · {formatBytes(it.sizeBytes)} · Saved</div>
                        </div>
                      </div>
                      {it.savedUri && window.BlueInkAndroid?.openSavedFile && (
                        <button
                          type="button"
                          className="btn sm"
                          onClick={() => window.BlueInkAndroid?.openSavedFile?.(it.savedUri, it.mime)}
                        >
                          Open
                        </button>
                      )}
                    </div>
                  ))}
                  {status.transfers.slice(0, 20).map((tr) => (
                    <div key={tr.id} className="folder-row">
                      <div className="bi-row-main">
                        {tr.direction === 'received' ? (
                          <ArrowDownLeft size={16} color="var(--ok-text)" />
                        ) : (
                          <ArrowUpRight size={16} color="var(--accent-text)" />
                        )}
                        <div style={{ minWidth: 0 }}>
                          <div className="bi-row-title bi-truncate">{tr.file_name}</div>
                          <div className="bi-row-sub">
                            {tr.direction === 'received' ? 'From' : 'To'} {tr.device_name} · {formatBytes(tr.size_bytes)}
                          </div>
                        </div>
                      </div>
                      {tr.direction === 'received' && window.BlueInkAndroid?.openSavedFile && (
                        <button
                          type="button"
                          className="btn sm"
                          onClick={() => {
                            const saved = window.BlueInkAndroid?.saveToPublicDownloads?.(tr.saved_path, tr.file_name, '*/*');
                            window.BlueInkAndroid?.openSavedFile?.(saved || tr.saved_path, '*/*');
                          }}
                        >
                          Open
                        </button>
                      )}
                    </div>
                  ))}
                </>
              )}
            </div>

            {connectedPeer && (
              <div className="panel-card bi-row-between" style={{ borderColor: 'var(--ok)' }}>
                <div className="bi-row-main">
                  <div className="device-avatar online" style={{ width: 38, height: 38 }}><Laptop size={18} /></div>
                  <div style={{ minWidth: 0 }}>
                    <div className="bi-row-title bi-truncate">{connectedPeer.name}</div>
                    <div className="bi-row-sub" style={{ color: 'var(--ok-text)' }}>{connectedPeer.transportLabel}</div>
                  </div>
                </div>
                <button type="button" className="btn sm" onClick={disconnectPeer}>Disconnect</button>
              </div>
            )}

            <div className="panel-card bi-stack-sm">
              <div className="bi-row-between">
                <span className="bi-section-label">Paired &amp; Nearby Devices</span>
                <button type="button" className="icon-btn" onClick={() => onRefreshStatus()} aria-label="Refresh devices">
                  <RefreshCw size={14} />
                </button>
              </div>
              {status.devices.length === 0 && peers.length === 0 ? (
                <div className="bi-muted-copy">
                  No paired or nearby devices found. Open BlueInk on your computer or tap <strong>More ways to connect</strong> on Home.
                </div>
              ) : (
                <>
                  {status.devices.map((dev) => (
                    <div key={dev.id} className="folder-row">
                      <div className="bi-row-main">
                        <div className={`device-avatar ${dev.online ? 'online' : ''}`} style={{ width: 36, height: 36 }}>
                          {/mobile|ios|android/i.test(dev.osLabel) ? <Smartphone size={16} /> : <Laptop size={16} />}
                        </div>
                        <div style={{ minWidth: 0 }}>
                          <div className="bi-row-title bi-truncate">{dev.name}</div>
                          <div className="bi-row-sub">{dev.online ? 'Online' : 'Paired'} · {dev.transport === 'lan' ? 'Direct Wi-Fi' : 'Encrypted Relay'}</div>
                        </div>
                      </div>
                      <button
                        type="button"
                        className="btn sm"
                        onClick={async () => {
                          await api.removeDevice(dev.id);
                          await onRefreshStatus();
                          onToast(`Removed ${dev.name}`, 'info');
                        }}
                      >
                        Remove
                      </button>
                    </div>
                  ))}
                  {peers.map((p) => (
                    <div key={p.fingerprint} className="nearby-peer-card">
                      <div className="device-avatar online" style={{ width: 36, height: 36 }}>
                        {/android|ios/i.test(p.os_label) ? <Smartphone size={16} /> : <Laptop size={16} />}
                      </div>
                      <div style={{ minWidth: 0, flex: 1 }}>
                        <div className="bi-row-title bi-truncate">{p.device_name}</div>
                        <div className="bi-row-sub">{p.os_label} · Nearby Wi-Fi</div>
                      </div>
                      <button
                        type="button"
                        className="btn sm primary"
                        disabled={connectingLanFp === p.fingerprint}
                        onClick={() => void handleConnectNearbyPeer(p)}
                      >
                        {connectingLanFp === p.fingerprint ? 'Waiting…' : 'Connect'}
                      </button>
                    </div>
                  ))}
                </>
              )}
            </div>
          </div>
        )}
      </main>

      {/* Clean Unified Bottom Nav: Home / Folders / Clipboard / Activity */}
      <nav className="mobile-bottom-tabs" aria-label="Primary">
        <button type="button" className={tab === 'home' ? 'active' : ''} onClick={() => setTab('home')}>
          <span className="mobile-tab-pill"><Home size={19} /></span>
          <span>Home</span>
          {!connectedPeer && peers.length > 0 && <span className="mobile-tab-badge" aria-hidden="true" />}
        </button>
        <button type="button" className={tab === 'folders' ? 'active' : ''} onClick={() => setTab('folders')}>
          <span className="mobile-tab-pill"><FolderOpen size={19} /></span>
          <span>Folders</span>
        </button>
        <button type="button" className={tab === 'clipboard' ? 'active' : ''} onClick={() => setTab('clipboard')}>
          <span className="mobile-tab-pill"><Clipboard size={19} /></span>
          <span>Clipboard</span>
        </button>
        <button type="button" className={tab === 'activity' ? 'active' : ''} onClick={() => setTab('activity')}>
          <span className="mobile-tab-pill"><Activity size={19} /></span>
          <span>Activity</span>
          {(allLiveTxs.length > 0 || outboxPackages.some((p) => p.status === 'ready_for_approval')) && (
            <span className="mobile-tab-badge" aria-hidden="true" />
          )}
        </button>
      </nav>

      {/* Full-bleed Camera QR Scanner Sheet */}
      <QrScannerSheet open={scannerOpen} onClose={() => setScannerOpen(false)} onDetected={handleQrDetected} />

      {/* Incoming Connection Request Bottom Sheet (PC -> Phone) */}
      {activeConsent && (
        <div className="mobile-sheet-backdrop" role="dialog" aria-modal="true" aria-label="Connection Request">
          <div className="mobile-sheet" onClick={(e) => e.stopPropagation()}>
            <div className="sheet-handle" aria-hidden="true" />
            <div className="mobile-consent-card">
              <div className="device-avatar online" style={{ width: 54, height: 54 }}>
                {/mobile|ios|android/i.test(activeConsent.osLabel) ? <Smartphone size={26} /> : <Laptop size={26} />}
              </div>
              <span className="mobile-consent-badge">
                <Wifi size={12} />
                {activeConsent.source === 'relay' || activeConsent.source === 'relay_tap' ? 'Encrypted Relay' : 'Same Wi-Fi'}
              </span>
              <div>
                <div className="bi-card-title">{activeConsent.deviceName}</div>
                <div className="bi-muted-copy" style={{ marginTop: 4 }}>
                  wants to connect to this phone. No files are shared automatically.
                </div>
              </div>
              {activeConsent.verificationCode && (
                <div className="bi-sas-card" style={{ width: '100%' }}>
                  <span className="bi-section-label">Verification Code</span>
                  <span className="mono bi-sas-digits">{activeConsent.verificationCode}</span>
                </div>
              )}
              <div className="bi-btn-grid-2" style={{ width: '100%', marginTop: 4 }}>
                <button
                  type="button"
                  className="btn bi-touch"
                  disabled={respondingConsent}
                  onClick={() => void handleRespondConsent(activeConsent, false)}
                >
                  Decline
                </button>
                <button
                  type="button"
                  className="btn primary bi-touch"
                  disabled={respondingConsent}
                  onClick={() => void handleRespondConsent(activeConsent, true)}
                >
                  {respondingConsent ? 'Connecting…' : 'Accept'}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* More Ways to Connect Sheet */}
      {moreSheetOpen && (
        <div className="mobile-sheet-backdrop" onClick={() => setMoreSheetOpen(false)}>
          <div className="mobile-sheet" onClick={(e) => e.stopPropagation()}>
            <div className="sheet-handle" aria-hidden="true" />
            <div className="bi-row-between">
              <strong>More Ways to Connect</strong>
              <button type="button" className="icon-btn" onClick={() => setMoreSheetOpen(false)} aria-label="Close"><X size={17} /></button>
            </div>
            <div className="mobile-more-grid">
              <button type="button" className={`btn bi-touch ${listening ? 'primary' : ''}`} onClick={() => void handleToggleSoundListen()}>
                {listening ? <MicOff size={15} /> : <Mic size={15} />}
                {listening ? 'Stop Sound' : 'Nearby Sound'}
              </button>
              <button type="button" className="btn bi-touch" onClick={() => void openHostMode()}>
                <Smartphone size={15} /> Show My Code
              </button>
            </div>
            <button
              type="button"
              className={`btn bi-touch ${bleEnabled ? 'primary' : ''}`}
              style={{ width: '100%' }}
              onClick={() => {
                const next = !bleEnabled;
                if (next) {
                  const code = status.pairPin || hostCode || '000000';
                  const ok = window.BlueInkAndroid?.startBleProximity?.(code, status.fingerprint || '');
                  if (!ok && window.BlueInkAndroid?.isBleSupported && !window.BlueInkAndroid.isBleSupported()) {
                    onToast('Turn on Bluetooth to use close-range discovery', 'error');
                    return;
                  }
                  setBleEnabled(true);
                  api.toggleBle(true).catch(() => {});
                } else {
                  window.BlueInkAndroid?.stopBleProximity?.();
                  setBleEnabled(false);
                  setBleNearby(null);
                  api.toggleBle(false).catch(() => {});
                }
              }}
            >
              <Wifi size={15} />
              {bleEnabled ? 'Close-Range BLE Active' : 'Enable Close-Range BLE'}
            </button>
            <div className="bi-divider" />
            <div className="bi-stack-xs">
              <label className="bi-field-label"><Wifi size={13} /> Offline Wi-Fi / Hotspot IP</label>
              <input
                className="text-input mono"
                placeholder="http://192.168.1.25:4310"
                value={manualIp}
                onChange={(e) => setManualIp(e.target.value)}
              />
              <div className="bi-inline-form">
                <input
                  className="text-input mono"
                  inputMode="numeric"
                  maxLength={6}
                  placeholder="PIN (optional)"
                  value={manualPin}
                  onChange={(e) => setManualPin(e.target.value.replace(/\D/g, ''))}
                  style={{ flex: 1 }}
                />
                <button
                  type="button"
                  className="btn primary bi-touch-sm"
                  onClick={() => {
                    const raw = manualIp.trim();
                    if (!raw) {
                      onToast('Enter the IP address shown on your computer', 'error');
                      return;
                    }
                    const url = raw.startsWith('http') ? raw : `http://${raw}`;
                    void connectOverLan(url, raw, manualPin.trim() || undefined);
                  }}
                >
                  Connect
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* Encryption Verification Popover */}
      {encPopoverOpen && connectedPeer && (
        <div className="mobile-sheet-backdrop" onClick={() => setEncPopoverOpen(false)}>
          <div className="mobile-sheet" onClick={(e) => e.stopPropagation()}>
            <div className="sheet-handle" aria-hidden="true" />
            <div className="bi-row-between">
              <strong style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                <Lock size={15} color="var(--ok-text)" /> End-to-End Encrypted
              </strong>
              <button type="button" className="icon-btn" onClick={() => setEncPopoverOpen(false)} aria-label="Close"><X size={17} /></button>
            </div>
            <div className="bi-muted-copy">
              Connected to <strong>{connectedPeer.name}</strong> via <strong>{connectedPeer.transportLabel}</strong>.
            </div>
            {connectedPeer.verificationCode ? (
              <div className="bi-sas-card">
                <span className="bi-section-label">Verification Code</span>
                <span className="mono bi-sas-digits">{connectedPeer.verificationCode}</span>
                <span className="bi-row-sub">Matches the code shown on your computer.</span>
              </div>
            ) : (
              <div className="bi-muted-copy">Direct local Wi-Fi link with zero cloud servers.</div>
            )}
          </div>
        </div>
      )}

      {/* Host / Receive Code Sheet */}
      {hostSheetOpen && (
        <div className="mobile-sheet-backdrop" onClick={() => setHostSheetOpen(false)}>
          <div className="mobile-sheet" onClick={(e) => e.stopPropagation()}>
            <div className="sheet-handle" aria-hidden="true" />
            <div className="bi-row-between">
              <strong>Receive on This Phone</strong>
              <button type="button" className="icon-btn" onClick={() => setHostSheetOpen(false)} aria-label="Close"><X size={17} /></button>
            </div>
            <div className="bi-muted-copy">
              Enter this 6-digit code on another device to send files straight to this phone:
            </div>
            <div className="pair-code-digits" style={{ textAlign: 'center', margin: '8px 0' }}>
              {hostCode ? `${hostCode.slice(0, 3)} ${hostCode.slice(3)}` : '…'}
            </div>
            <button type="button" className="btn bi-touch" style={{ width: '100%' }} onClick={() => { if (hostCode) { safeCopyText(hostCode); onToast('Code copied', 'success'); } }}>
              <Check size={14} /> Copy Code
            </button>
          </div>
        </div>
      )}

      {/* Settings, Theme Toggle & In-App Updater Sheet */}
      {settingsOpen && (
        <div className="mobile-sheet-backdrop" onClick={() => setSettingsOpen(false)}>
          <div className="mobile-sheet" onClick={(e) => e.stopPropagation()}>
            <div className="sheet-handle" aria-hidden="true" />
            <div className="bi-row-between">
              <strong>Settings</strong>
              <button type="button" className="icon-btn" onClick={() => setSettingsOpen(false)} aria-label="Close"><X size={17} /></button>
            </div>
            <div className="perm-row">
              <div>
                <div className="bi-row-title">Appearance</div>
                <div className="bi-row-sub">{theme === 'dark' ? 'Dark theme' : 'Light theme'}</div>
              </div>
              <button type="button" className="btn sm" onClick={toggleTheme}>
                {theme === 'dark' ? <Sun size={14} /> : <Moon size={14} />}
                {theme === 'dark' ? 'Light' : 'Dark'}
              </button>
            </div>
            <div className="perm-row">
              <div>
                <div className="bi-row-title">{myDeviceName}</div>
                <div className="bi-row-sub">BlueInk Android v{myVersion}</div>
              </div>
              <button type="button" className="btn sm" disabled={checkingUpdate} onClick={() => void checkForAndroidUpdate(false)}>
                {checkingUpdate ? 'Checking…' : 'Check Updates'}
              </button>
            </div>
            <div className="bi-muted-copy">
              Received files save to <strong>Downloads/BlueInk</strong>. App updates verify SHA-256 and install cleanly in place.
            </div>
          </div>
        </div>
      )}
      <SendLaterModal
        open={sendLaterOpen}
        onClose={() => setSendLaterOpen(false)}
        pairedDevices={status.devices}
        defaultRelayUrl={status.anywhere?.relayUrl}
        senderName={myDeviceName}
        onCreated={(pkg) => {
          setOutboxPackages((prev) => [pkg, ...prev]);
          if (pkg.pickupUrl) {
            safeCopyText(pkg.pickupUrl);
            onToast('Share link created & copied', 'success');
          } else {
            onToast('Saved to Waiting', 'success');
          }
          void onRefreshStatus();
        }}
        onToast={onToast}
      />

      <ApprovalSheet
        pkg={approvalPkg}
        onClose={() => setApprovalPkg(null)}
        onApprove={async (pkgId, selectedItemIds, rememberDevice) => {
          const { data: r } = await api.approveOutbox(pkgId, selectedItemIds, rememberDevice);
          if (r?.ok) {
            onToast(`Sending ${r.deliveredCount || selectedItemIds.length} approved item(s)`, 'success');
            await refreshOutbox();
            await onRefreshStatus();
          } else {
            onToast(r?.error || 'Could not release items', 'error');
          }
        }}
        onDecline={async (pkgId) => {
          await api.declineOutbox(pkgId);
          seenReadyRef.current.delete(pkgId);
          await refreshOutbox();
          onToast('Pickup request declined');
        }}
      />
    </div>
  );
}
