import { useCallback, useEffect, useRef, useState } from 'react';
import {
  ArrowDownLeft,
  ArrowUpRight,
  Camera,
  Check,
  Clipboard,
  Copy,
  Download,
  ExternalLink,
  Flame,
  FolderOpen,
  FolderUp,
  Laptop,
  Lock,
  Mic,
  MicOff,
  QrCode,
  RefreshCw,
  Send,
  Settings,
  Smartphone,
  Upload,
  Wifi,
  X,
} from 'lucide-react';
import { api, apiUrl, openExternalSafeUrl } from '../api';
import type { ActiveTransfer, DaemonStatus, DiscoveredPeer } from '../types';
import { BlueInkLogo } from './BlueInkLogo';
import { QrScannerSheet } from './QrScannerSheet';
import { formatBytes } from '../utils/format';
import { safeCopyText } from '../utils/safeBrowser';
import { startAcousticListener, type AcousticListener } from '../utils/acousticPair';

type MobileTab = 'connect' | 'send' | 'folders' | 'clipboard';

interface MobileAppProps {
  status: DaemonStatus;
  onRefreshStatus: () => Promise<void>;
  onToast: (msg: string) => void;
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

export function MobileApp({ status, onRefreshStatus, onToast }: MobileAppProps) {
  const [tab, setTab] = useState<MobileTab>('connect');
  const [scannerOpen, setScannerOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [hostSheetOpen, setHostSheetOpen] = useState(false);
  const [codeInput, setCodeInput] = useState('');
  const [connectingLanFp, setConnectingLanFp] = useState<string | null>(null);
  const [connectedLanPeer, setConnectedLanPeer] = useState<{ name: string; lanUrl: string } | null>(null);
  const [clipText, setClipText] = useState(status.clipboard || '');
  const [clipBurn, setClipBurn] = useState(false);
  const [handoffUrl, setHandoffUrl] = useState('');
  const [listening, setListening] = useState(false);
  const [bleEnabled, setBleEnabled] = useState(false);
  const [bleNearby, setBleNearby] = useState<{ fingerprintHex: string; pairCode: string; rssiDbm: number; closeRange: boolean } | null>(null);
  const [updateState, setUpdateState] = useState<AndroidUpdateState | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [pendingSharePaths, setPendingSharePaths] = useState<{ path: string; name: string }[]>([]);
  const [hostCode, setHostCode] = useState('');
  const listenerRef = useRef<AcousticListener | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const cameraInputRef = useRef<HTMLInputElement | null>(null);

  const myVersion = window.BlueInkAndroid?.getAppVersion?.() || status.version || '2.0.1';
  const myDeviceName = window.BlueInkAndroid?.getDeviceName?.() || status.deviceName || 'Android Phone';

  // Sync real prettified Android model name into local daemon once on mount
  useEffect(() => {
    const realName = window.BlueInkAndroid?.getDeviceName?.();
    if (realName && realName.trim() && status.deviceName === 'Android Phone') {
      api.mobileRenameSelf(realName.trim()).then(() => onRefreshStatus()).catch(() => {});
    }
  }, [status.deviceName, onRefreshStatus]);

  // Listen for native Android BLE proximity handoff events (~30-50 cm)
  useEffect(() => {
    const onNearby = (ev: Event) => {
      const detail = (ev as CustomEvent<{ fingerprintHex: string; pairCode: string; rssiDbm: number; closeRange: boolean }>).detail;
      if (detail?.pairCode) {
        setBleNearby(detail);
      }
    };
    const onBleStatus = (ev: Event) => {
      const detail = (ev as CustomEvent<{ enabled?: boolean; error?: string }>).detail;
      if (typeof detail?.enabled === 'boolean') setBleEnabled(detail.enabled);
      if (detail?.error) onToast(detail.error);
    };
    window.addEventListener('blueink-ble-nearby', onNearby);
    window.addEventListener('blueink-ble-status', onBleStatus);
    return () => {
      window.removeEventListener('blueink-ble-nearby', onNearby);
      window.removeEventListener('blueink-ble-status', onBleStatus);
    };
  }, [onToast]);

  // Guardrail 3: Handle Android system Back gesture gracefully
  useEffect(() => {
    window.__blueinkHandleBack = () => {
      if (scannerOpen) { setScannerOpen(false); return true; }
      if (settingsOpen) { setSettingsOpen(false); return true; }
      if (hostSheetOpen) { setHostSheetOpen(false); return true; }
      if (tab !== 'connect') { setTab('connect'); return true; }
      return false;
    };
    return () => {
      delete window.__blueinkHandleBack;
    };
  }, [scannerOpen, settingsOpen, hostSheetOpen, tab]);

  // Guardrail 1: Check GitHub Releases latest APK + SHA256SUMS.txt
  const checkForAndroidUpdate = useCallback(async (silent = true) => {
    setCheckingUpdate(true);
    try {
      const r = await fetch('https://api.github.com/repos/productiveanas/blueink/releases/latest', {
        headers: { Accept: 'application/vnd.github+json' },
      });
      if (!r.ok) {
        if (!silent) onToast('Could not check for updates');
        return;
      }
      const rel = await r.json() as {
        tag_name?: string;
        assets?: { name: string; browser_download_url: string }[];
      };
      const remoteVer = String(rel.tag_name || '').replace(/^v/i, '');
      const apkAsset = (rel.assets || []).find((a) => a.name.toLowerCase().endsWith('_android-arm64.apk'));
      const sumAsset = (rel.assets || []).find((a) => a.name === 'SHA256SUMS.txt');
      if (!remoteVer || !apkAsset) {
        if (!silent) onToast('You are on the latest version');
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
        if (!silent) onToast(`BlueInk v${remoteVer} is ready`);
      } else {
        setUpdateState(null);
        if (!silent) onToast(`You are on the latest version (v${myVersion})`);
      }
    } catch {
      if (!silent) onToast('Check your internet connection');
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
      if (d.status === 'error' && d.error) onToast(d.error);
      if (d.status === 'needs_permission') onToast('Allow "Install unknown apps" to complete update');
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
          setTab('send');
          onToast(`${files.length} shared item(s) ready to send`);
        }
        if (urlItem?.url) {
          setHandoffUrl(urlItem.url);
          setTab('clipboard');
          onToast('Shared link ready to open on PC');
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
        onToast(`Sent ${d.count} file(s) from ${d.folder || 'folder'}`);
      } else if (d?.error) {
        onToast(d.error);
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
  }, []);

  const handleConnectNearbyPeer = async (peer: DiscoveredPeer) => {
    setConnectingLanFp(peer.fingerprint);
    try {
      const r = await api.mobileConnectLan({ lanUrl: peer.lan_url, deviceName: myDeviceName });
      if (r.data.ok) {
        setConnectedLanPeer({ name: peer.device_name, lanUrl: peer.lan_url });
        onToast(`Connected request sent to ${peer.device_name}`);
        setTab('send');
      } else {
        onToast(r.data.error || `Could not reach ${peer.device_name}`);
      }
    } finally {
      setConnectingLanFp(null);
    }
  };

  const handleConnectCode = async (rawCode: string, lanUrl?: string, pin?: string) => {
    const clean = rawCode.replace(/\D/g, '').trim();
    if (lanUrl) {
      const r = await api.mobileConnectLan({ lanUrl, pin: pin || clean, deviceName: myDeviceName });
      if (r.data.ok) {
        setConnectedLanPeer({ name: 'Paired PC', lanUrl });
        setTab('send');
        onToast('Connected over Wi-Fi (LAN Turbo)');
      } else {
        onToast(r.data.error || 'Could not pair with PC');
      }
      return;
    }
    if (!clean) {
      onToast('Enter a 6-digit pairing code');
      return;
    }
    // Check if any discovered LAN peer exists; otherwise open paired relay companion flow directly
    const r = await api.pairWithPin(clean);
    if (r.data.ok) {
      onRefreshStatus();
      setTab('send');
      onToast('Connected!');
      return;
    }
    // Open direct encrypted relay handoff for off-LAN 6-digit codes
    openExternalSafeUrl(`https://blueink.redlineseal.com?code=${encodeURIComponent(clean)}`);
    onToast(`Opening encrypted session ${clean}…`);
  };

  const handleQrDetected = (raw: string) => {
    setScannerOpen(false);
    const parsed = parseScannedQr(raw);
    if (parsed.lanUrl) {
      handleConnectCode(parsed.pin || '', parsed.lanUrl, parsed.pin);
    } else if (parsed.code) {
      setCodeInput(parsed.code);
      handleConnectCode(parsed.code);
    } else {
      onToast('Not a BlueInk QR code');
    }
  };

  const handlePickAndSendFolder = () => {
    if (connectedLanPeer && window.BlueInkAndroid?.pickFolderAndPush) {
      window.BlueInkAndroid.pickFolderAndPush(
        JSON.stringify({ mode: 'lan_push', lanUrl: connectedLanPeer.lanUrl, sender: myDeviceName })
      );
      return;
    }
    const targetDev = status.devices.find((d) => d.online) || status.devices[0];
    if (targetDev && window.BlueInkAndroid?.pickFolderAndSend) {
      window.BlueInkAndroid.pickFolderAndSend(targetDev.id);
      return;
    }
    onToast('Connect to a computer first to send a folder');
    setTab('connect');
  };

  const handleUploadPickedFiles = async (files: FileList | null) => {
    if (!files || !files.length) return;
    const arr = Array.from(files);
    if (connectedLanPeer) {
      let okCount = 0;
      for (const f of arr) {
        const rel = (f as File & { webkitRelativePath?: string }).webkitRelativePath || f.name;
        const url = apiUrl(`/api/mobile/push-lan?lanUrl=${encodeURIComponent(connectedLanPeer.lanUrl)}&relPath=${encodeURIComponent(rel)}&sender=${encodeURIComponent(myDeviceName)}`);
        const res = await fetch(url, { method: 'POST', body: f }).catch(() => null);
        if (res?.ok) okCount += 1;
      }
      onRefreshStatus();
      onToast(`Sent ${okCount}/${arr.length} file(s) via LAN Turbo`);
      return;
    }
    const target = status.devices.find((d) => d.online) || status.devices[0];
    if (!target) {
      onToast('Connect to a computer first');
      setTab('connect');
      return;
    }
    for (const f of arr) {
      await api.sendRawFileToDevice(target.id, f);
    }
    onRefreshStatus();
    onToast(`Queued ${arr.length} file(s) for ${target.name}`);
  };

  const handleToggleSoundListen = async () => {
    if (listening) {
      listenerRef.current?.stop();
      listenerRef.current = null;
      setListening(false);
      return;
    }
    setListening(true);
    onToast('Listening for nearby pairing tone…');
    listenerRef.current = await startAcousticListener({
      timeoutMs: 20000,
      onDetected: (det) => {
        listenerRef.current?.stop();
        listenerRef.current = null;
        setListening(false);
        setCodeInput(det.code);
        handleConnectCode(det.code);
      },
      onError: (msg) => {
        listenerRef.current?.stop();
        listenerRef.current = null;
        setListening(false);
        onToast(msg);
      },
    });
  };

  const openHostMode = async () => {
    setHostSheetOpen(true);
    const r = await api.startPairingSession();
    if (r.data.ok) setHostCode(r.data.code);
  };

  const activeTransfers: ActiveTransfer[] = status.activeTransfers || [];
  const peers = status.peers || [];
  const primaryActive = activeTransfers[0] || null;
  const activePct = primaryActive && primaryActive.totalBytes > 0
    ? Math.min(100, Math.round((primaryActive.bytesDone / primaryActive.totalBytes) * 100))
    : 0;

  return (
    <div
      className="mobile-app-shell"
      style={{
        overscrollBehaviorY: 'contain',
        paddingTop: 'env(safe-area-inset-top)',
        paddingBottom: 'calc(68px + env(safe-area-inset-bottom))',
      }}
    >
      {/* Compact native-feeling mobile header */}
      <header className="mobile-header">
        <div style={{ display: 'flex', alignItems: 'center', gap: 10, minWidth: 0 }}>
          <BlueInkLogo size={28} />
          <div style={{ minWidth: 0 }}>
            <div style={{ fontWeight: 800, fontSize: '0.96rem', letterSpacing: '-0.02em', lineHeight: 1.1 }}>
              Blue<span style={{ color: 'var(--accent-text)' }}>Ink</span>
            </div>
            <div style={{ fontSize: '0.68rem', color: 'var(--text-muted)', whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis' }}>
              {myDeviceName} · v{myVersion}
            </div>
          </div>
        </div>
        <button
          type="button"
          className="icon-btn bordered"
          aria-label="Settings"
          onClick={() => setSettingsOpen(true)}
        >
          <Settings size={17} />
        </button>
      </header>

      {/* Guardrail 1: In-app verified Android Update Banner */}
      {updateState?.available && (
        <div className="mobile-update-banner">
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 10 }}>
            <div style={{ minWidth: 0 }}>
              <div style={{ fontWeight: 750, fontSize: '0.84rem' }}>Update ready · v{updateState.version}</div>
              <div style={{ fontSize: '0.72rem', opacity: 0.85 }}>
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
            <div className="progress-track" style={{ marginTop: 6 }}>
              <div className="progress-fill" style={{ width: `${updateState.progress}%` }} />
            </div>
          )}
        </div>
      )}

      {/* Compact live transfer bar visible from ANY tab */}
      {primaryActive && (
        <button
          type="button"
          className="mobile-live-strip"
          onClick={() => setTab('send')}
        >
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, width: '100%' }}>
            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6, minWidth: 0, fontSize: '0.78rem', fontWeight: 700 }}>
              {primaryActive.direction === 'incoming' ? <ArrowDownLeft size={14} color="#34d399" /> : <ArrowUpRight size={14} color="#60a5fa" />}
              <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{primaryActive.fileName}</span>
            </span>
            <span className="tabular" style={{ fontSize: '0.72rem', fontWeight: 700, flexShrink: 0 }}>
              {activePct}% · {formatBytes(primaryActive.speedBps)}/s
            </span>
          </div>
          <div className="progress-track" style={{ width: '100%' }}>
            <div className="progress-fill" style={{ width: `${activePct}%` }} />
          </div>
        </button>
      )}

      <main className="mobile-scroll">
        {/* TAB 1: CONNECT (Mobile-first client experience!) */}
        {tab === 'connect' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
            {connectedLanPeer && (
              <div className="panel-card" style={{ borderColor: 'var(--ok)', display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 10 }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: 10, minWidth: 0 }}>
                  <div className="device-avatar online"><Laptop size={20} /></div>
                  <div style={{ minWidth: 0 }}>
                    <div style={{ fontWeight: 750, fontSize: '0.92rem' }}>{connectedLanPeer.name}</div>
                    <div style={{ fontSize: '0.74rem', color: 'var(--ok-text)', fontWeight: 650 }}>Connected · LAN Turbo</div>
                  </div>
                </div>
                <button type="button" className="btn sm" onClick={() => setConnectedLanPeer(null)}>Disconnect</button>
              </div>
            )}

            <div className="panel-card" style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
              <div style={{ fontWeight: 800, fontSize: '1.05rem' }}>Connect to a Computer</div>
              <button
                type="button"
                className="btn primary"
                style={{ height: 50, fontSize: '0.95rem', width: '100%' }}
                onClick={() => setScannerOpen(true)}
              >
                <QrCode size={19} /> Scan QR Code
              </button>

              <form
                onSubmit={(e) => { e.preventDefault(); handleConnectCode(codeInput); }}
                style={{ display: 'flex', gap: 8 }}
              >
                <input
                  className="text-input mono"
                  inputMode="numeric"
                  maxLength={6}
                  placeholder="6-digit code"
                  value={codeInput}
                  onChange={(e) => setCodeInput(e.target.value.replace(/\D/g, ''))}
                  style={{ flex: 1, height: 46, textAlign: 'center', fontSize: '1.1rem', letterSpacing: '0.18em' }}
                />
                <button type="submit" className="btn" style={{ height: 46, padding: '0 18px', fontWeight: 700 }}>
                  Join
                </button>
              </form>

              <button
                type="button"
                className={`btn ${listening ? 'primary' : ''}`}
                style={{ height: 44, width: '100%' }}
                onClick={handleToggleSoundListen}
              >
                {listening ? <MicOff size={16} /> : <Mic size={16} />}
                {listening ? 'Listening… Tap to stop' : 'Listen for Nearby Sound'}
              </button>

              <button
                type="button"
                className={`btn ${bleEnabled ? 'primary' : ''}`}
                style={{ height: 42, width: '100%' }}
                onClick={() => {
                  const next = !bleEnabled;
                  if (next) {
                    const code = status.pairPin || hostCode || '000000';
                    const ok = window.BlueInkAndroid?.startBleProximity?.(code, status.fingerprint || '');
                    if (!ok && window.BlueInkAndroid?.isBleSupported && !window.BlueInkAndroid.isBleSupported()) {
                      onToast('Turn on Bluetooth to use close-range discovery');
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
                {bleEnabled ? 'Close-Range BLE Active (~40 cm)' : 'Enable Close-Range BLE (~40 cm)'}
              </button>
              {bleNearby && (
                <div className="nearby-peer-card" style={{ borderColor: 'var(--ok)' }}>
                  <div className="device-avatar online" style={{ width: 36, height: 36 }}>
                    <Smartphone size={16} />
                  </div>
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div style={{ fontWeight: 700, fontSize: '0.84rem' }}>
                      {bleNearby.closeRange ? 'Device right next to you' : 'Nearby BlueInk device'}
                    </div>
                    <div className="mono" style={{ fontSize: '0.71rem', color: 'var(--text-muted)' }}>
                      Code {bleNearby.pairCode} · {bleNearby.rssiDbm} dBm
                    </div>
                  </div>
                  <button
                    type="button"
                    className="btn sm primary"
                    onClick={() => {
                      const code = bleNearby.pairCode;
                      setBleNearby(null);
                      handleConnectCode(code);
                    }}
                  >
                    Connect
                  </button>
                </div>
              )}
            </div>

            {/* Nearby on Wi-Fi via MulticastLock */}
            <div className="panel-card" style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
                <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontWeight: 750, fontSize: '0.86rem' }}>
                  <Wifi size={15} color="var(--accent-text)" /> Nearby on this Wi-Fi
                </span>
                <button type="button" className="icon-btn" onClick={() => onRefreshStatus()} aria-label="Refresh nearby">
                  <RefreshCw size={14} />
                </button>
              </div>
              {peers.length === 0 ? (
                <div style={{ fontSize: '0.8rem', color: 'var(--text-secondary)', lineHeight: 1.45 }}>
                  Open BlueInk on your computer (same Wi-Fi or USB tether) and it will appear here automatically.
                </div>
              ) : (
                peers.map((p) => (
                  <div key={p.fingerprint} className="nearby-peer-card">
                    <div className="device-avatar online" style={{ width: 40, height: 40 }}>
                      {/android|ios/i.test(p.os_label) ? <Smartphone size={18} /> : <Laptop size={18} />}
                    </div>
                    <div style={{ minWidth: 0, flex: 1 }}>
                      <div style={{ fontWeight: 700, fontSize: '0.88rem', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{p.device_name}</div>
                      <div style={{ fontSize: '0.73rem', color: 'var(--text-muted)' }}>{p.os_label} · Same Wi-Fi</div>
                    </div>
                    <button
                      type="button"
                      className="btn sm primary"
                      disabled={connectingLanFp === p.fingerprint}
                      onClick={() => handleConnectNearbyPeer(p)}
                    >
                      {connectingLanFp === p.fingerprint ? 'Pairing…' : 'Connect'}
                    </button>
                  </div>
                ))
              )}
            </div>

            <button type="button" className="btn" style={{ height: 44, width: '100%' }} onClick={openHostMode}>
              <Smartphone size={15} /> Receive on This Phone (Show Code)
            </button>

            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'center', gap: 6, fontSize: '0.72rem', color: 'var(--text-muted)' }}>
              <Lock size={11} color="var(--ok-text)" />
              <span>End-to-end encrypted · Saves to Downloads/BlueInk</span>
            </div>
          </div>
        )}

        {/* TAB 2: SEND & RECEIVE */}
        {tab === 'send' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
            <input ref={fileInputRef} type="file" multiple hidden onChange={(e) => { handleUploadPickedFiles(e.target.files); e.target.value = ''; }} />
            <input ref={cameraInputRef} type="file" accept="image/*" capture="environment" hidden onChange={(e) => { handleUploadPickedFiles(e.target.files); e.target.value = ''; }} />

            <div className="panel-card" style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              <div style={{ fontWeight: 800, fontSize: '1rem' }}>
                Send to {connectedLanPeer?.name || status.devices[0]?.name || 'Device'}
              </div>
              <button type="button" className="btn primary" style={{ height: 50, width: '100%' }} onClick={() => fileInputRef.current?.click()}>
                <Upload size={18} /> Choose Files or Photos
              </button>
              <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 8 }}>
                <button type="button" className="btn" style={{ height: 48 }} onClick={handlePickAndSendFolder}>
                  <FolderUp size={17} /> Send Folder
                </button>
                <button type="button" className="btn" style={{ height: 48 }} onClick={() => cameraInputRef.current?.click()}>
                  <Camera size={17} /> Take Photo
                </button>
              </div>
            </div>

            {pendingSharePaths.length > 0 && (
              <div className="panel-card" style={{ borderColor: 'var(--accent)', display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 10 }}>
                <div style={{ fontSize: '0.82rem', fontWeight: 650 }}>
                  {pendingSharePaths.length} shared file(s) ready
                </div>
                <button
                  type="button"
                  className="btn sm primary"
                  onClick={async () => {
                    const target = status.devices[0];
                    if (target) {
                      await api.sendPathsToDevice(target.id, pendingSharePaths.map((x) => x.path));
                      setPendingSharePaths([]);
                      onRefreshStatus();
                      onToast(`Queued for ${target.name}`);
                    } else {
                      onToast('Connect a device first');
                    }
                  }}
                >
                  Send Now
                </button>
              </div>
            )}

            {activeTransfers.map((tx) => {
              const pct = tx.totalBytes > 0 ? Math.min(100, Math.round((tx.bytesDone / tx.totalBytes) * 100)) : 0;
              return (
                <div key={tx.id} className="panel-card" style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                  <div style={{ display: 'flex', justifyContent: 'space-between', gap: 8, alignItems: 'center' }}>
                    <strong style={{ fontSize: '0.86rem', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{tx.fileName}</strong>
                    <span className="status-pill accent tabular">{pct}%</span>
                  </div>
                  <div style={{ fontSize: '0.73rem', color: 'var(--text-secondary)' }} className="tabular">
                    {tx.direction === 'incoming' ? 'Receiving' : 'Sending'} · {formatBytes(tx.bytesDone)} / {formatBytes(tx.totalBytes)} · {formatBytes(tx.speedBps)}/s
                  </div>
                  <div className="progress-track">
                    <div className="progress-fill" style={{ width: `${pct}%` }} />
                  </div>
                </div>
              );
            })}

            <div className="panel-card" style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
              <div style={{ fontWeight: 750, fontSize: '0.86rem' }}>Recent Transfers</div>
              {status.transfers.length === 0 ? (
                <div style={{ fontSize: '0.8rem', color: 'var(--text-secondary)' }}>
                  Received files save automatically to <strong>Downloads/BlueInk</strong>.
                </div>
              ) : (
                status.transfers.slice(0, 12).map((tr) => (
                  <div key={tr.id} style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, padding: '8px 0', borderBottom: '1px solid var(--border)' }}>
                    <div style={{ minWidth: 0 }}>
                      <div style={{ fontSize: '0.84rem', fontWeight: 650, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{tr.file_name}</div>
                      <div style={{ fontSize: '0.72rem', color: 'var(--text-muted)' }}>
                        {tr.direction === 'received' ? 'From' : 'To'} {tr.device_name} · {formatBytes(tr.size_bytes)}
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
                ))
              )}
            </div>
          </div>
        )}

        {/* TAB 3: PC FOLDERS */}
        {tab === 'folders' && (
          <div className="panel-card" style={{ textAlign: 'center', display: 'flex', flexDirection: 'column', gap: 10, alignItems: 'center', padding: '28px 18px' }}>
            <FolderOpen size={30} color="var(--accent-text)" />
            <div style={{ fontWeight: 750, fontSize: '0.96rem' }}>Browse Shared PC Folders</div>
            <div style={{ fontSize: '0.8rem', color: 'var(--text-secondary)', lineHeight: 1.5 }}>
              {connectedLanPeer
                ? `Connected to ${connectedLanPeer.name}. Files you share from this phone push straight to your PC.`
                : 'Pair with a computer on the Connect tab to browse shared folders, download ZIPs, or upload directly.'}
            </div>
            <button type="button" className="btn primary" onClick={handlePickAndSendFolder}>
              <FolderUp size={15} /> Send a Phone Folder
            </button>
          </div>
        )}

        {/* TAB 4: CLIPBOARD & HANDOFF */}
        {tab === 'clipboard' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
            <div className="panel-card" style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              <div style={{ fontWeight: 750, fontSize: '0.92rem' }}>Clipboard &amp; One-Time Secret</div>
              <textarea
                className="text-input"
                rows={4}
                value={clipText}
                onChange={(e) => setClipText(e.target.value)}
                placeholder="Paste text, notes, or a one-time secret…"
              />
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, flexWrap: 'wrap' }}>
                <label style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontSize: '0.78rem', color: clipBurn ? 'var(--warn-text)' : 'var(--text-secondary)' }}>
                  <input type="checkbox" checked={clipBurn} onChange={(e) => setClipBurn(e.target.checked)} />
                  <Flame size={13} /> Burn After Read (5m)
                </label>
                <div style={{ display: 'flex', gap: 8 }}>
                  <button type="button" className="btn sm" onClick={() => { safeCopyText(clipText); onToast('Copied'); }}>
                    <Copy size={13} /> Copy
                  </button>
                  <button
                    type="button"
                    className="btn sm primary"
                    onClick={async () => {
                      const r = await api.sendClipboard(clipText, clipBurn);
                      if (r.data.ok) {
                        if (clipBurn) { setClipText(''); setClipBurn(false); }
                        onRefreshStatus();
                        onToast(clipBurn ? 'One-time secret sent' : 'Clipboard synced');
                      }
                    }}
                  >
                    <Send size={13} /> Send
                  </button>
                </div>
              </div>
            </div>

            <div className="panel-card" style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              <div style={{ fontWeight: 750, fontSize: '0.92rem' }}>Open Link on PC</div>
              <div style={{ display: 'flex', gap: 8 }}>
                <input
                  className="text-input"
                  type="url"
                  placeholder="https://…"
                  value={handoffUrl}
                  onChange={(e) => setHandoffUrl(e.target.value)}
                  style={{ flex: 1 }}
                />
                <button
                  type="button"
                  className="btn primary"
                  onClick={async () => {
                    const target = status.devices.find((d) => d.online) || status.devices[0];
                    if (!target) { onToast('Connect a PC first'); return; }
                    const r = await api.sendHandoffUrl(target.id, handoffUrl.trim());
                    if (r.data.ok) { setHandoffUrl(''); onToast(`Sent link to ${target.name}`); }
                    else onToast(r.data.error || 'Enter a valid http(s) link');
                  }}
                >
                  <ExternalLink size={15} />
                </button>
              </div>
            </div>
          </div>
        )}
      </main>

      {/* Clean Mobile Bottom 4-Tab Bar */}
      <nav className="mobile-bottom-tabs" aria-label="Primary">
        <button type="button" className={tab === 'connect' ? 'active' : ''} onClick={() => setTab('connect')}>
          <Wifi size={19} /><span>Connect</span>
        </button>
        <button type="button" className={tab === 'send' ? 'active' : ''} onClick={() => setTab('send')}>
          <Send size={19} /><span>Send</span>
        </button>
        <button type="button" className={tab === 'folders' ? 'active' : ''} onClick={() => setTab('folders')}>
          <FolderOpen size={19} /><span>Folders</span>
        </button>
        <button type="button" className={tab === 'clipboard' ? 'active' : ''} onClick={() => setTab('clipboard')}>
          <Clipboard size={19} /><span>Clipboard</span>
        </button>
      </nav>

      {/* Full-bleed Camera QR Scanner Sheet */}
      <QrScannerSheet open={scannerOpen} onClose={() => setScannerOpen(false)} onDetected={handleQrDetected} />

      {/* Host / Receive Code Sheet */}
      {hostSheetOpen && (
        <div className="mobile-sheet-backdrop" onClick={() => setHostSheetOpen(false)}>
          <div className="mobile-sheet" onClick={(e) => e.stopPropagation()}>
            <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
              <strong>Receive on This Phone</strong>
              <button type="button" className="icon-btn" onClick={() => setHostSheetOpen(false)}><X size={17} /></button>
            </div>
            <div style={{ fontSize: '0.82rem', color: 'var(--text-secondary)' }}>
              Enter this 6-digit code on another phone or computer to send files straight to this phone:
            </div>
            <div className="pair-code-digits" style={{ textAlign: 'center', margin: '8px 0' }}>
              {hostCode ? `${hostCode.slice(0, 3)} ${hostCode.slice(3)}` : '…'}
            </div>
            <button type="button" className="btn" style={{ width: '100%' }} onClick={() => { if (hostCode) { safeCopyText(hostCode); onToast('Code copied'); } }}>
              <Check size={14} /> Copy Code
            </button>
          </div>
        </div>
      )}

      {/* Mobile Settings Sheet */}
      {settingsOpen && (
        <div className="mobile-sheet-backdrop" onClick={() => setSettingsOpen(false)}>
          <div className="mobile-sheet" onClick={(e) => e.stopPropagation()}>
            <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
              <strong>Settings</strong>
              <button type="button" className="icon-btn" onClick={() => setSettingsOpen(false)}><X size={17} /></button>
            </div>
            <div className="perm-row">
              <div>
                <div style={{ fontWeight: 700, fontSize: '0.86rem' }}>{myDeviceName}</div>
                <div style={{ fontSize: '0.73rem', color: 'var(--text-secondary)' }}>BlueInk Android v{myVersion}</div>
              </div>
              <button type="button" className="btn sm" disabled={checkingUpdate} onClick={() => checkForAndroidUpdate(false)}>
                {checkingUpdate ? 'Checking…' : 'Check Updates'}
              </button>
            </div>
            <div style={{ fontSize: '0.76rem', color: 'var(--text-secondary)', lineHeight: 1.45 }}>
              Received files save to <strong>Downloads/BlueInk</strong>. App updates verify SHA-256 and install cleanly in place.
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
