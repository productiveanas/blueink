import { useCallback, useEffect, useRef, useState } from 'react';
import {
  Check,
  Copy,
  Download,
  FolderOpen,
  Laptop,
  Menu,
  Moon,
  Plus,
  RefreshCw,
  Send,
  Settings,
  ShieldAlert,
  ShieldCheck,
  Smartphone,
  Sun,
} from 'lucide-react';
import {
  api,
  apiUrl,
  checkDesktopUpdate,
  getAutostart,
  initApiBase,
  installDesktopUpdate,
  isTauriDesktop,
  pickNativeFiles,
  pickNativeFolder,
  setAutostart,
} from './api';
import type {
  ActiveTab,
  DaemonStatus,
  NetworkAdapter,
  PairedDevice,
  PendingConsentRequest,
  SpacePermission,
  TransferBatch,
  UpdateInfo,
} from './types';
import { BlueInkLogo } from './components/BlueInkLogo';
import { NativeDialog } from './components/NativeDialog';
import { ModernSelect } from './components/ModernSelect';
import { DevicesView } from './components/DevicesView';
import { TransferView } from './components/TransferView';
import { FoldersView } from './components/FoldersView';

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
  const [toast, setToast] = useState('');
  const [theme, setTheme] = useState<'light' | 'dark'>(() => getEffectiveScheme());

  const [adapters, setAdapters] = useState<NetworkAdapter[]>([]);
  const [pendingConsent, setPendingConsent] = useState<PendingConsentRequest[]>([]);
  const [transfers, setTransfers] = useState<TransferBatch[]>([]);

  // Dialogs
  const [pairOpen, setPairOpen] = useState(false);
  const [pairSession, setPairSession] = useState<{ code: string; connectUrl: string; lanUrl: string; connected: boolean; lastError?: string | null } | null>(null);
  const [pairBusy, setPairBusy] = useState(false);
  const [copiedLink, setCopiedLink] = useState(false);

  const [settingsOpen, setSettingsOpen] = useState(false);
  const [autostartOn, setAutostartOn] = useState(false);
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const [updating, setUpdating] = useState(false);
  const [checkingUpdate, setCheckingUpdate] = useState(false);

  const [addFolderOpen, setAddFolderOpen] = useState(false);
  const [newFolderName, setNewFolderName] = useState('');
  const [newFolderPath, setNewFolderPath] = useState('');
  const [newFolderPerm, setNewFolderPerm] = useState<SpacePermission>('read_download');

  const [permDevice, setPermDevice] = useState<PairedDevice | null>(null);
  const [clipDevice, setClipDevice] = useState<PairedDevice | null>(null);
  const [clipDraft, setClipDraft] = useState('');

  // Guest pairing inputs
  const [pinInput, setPinInput] = useState('');
  const [pinError, setPinError] = useState('');
  const [pairRequestStatus, setPairRequestStatus] = useState('');

  const hiddenSendRef = useRef<HTMLInputElement | null>(null);
  const sendTargetRef = useRef<PairedDevice | null>(null);

  const showToast = useCallback((msg: string) => {
    setToast(msg);
    setTimeout(() => setToast((cur) => (cur === msg ? '' : cur)), 2800);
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
      setClipDraft((cur) => (cur === '' ? data.clipboard : cur));
    }
  }, []);

  const refreshNetwork = useCallback(async () => {
    const res = await api.getNetwork();
    if (res.data.ok) setAdapters(res.data.adapters || []);
  }, []);

  useEffect(() => {
    const boot = async () => {
      await initApiBase();
      await refreshStatus();
      if (isTauriDesktop()) {
        getAutostart().then(setAutostartOn).catch(() => {});
        checkDesktopUpdate().then((info) => {
          if (info.available) setUpdateInfo(info);
        }).catch(() => {});
      }
      setReady(true);
    };
    boot();
  }, [refreshStatus]);

  useEffect(() => {
    if (!status) return;
    const t = setInterval(async () => {
      refreshStatus();
      if (status.isHostPc) {
        const p = await api.getPendingConsent();
        if (p.data.ok) setPendingConsent(p.data.pending || []);
      }
    }, 3000);
    return () => clearInterval(t);
  }, [status, refreshStatus]);

  useEffect(() => {
    if (status?.isHostPc) refreshNetwork();
  }, [status?.isHostPc, refreshNetwork]);

  const handleOpenPair = async () => {
    setPairOpen(true);
    setPairBusy(true);
    setPairSession(null);
    const res = await api.startPairingSession();
    setPairBusy(false);
    if (res.data.ok) {
      setPairSession(res.data);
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

  const handleAddFolderOpen = async () => {
    setNewFolderName('');
    setNewFolderPath('');
    setNewFolderPerm('read_download');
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

  const handleRespondConsent = async (req: PendingConsentRequest, accept: boolean) => {
    const r = await api.respondConsent(req.reqId, accept);
    setPendingConsent((prev) => prev.filter((x) => x.reqId !== req.reqId));
    if (accept && r.data.ok) {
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

  return (
    <div className="app-shell">
      {railOpen && <div className="rail-backdrop" onClick={() => setRailOpen(false)} />}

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

      {/* Quiet, Clean Left Sidebar */}
      <aside className={`rail ${railOpen ? 'open' : ''}`}>
        <div className="brand-row">
          <div className="brand-left">
            <BlueInkLogo size={32} />
            <div>
              <div className="brand-title">Blue<span>Ink</span></div>
              <span className="brand-ver">v{status.version}</span>
            </div>
          </div>
          <div style={{ display: 'flex', gap: 4 }}>
            <button
              type="button"
              className="icon-btn"
              onClick={toggleTheme}
              aria-label={theme === 'dark' ? 'Light theme' : 'Dark theme'}
            >
              {theme === 'dark' ? <Sun size={15} /> : <Moon size={15} />}
            </button>
            <button
              type="button"
              className="icon-btn"
              onClick={() => { refreshNetwork(); setSettingsOpen(true); }}
              aria-label="Settings"
            >
              <Settings size={15} />
            </button>
          </div>
        </div>

        <nav className="nav-section" aria-label="Main navigation">
          <button type="button" className={`nav-btn ${tab === 'devices' ? 'active' : ''}`} onClick={() => { setTab('devices'); setRailOpen(false); }}>
            <div className="nav-btn-left"><Smartphone size={16} /><span>Devices</span></div>
            <span className={`count-badge ${onlineCount > 0 ? 'accent' : ''}`}>{status.devices.length}</span>
          </button>
          <button type="button" className={`nav-btn ${tab === 'transfers' ? 'active' : ''}`} onClick={() => { setTab('transfers'); setRailOpen(false); }}>
            <div className="nav-btn-left"><Send size={16} /><span>Transfers</span></div>
            {status.transfers.length > 0 && <span className="count-badge">{status.transfers.length}</span>}
          </button>
          <button type="button" className={`nav-btn ${tab === 'folders' ? 'active' : ''}`} onClick={() => { setTab('folders'); setRailOpen(false); }}>
            <div className="nav-btn-left"><FolderOpen size={16} /><span>Shared Folders</span></div>
            {status.spaces.length > 0 && <span className="count-badge">{status.spaces.length}</span>}
          </button>
        </nav>

        <div style={{ marginTop: 'auto', display: 'flex', flexDirection: 'column', gap: 8 }}>
          {fwMissing && (
            <button
              type="button"
              className="firewall-cta"
              onClick={async () => {
                const r = await api.allowFirewall();
                showToast(r.data.ok ? 'Firewall updated' : (r.data.error || 'Cancelled'));
                refreshStatus();
              }}
            >
              <ShieldAlert size={13} /> Allow on Wi-Fi
            </button>
          )}
          <button type="button" className="btn primary" style={{ width: '100%', height: 40 }} onClick={handleOpenPair}>
            <Plus size={16} /> Pair Device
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
            {tab === 'devices' ? 'Devices' : tab === 'transfers' ? 'Transfers' : 'Shared Folders'}
          </span>
          <button type="button" className="btn sm primary" onClick={handleOpenPair}>
            <Plus size={14} /> Pair
          </button>
        </header>

        <div className="content-scroll">
          {tab === 'devices' && (
            <DevicesView
              devices={status.devices}
              spaces={status.spaces}
              isHostPc={status.isHostPc}
              onPairDevice={handleOpenPair}
              onSendFiles={handleSendFiles}
              onOpenPermissions={(d) => setPermDevice(d)}
              onOpenClipboard={(d) => { setClipDraft(status.clipboard || ''); setClipDevice(d); }}
              onRemoveDevice={async (d) => {
                await api.removeDevice(d.id);
                refreshStatus();
                showToast(`Disconnected ${d.name}`);
              }}
            />
          )}

          {tab === 'transfers' && (
            <TransferView
              batches={transfers}
              history={status.transfers}
              receivedDir={status.receivedDir}
              onOpenReceived={(p) => api.openReceivedFolder(p)}
              onClearDone={() => setTransfers([])}
            />
          )}

          {tab === 'folders' && (
            <FoldersView
              spaces={status.spaces}
              devices={status.devices}
              onAddFolder={handleAddFolderOpen}
              onUpdatePerm={async (id, permission) => {
                await api.updateSpace(id, { permission });
                refreshStatus();
                showToast('Folder access updated');
              }}
              onRemoveFolder={async (sp) => {
                await api.deleteSpace(sp.id);
                refreshStatus();
                showToast(`Stopped sharing ${sp.name}`);
              }}
              onToggleDeviceFolder={handleToggleDeviceFolder}
            />
          )}
        </div>
      </main>

      {/* Unified 1-Step Pair Device Dialog */}
      <NativeDialog open={pairOpen} title="Pair a Device" onClose={() => setPairOpen(false)}>
        <div style={{ display: 'flex', flexDirection: 'column', alignItems: 'center', gap: 14, textAlign: 'center' }}>
          {pairBusy ? (
            <div style={{ padding: '44px 0', color: 'var(--text-secondary)', fontSize: '0.86rem' }}>
              Preparing pairing code…
            </div>
          ) : pairSession ? (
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
                  Scan with your camera, or open <strong style={{ color: 'var(--text-primary)' }}>redlineseal.com/blueink</strong>
                </div>
              </div>

              <div style={{ display: 'flex', gap: 8, width: '100%' }}>
                <button
                  type="button"
                  className="btn"
                  style={{ flex: 1 }}
                  onClick={() => {
                    navigator.clipboard?.writeText(pairSession.connectUrl).catch(() => {});
                    setCopiedLink(true);
                    setTimeout(() => setCopiedLink(false), 1500);
                    showToast('Link copied');
                  }}
                >
                  {copiedLink ? <Check size={14} /> : <Copy size={14} />} {copiedLink ? 'Copied' : 'Copy Link'}
                </button>
                <button type="button" className="btn" onClick={handleOpenPair}>
                  <RefreshCw size={14} /> New Code
                </button>
              </div>

              <div className="pair-status-row">
                <span className={`status-dot ${pairSession.connected ? 'ok' : 'warn'}`} />
                <span>
                  {pairSession.connected
                    ? 'Waiting for device to connect…'
                    : 'Direct link unavailable right now — check your internet connection'}
                </span>
              </div>
            </>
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
        title={permDevice ? `${permDevice.name} Permissions` : 'Permissions'}
        onClose={() => setPermDevice(null)}
      >
        {permDevice && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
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

      {/* Clipboard Dialog */}
      <NativeDialog
        open={Boolean(clipDevice)}
        title={clipDevice ? `Clipboard · ${clipDevice.name}` : 'Clipboard'}
        onClose={() => setClipDevice(null)}
      >
        <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <textarea
            className="textarea-input"
            rows={4}
            placeholder="Paste text or a link to send…"
            value={clipDraft}
            onChange={(e) => setClipDraft(e.target.value)}
          />
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
            <button
              type="button"
              className="btn"
              onClick={() => { navigator.clipboard?.writeText(clipDraft).catch(() => {}); showToast('Copied'); }}
            >
              <Copy size={14} /> Copy
            </button>
            <button
              type="button"
              className="btn primary"
              onClick={async () => {
                await api.sendClipboard(clipDraft);
                setClipDevice(null);
                showToast('Sent to clipboard');
              }}
            >
              <Send size={14} /> Send
            </button>
          </div>
        </div>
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

      {toast && <div className="toast-bar" role="status">{toast}</div>}
    </div>
  );
}
