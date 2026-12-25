import { useCallback, useEffect, useRef, useState } from 'react';
import {
  Check,
  ChevronRight,
  ClipboardCopy,
  Copy,
  FileArchive,
  FileCode2,
  FileImage,
  FileMusic,
  FileText,
  FileVideo,
  Folder,
  FolderOpen,
  FolderPlus,
  Globe,
  HardDrive,
  Laptop,
  LayoutGrid,
  List,
  Menu,
  Moon,
  Pencil,
  Plus,
  QrCode,
  RefreshCw,
  Search,
  Send,
  ShieldAlert,
  ShieldCheck,
  Smartphone,
  Sun,
  Trash2,
  Upload,
  Wifi,
} from 'lucide-react';
import { api, apiUrl, initApiBase, isTauriDesktop, pickNativeFolder, uploadFileWithProgress } from './api';
import type {
  ActiveTab,
  DaemonStatus,
  FileEntry,
  NetworkAdapter,
  PendingConsentRequest,
  ShareLinkItem,
  SpacePermission,
  TransferBatch,
  ViewMode,
} from './types';
import {
  formatBytes,
  formatRelativeTime,
  isAudio,
  isCodeOrText,
  isImage,
  isPdf,
  isVideo,
  permissionLabel,
  stripHostDecorations,
} from './utils/format';
import { BlueInkLogo } from './components/BlueInkLogo';
import { NativeDialog } from './components/NativeDialog';
import { PreviewInspector } from './components/PreviewInspector';
import { TransferView } from './components/TransferView';
import { DevicesView } from './components/DevicesView';

function FileIconGlyph({ file, size = 28 }: { file: FileEntry; size?: number }) {
  if (file.isDir) return <Folder size={size} color="#2563eb" fill="rgba(37,99,235,0.14)" />;
  if (isImage(file.ext)) return <FileImage size={size} color="#0ea5e9" />;
  if (isVideo(file.ext)) return <FileVideo size={size} color="#8b5cf6" />;
  if (isAudio(file.ext)) return <FileMusic size={size} color="#ec4899" />;
  if (isPdf(file.ext)) return <FileText size={size} color="#ef4444" />;
  if (isCodeOrText(file.ext)) return <FileCode2 size={size} color="#10b981" />;
  if (file.ext === 'zip' || file.ext === 'tar' || file.ext === 'gz') {
    return <FileArchive size={size} color="#f59e0b" />;
  }
  return <FileText size={size} color="var(--text-muted)" />;
}

async function collectDroppedFiles(dataTransfer: DataTransfer): Promise<{ files: { file: File; relPath: string }[]; title: string; isFolder: boolean }> {
  const out: { file: File; relPath: string }[] = [];
  let hasDir = false;
  let firstFolder = '';

  const readEntry = (entry: FileSystemEntry, prefix: string): Promise<void> =>
    new Promise((resolve) => {
      if (entry.isFile) {
        (entry as FileSystemFileEntry).file(
          (f) => {
            out.push({ file: f, relPath: prefix ? `${prefix}/${f.name}` : f.name });
            resolve();
          },
          () => resolve()
        );
      } else if (entry.isDirectory) {
        hasDir = true;
        if (!firstFolder) firstFolder = entry.name;
        const reader = (entry as FileSystemDirectoryEntry).createReader();
        const nextPrefix = prefix ? `${prefix}/${entry.name}` : entry.name;
        const readAll = () => {
          reader.readEntries(
            async (entries) => {
              if (entries.length === 0) {
                resolve();
                return;
              }
              for (const ent of entries) {
                await readEntry(ent, nextPrefix);
              }
              readAll();
            },
            () => resolve()
          );
        };
        readAll();
      } else {
        resolve();
      }
    });

  const items = Array.from(dataTransfer.items || []);
  const entries = items
    .map((it) => (it as DataTransferItem & { webkitGetAsEntry?: () => FileSystemEntry | null }).webkitGetAsEntry?.())
    .filter((e): e is FileSystemEntry => Boolean(e));

  if (entries.length > 0) {
    for (const ent of entries) {
      await readEntry(ent, '');
    }
  } else {
    for (const f of Array.from(dataTransfer.files || [])) {
      out.push({ file: f, relPath: `Received/${f.name}` });
    }
  }

  const title = hasDir
    ? `Folder: ${firstFolder || 'Dropped Folder'}`
    : out.length === 1
      ? out[0].file.name
      : `${out.length} files`;
  return { files: out, title, isFolder: hasDir };
}

function getEffectiveScheme(): 'light' | 'dark' {
  const meta = document.querySelector('meta[name="color-scheme"]')?.getAttribute('content');
  if (meta === 'dark' || meta === 'light') return meta;
  return window.matchMedia?.('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
}

export default function App() {
  const [ready, setReady] = useState(false);
  const [status, setStatus] = useState<DaemonStatus | null>(null);
  const [authNeeded, setAuthNeeded] = useState<{ deviceName: string; localPhrase: string; mdnsUrl: string; lanUrl: string } | null>(null);
  const [scopedShare, setScopedShare] = useState<{ code: string; spaceName: string; spaceId: string; relPath: string; permission: SpacePermission; requiresPin: boolean; unlocked: boolean } | null>(null);
  const [scopedFiles, setScopedFiles] = useState<FileEntry[]>([]);
  const [scopedSub, setScopedSub] = useState('');

  const [tab, setTab] = useState<ActiveTab>('spaces');
  const [viewMode, setViewMode] = useState<ViewMode>('grid');
  const [activeSpaceId, setActiveSpaceId] = useState<string>('');
  const [subPath, setSubPath] = useState<string>('');
  const [filterQ, setFilterQ] = useState<string>('');
  const [selectedFile, setSelectedFile] = useState<FileEntry | null>(null);
  const [multiSelected, setMultiSelected] = useState<Set<string>>(new Set());
  const [railOpen, setRailOpen] = useState(false);
  const [dragActive, setDragActive] = useState(false);
  const [toast, setToast] = useState<string>('');
  const [theme, setTheme] = useState<'light' | 'dark'>(() => getEffectiveScheme());

  const [adapters, setAdapters] = useState<NetworkAdapter[]>([]);
  const [shareLinks, setShareLinks] = useState<ShareLinkItem[]>([]);
  const [pendingConsent, setPendingConsent] = useState<PendingConsentRequest[]>([]);
  const [transfers, setTransfers] = useState<TransferBatch[]>([]);
  const activeXhrsRef = useRef<Map<string, XMLHttpRequest>>(new Map());
  const pausedBatchesRef = useRef<Set<string>>(new Set());
  const cancelledBatchesRef = useRef<Set<string>>(new Set());

  // Dialog states
  const [pairDialogOpen, setPairDialogOpen] = useState(false);
  const [networkDialogOpen, setNetworkDialogOpen] = useState(false);
  const [addSpaceOpen, setAddSpaceOpen] = useState(false);
  const [phraseDialogOpen, setPhraseDialogOpen] = useState(false);

  // Inputs
  const [pinInput, setPinInput] = useState('');
  const [pinError, setPinError] = useState('');
  const [pairRequestStatus, setPairRequestStatus] = useState('');
  const [newSpaceName, setNewSpaceName] = useState('');
  const [newSpacePath, setNewSpacePath] = useState('');
  const [newSpacePerm, setNewSpacePerm] = useState<SpacePermission>('drop_two_way');
  const [customPhrase, setCustomPhrase] = useState('');
  const [clipDraft, setClipDraft] = useState('');
  const [copiedPhrase, setCopiedPhrase] = useState(false);

  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const folderInputRef = useRef<HTMLInputElement | null>(null);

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

  const refreshStatus = useCallback(async (spaceOverride?: string, subOverride?: string) => {
    const sp = spaceOverride ?? activeSpaceId;
    const sb = subOverride ?? subPath;
    const { status: code, data } = await api.getStatus(sp || undefined, sb);
    if (code === 401) {
      const errObj = data as unknown as { deviceName?: string; localPhrase?: string; mdnsUrl?: string; lanUrl?: string };
      setAuthNeeded({
        deviceName: errObj.deviceName || 'BlueInk Host',
        localPhrase: errObj.localPhrase || 'blueink',
        mdnsUrl: errObj.mdnsUrl || '',
        lanUrl: errObj.lanUrl || '',
      });
      setStatus(null);
      return;
    }
    if (data?.ok) {
      setAuthNeeded(null);
      setStatus(data);
      if (!activeSpaceId && data.activeSpaceId) {
        setActiveSpaceId(data.activeSpaceId);
      }
      setClipDraft((cur) => (cur === '' ? data.clipboard : cur));
    }
  }, [activeSpaceId, subPath]);

  const refreshLinks = useCallback(async () => {
    const res = await api.getShareLinks();
    if (res.data.ok) setShareLinks(res.data.links || []);
  }, []);

  const refreshNetwork = useCallback(async () => {
    const res = await api.getNetwork();
    if (res.data.ok) setAdapters(res.data.adapters || []);
  }, []);

  useEffect(() => {
    const boot = async () => {
      await initApiBase();
      const match = window.location.pathname.match(/^\/s\/([a-zA-Z0-9_-]+)/);
      if (match) {
        const code = match[1];
        const meta = await api.getShareMeta(code);
        if (meta.data.ok) {
          setScopedShare({
            code,
            spaceName: meta.data.spaceName,
            spaceId: '',
            relPath: meta.data.relPath,
            permission: meta.data.permission,
            requiresPin: meta.data.requiresPin,
            unlocked: false,
          });
          if (!meta.data.requiresPin) {
            const un = await api.unlockShare(code, '');
            if (un.data.ok) {
              const fsRes = await api.getFiles(un.data.spaceId, un.data.relPath);
              setScopedShare((s) => (s ? { ...s, spaceId: un.data.spaceId, unlocked: true } : null));
              setScopedFiles(fsRes.data.files || []);
              setScopedSub(un.data.relPath || '');
            }
          }
        }
        setReady(true);
        return;
      }
      await refreshStatus();
      setReady(true);
    };
    boot();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Poll peers & AirDrop consent requests smoothly on host
  useEffect(() => {
    if (!status) return;
    const t = setInterval(async () => {
      refreshStatus();
      if (status.isHostPc) {
        const p = await api.getPendingConsent();
        if (p.data.ok) setPendingConsent(p.data.pending || []);
      }
    }, 3500);
    return () => clearInterval(t);
  }, [status, refreshStatus]);

  useEffect(() => {
    if (status?.isHostPc) {
      refreshLinks();
      refreshNetwork();
    }
  }, [status?.isHostPc, refreshLinks, refreshNetwork]);

  const enqueueUploads = useCallback(
    async (items: { file: File; relPath: string }[], title: string, isFolder: boolean) => {
      if (items.length === 0) return;
      const targetSpace = scopedShare?.unlocked ? scopedShare.spaceId : (activeSpaceId || status?.activeSpaceId || 'space_main');
      const batchId = `tr_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`;
      const batch: TransferBatch = {
        id: batchId,
        title,
        isFolder,
        spaceId: targetSpace,
        startedAt: Date.now(),
        paused: false,
        cancelled: false,
        items: items.map((x, idx) => ({
          id: `${batchId}_${idx}`,
          name: x.file.name,
          relativePath: x.relPath,
          sizeBytes: x.file.size,
          uploadedBytes: 0,
          status: 'queued',
        })),
      };
      setTransfers((prev) => [batch, ...prev]);
      setTab('transfers');

      for (let i = 0; i < items.length; i += 1) {
        while (pausedBatchesRef.current.has(batchId) && !cancelledBatchesRef.current.has(batchId)) {
          await new Promise((r) => setTimeout(r, 250));
        }
        if (cancelledBatchesRef.current.has(batchId)) {
          setTransfers((prev) =>
            prev.map((b) =>
              b.id === batchId
                ? {
                    ...b,
                    cancelled: true,
                    items: b.items.map((it) => (it.status === 'queued' || it.status === 'uploading' ? { ...it, status: 'cancelled' } : it)),
                  }
                : b
            )
          );
          break;
        }
        const entry = items[i];
        const itemId = `${batchId}_${i}`;
        setTransfers((prev) =>
          prev.map((b) =>
            b.id === batchId
              ? { ...b, items: b.items.map((it) => (it.id === itemId ? { ...it, status: 'uploading' } : it)) }
              : b
          )
        );
        const relWithSub = subPath && !entry.relPath.includes('/') ? `${subPath}/${entry.relPath}` : entry.relPath;
        const result = await uploadFileWithProgress(
          entry.file,
          targetSpace,
          relWithSub,
          (loaded, speedBps) => {
            setTransfers((prev) =>
              prev.map((b) =>
                b.id === batchId
                  ? {
                      ...b,
                      items: b.items.map((it) =>
                        it.id === itemId ? { ...it, uploadedBytes: loaded, speedBps } : it
                      ),
                    }
                  : b
              )
            );
          },
          (xhr) => activeXhrsRef.current.set(batchId, xhr)
        );
        activeXhrsRef.current.delete(batchId);
        setTransfers((prev) =>
          prev.map((b) =>
            b.id === batchId
              ? {
                  ...b,
                  items: b.items.map((it) =>
                    it.id === itemId
                      ? result.ok
                        ? { ...it, status: 'done', uploadedBytes: entry.file.size, blake3: result.blake3 }
                        : { ...it, status: cancelledBatchesRef.current.has(batchId) ? 'cancelled' : 'error', error: result.error }
                      : it
                  ),
                }
              : b
          )
        );
      }
      refreshStatus();
      showToast(`Finished sending ${title}`);
    },
    [activeSpaceId, status?.activeSpaceId, subPath, scopedShare, refreshStatus, showToast]
  );

  const handleDrop = async (e: React.DragEvent) => {
    e.preventDefault();
    setDragActive(false);
    if (!status && !scopedShare?.unlocked) return;
    const dropped = await collectDroppedFiles(e.dataTransfer);
    if (dropped.files.length > 0) {
      enqueueUploads(dropped.files, dropped.title, dropped.isFolder);
    }
  };

  const handleOpenFolder = async (folder: FileEntry) => {
    setSubPath(folder.relativePath);
    setSelectedFile(null);
    setMultiSelected(new Set());
    await refreshStatus(activeSpaceId, folder.relativePath);
  };

  const handleSpaceSelect = async (spaceId: string) => {
    setActiveSpaceId(spaceId);
    setSubPath('');
    setSelectedFile(null);
    setMultiSelected(new Set());
    setTab('spaces');
    setRailOpen(false);
    await refreshStatus(spaceId, '');
  };

  const handleDeleteFile = async (file: FileEntry) => {
    const sp = activeSpaceId || status?.activeSpaceId || 'space_main';
    const res = await api.deleteFile(sp, file.relativePath);
    if (res.data.ok) {
      setSelectedFile(null);
      refreshStatus();
      showToast(`Removed ${file.name}`);
    } else {
      showToast(res.data.error || 'Could not remove item');
    }
  };

  const handleAddSpaceOpen = async () => {
    setNewSpaceName('');
    setNewSpacePath('');
    setNewSpacePerm('drop_two_way');
    if (isTauriDesktop()) {
      const picked = await pickNativeFolder();
      if (picked) {
        setNewSpacePath(picked);
        const leaf = picked.split(/[\\/]/).filter(Boolean).pop() || 'Shared Space';
        setNewSpaceName(leaf);
      }
    }
    setAddSpaceOpen(true);
  };

  const handleCreateSpace = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newSpacePath.trim()) return;
    const res = await api.createSpace(newSpaceName.trim(), newSpacePath.trim(), newSpacePerm);
    if (res.data.ok && res.data.space) {
      setAddSpaceOpen(false);
      await handleSpaceSelect(res.data.space.id);
      showToast(`Shared Space "${res.data.space.name}" added`);
    } else {
      showToast(res.data.error || 'Could not add folder');
    }
  };

  const handleRequestPair = async () => {
    setPairRequestStatus('Waiting for the host device to tap Accept…');
    const ua = navigator.userAgent;
    const guessOs = /android|iphone|ipad/i.test(ua) ? 'mobile' : /mac/i.test(ua) ? 'macos' : /win/i.test(ua) ? 'windows' : 'desktop';
    const name = guessOs === 'mobile' ? 'Phone Browser' : 'Nearby Computer';
    const req = await api.requestPair(name, guessOs, 'pair');
    if (!req.data.ok) {
      setPairRequestStatus('Could not send request.');
      return;
    }
    const reqId = req.data.reqId;
    const poll = setInterval(async () => {
      const r = await api.pollPair(reqId);
      if (r.data.status === 'accepted') {
        clearInterval(poll);
        setPairRequestStatus('');
        refreshStatus();
      } else if (r.data.status === 'declined' || r.data.status === 'expired') {
        clearInterval(poll);
        setPairRequestStatus('Connection request was declined or expired.');
      }
    }, 1500);
  };

  const handlePinSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setPinError('');
    const res = await api.pairWithPin(pinInput.trim());
    if (res.data.ok) {
      setPinInput('');
      refreshStatus();
    } else {
      setPinError(res.data.error || 'Incorrect PIN');
    }
  };

  // Loading state
  if (!ready) {
    return (
      <div className="pair-shell">
        <div style={{ display: 'flex', flexDirection: 'column', alignItems: 'center', gap: 12 }}>
          <BlueInkLogo size={48} />
          <div style={{ fontSize: '0.86rem', color: 'var(--text-secondary)', fontWeight: 600 }}>Starting BlueInk…</div>
        </div>
      </div>
    );
  }

  // Scoped Share Link View (`/s/:code`)
  if (scopedShare) {
    return (
      <div className="pair-shell">
        <div className="pair-card" style={{ maxWidth: scopedShare.unlocked ? 760 : 420, textAlign: scopedShare.unlocked ? 'left' : 'center' }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 12, justifyContent: scopedShare.unlocked ? 'flex-start' : 'center' }}>
            <BlueInkLogo size={40} />
            <div>
              <div style={{ fontWeight: 800, fontSize: '1.1rem' }}>{scopedShare.spaceName}</div>
              <div style={{ fontSize: '0.78rem', color: 'var(--text-secondary)' }}>
                Shared securely over local Wi-Fi · {permissionLabel(scopedShare.permission)}
              </div>
            </div>
          </div>

          {!scopedShare.unlocked ? (
            <form
              onSubmit={async (e) => {
                e.preventDefault();
                setPinError('');
                const un = await api.unlockShare(scopedShare.code, pinInput.trim());
                if (un.data.ok) {
                  const fsRes = await api.getFiles(un.data.spaceId, un.data.relPath);
                  setScopedShare({ ...scopedShare, spaceId: un.data.spaceId, unlocked: true });
                  setScopedFiles(fsRes.data.files || []);
                  setScopedSub(un.data.relPath || '');
                } else {
                  setPinError(un.data.error || 'Incorrect PIN');
                }
              }}
              style={{ display: 'flex', flexDirection: 'column', gap: 12 }}
            >
              <input
                className="text-input mono"
                placeholder="Enter 6-digit PIN"
                maxLength={6}
                value={pinInput}
                onChange={(e) => setPinInput(e.target.value.replace(/\D/g, ''))}
                style={{ textAlign: 'center', fontSize: '1.25rem', letterSpacing: '0.28em' }}
              />
              {pinError && <div style={{ color: 'var(--danger-text)', fontSize: '0.8rem', fontWeight: 600 }}>{pinError}</div>}
              <button type="submit" className="btn primary" style={{ height: 40 }}>Unlock Shared Link</button>
            </form>
          ) : (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              {scopedFiles.map((f) => (
                <div key={f.relativePath} className="panel-card" style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', padding: 12 }}>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 10, minWidth: 0 }}>
                    <FileIconGlyph file={f} size={22} />
                    <div style={{ minWidth: 0 }}>
                      <div style={{ fontWeight: 650, fontSize: '0.86rem' }}>{f.name}</div>
                      <div style={{ fontSize: '0.73rem', color: 'var(--text-muted)' }}>{f.isDir ? `${f.childCount} item(s)` : formatBytes(f.sizeBytes)}</div>
                    </div>
                  </div>
                  {scopedShare.permission !== 'view_only' && (
                    <a
                      href={apiUrl(f.isDir ? `/api/download/zip?space=${encodeURIComponent(scopedShare.spaceId)}&path=${encodeURIComponent(f.relativePath)}` : `/api/download?space=${encodeURIComponent(scopedShare.spaceId)}&path=${encodeURIComponent(f.relativePath)}`)}
                      className="btn sm primary"
                      style={{ textDecoration: 'none' }}
                    >
                      {f.isDir ? 'Download ZIP' : 'Download'}
                    </a>
                  )}
                </div>
              ))}
              {scopedFiles.length === 0 && scopedSub && (
                <a
                  href={apiUrl(`/api/download?space=${encodeURIComponent(scopedShare.spaceId)}&path=${encodeURIComponent(scopedSub)}`)}
                  className="btn primary"
                  style={{ textDecoration: 'none', alignSelf: 'flex-start' }}
                >
                  Download Shared File
                </a>
              )}
            </div>
          )}
        </div>
      </div>
    );
  }

  // Remote Pairing Gate (when another phone or computer connects)
  if (authNeeded || !status) {
    return (
      <div className="pair-shell">
        <div className="pair-card">
          <div style={{ display: 'flex', justifyContent: 'center' }}>
            <BlueInkLogo size={54} />
          </div>
          <div>
            <h1 style={{ margin: 0, fontSize: '1.3rem', fontWeight: 800, letterSpacing: '-0.02em' }}>
              Connect to {authNeeded?.deviceName || 'BlueInk'}
            </h1>
            <p style={{ margin: '6px 0 0', fontSize: '0.84rem', color: 'var(--text-secondary)', lineHeight: 1.5 }}>
              Request 1-click approval on the host screen — or enter its 6-digit pairing PIN.
            </p>
          </div>
          <button type="button" className="btn primary" style={{ height: 42, width: '100%' }} onClick={handleRequestPair}>
            <Laptop size={16} /> Request Access (Accept on Host)
          </button>
          {pairRequestStatus && (
            <div style={{ fontSize: '0.8rem', color: 'var(--accent-text)', fontWeight: 600 }}>
              {pairRequestStatus}
            </div>
          )}
          <div style={{ fontSize: '0.72rem', color: 'var(--text-muted)', textTransform: 'uppercase', letterSpacing: '0.08em' }}>
            or enter 6-digit PIN
          </div>
          <form onSubmit={handlePinSubmit} style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <input
              className="text-input mono"
              placeholder="000000"
              maxLength={6}
              inputMode="numeric"
              value={pinInput}
              onChange={(e) => setPinInput(e.target.value.replace(/\D/g, ''))}
              style={{ textAlign: 'center', fontSize: '1.4rem', letterSpacing: '0.32em', padding: '10px 14px' }}
              aria-label="6-digit pairing PIN"
            />
            {pinError && <div style={{ color: 'var(--danger-text)', fontSize: '0.8rem', fontWeight: 600 }}>{pinError}</div>}
            <button type="submit" className="btn" style={{ height: 40, width: '100%' }}>
              Pair with PIN
            </button>
          </form>
        </div>
      </div>
    );
  }

  const activeSpace = status.spaces.find((s) => s.id === (activeSpaceId || status.activeSpaceId)) || status.spaces[0];
  const filteredFiles = (status.files || []).filter((f) =>
    !filterQ.trim() || f.name.toLowerCase().includes(filterQ.trim().toLowerCase())
  );
  const subSegments = subPath ? subPath.split('/').filter(Boolean) : [];
  const activeTransferCount = transfers.filter((b) => b.items.some((i) => i.status === 'queued' || i.status === 'uploading')).length;
  const fwMissing = status.firewall && status.firewall.status === 'missing';
  const friendlyHost = stripHostDecorations(status.mdnsUrl || status.lanUrl);
  const ipHost = stripHostDecorations(status.lanUrl);

  return (
    <div
      className={`app-shell ${selectedFile && tab === 'spaces' ? 'has-inspector' : ''}`}
      onDragOver={(e) => {
        e.preventDefault();
        setDragActive(true);
      }}
      onDragLeave={(e) => {
        if (e.currentTarget === e.target) setDragActive(false);
      }}
      onDrop={handleDrop}
    >
      {railOpen && <div className="rail-backdrop" onClick={() => setRailOpen(false)} />}

      {/* Left Translucent Rail */}
      <aside className={`rail ${railOpen ? 'open' : ''}`}>
        <div className="brand-row">
          <div className="brand-left">
            <BlueInkLogo size={34} />
            <div>
              <div className="brand-title">Blue<span>Ink</span></div>
              <span className="brand-ver">v{status.version} · {isTauriDesktop() ? 'Desktop App' : 'Web / PWA'}</span>
            </div>
          </div>
          <button
            type="button"
            className="icon-btn bordered"
            onClick={toggleTheme}
            aria-label={theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}
            title={theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}
          >
            {theme === 'dark' ? <Sun size={15} /> : <Moon size={15} />}
          </button>
        </div>

        {/* Live Local Wi-Fi Presence Card (`imonline.local`) */}
        <div className="presence-card">
          <div className="presence-eyebrow">
            <span>
              <span className={`status-dot ${fwMissing ? 'warn' : status.sharingPaused ? 'off' : 'ok'}`} />
              {status.sharingPaused ? 'Paused' : 'On Local Wi-Fi'}
            </span>
            {status.isHostPc && (
              <button
                type="button"
                className="icon-btn"
                style={{ width: 22, height: 22 }}
                title="Network adapters & firewall"
                onClick={() => {
                  refreshNetwork();
                  setNetworkDialogOpen(true);
                }}
              >
                <Wifi size={13} />
              </button>
            )}
          </div>

          <div className="phrase-pill">
            <span className="phrase-text">{friendlyHost}</span>
            <div className="phrase-actions">
              <button
                type="button"
                className="phrase-mini-btn"
                title="Copy address"
                onClick={() => {
                  navigator.clipboard?.writeText(status.mdnsUrl || status.lanUrl).catch(() => {});
                  setCopiedPhrase(true);
                  setTimeout(() => setCopiedPhrase(false), 1400);
                  showToast(`Copied ${friendlyHost}`);
                }}
              >
                {copiedPhrase ? <Check size={13} /> : <Copy size={13} />}
              </button>
              {status.isHostPc && (
                <>
                  <button
                    type="button"
                    className="phrase-mini-btn"
                    title="Shuffle friendly phrase"
                    onClick={async () => {
                      const r = await api.shufflePhrase();
                      if (r.data.ok) {
                        refreshStatus();
                        showToast(`Now reachable as ${r.data.localPhrase}.local`);
                      }
                    }}
                  >
                    <RefreshCw size={12} />
                  </button>
                  <button
                    type="button"
                    className="phrase-mini-btn"
                    title="Customize word"
                    onClick={() => {
                      setCustomPhrase(status.localPhrase);
                      setPhraseDialogOpen(true);
                    }}
                  >
                    <Pencil size={12} />
                  </button>
                </>
              )}
            </div>
          </div>

          <div className="ip-row">
            <span className="mono" style={{ fontSize: '0.72rem' }}>Fallback: {ipHost}</span>
            {status.isHostPc && (
              <button
                type="button"
                style={{ border: 'none', background: 'none', padding: 0, color: 'var(--accent-text)', fontSize: '0.71rem', fontWeight: 700 }}
                onClick={() => {
                  refreshNetwork();
                  setNetworkDialogOpen(true);
                }}
              >
                Switch
              </button>
            )}
          </div>

          {status.isHostPc && fwMissing && (
            <button
              type="button"
              className="firewall-cta"
              onClick={async () => {
                const res = await api.allowFirewall();
                showToast(res.data.ok ? (res.data.message || 'Firewall updated') : (res.data.error || 'Cancelled'));
                refreshStatus();
              }}
            >
              <ShieldAlert size={13} /> Allow in Windows Firewall
            </button>
          )}
        </div>

        {/* Shared Spaces (Selective Sharing) */}
        <div className="nav-section">
          <div className="nav-section-head">
            <span>Shared Spaces</span>
            {status.isHostPc && (
              <button
                type="button"
                className="icon-btn"
                style={{ width: 20, height: 20 }}
                onClick={handleAddSpaceOpen}
                title="Add Shared Space"
                aria-label="Add Shared Space"
              >
                <Plus size={14} />
              </button>
            )}
          </div>
          {status.spaces.map((sp) => (
            <button
              key={sp.id}
              type="button"
              className={`nav-btn ${tab === 'spaces' && activeSpace?.id === sp.id ? 'active' : ''}`}
              onClick={() => handleSpaceSelect(sp.id)}
            >
              <div className="nav-btn-left">
                <HardDrive size={16} />
                <span>{sp.name}</span>
              </div>
              <span className="perm-micro">
                {sp.permission === 'view_only' ? 'View' : sp.permission === 'read_download' ? 'Read' : 'Drop'}
              </span>
            </button>
          ))}
        </div>

        {/* Main Navigation */}
        <div className="nav-section">
          <div className="nav-section-head"><span>Connect & Tools</span></div>
          <button type="button" className={`nav-btn ${tab === 'devices' ? 'active' : ''}`} onClick={() => { setTab('devices'); setRailOpen(false); }}>
            <div className="nav-btn-left"><Laptop size={16} /><span>Nearby Devices</span></div>
            <span className={`count-badge ${status.peers.length > 0 ? 'accent' : ''}`}>{status.peers.length}</span>
          </button>
          <button type="button" className={`nav-btn ${tab === 'transfers' ? 'active' : ''}`} onClick={() => { setTab('transfers'); setRailOpen(false); }}>
            <div className="nav-btn-left"><Send size={16} /><span>Transfers</span></div>
            {activeTransferCount > 0 && <span className="count-badge accent">{activeTransferCount}</span>}
          </button>
          <button type="button" className={`nav-btn ${tab === 'clipboard' ? 'active' : ''}`} onClick={() => { setTab('clipboard'); setRailOpen(false); }}>
            <div className="nav-btn-left"><ClipboardCopy size={16} /><span>Clipboard Sync</span></div>
          </button>
        </div>

        {/* Quick Pair Button */}
        {status.isHostPc && (
          <div style={{ marginTop: 'auto', display: 'flex', flexDirection: 'column', gap: 8 }}>
            <button type="button" className="btn primary" style={{ width: '100%' }} onClick={() => setPairDialogOpen(true)}>
              <QrCode size={15} /> Pair Phone / Guest
            </button>
            {status.anywhere?.enabled && (
              <div className="tag accent" style={{ justifyContent: 'center', padding: '5px 8px' }}>
                <Globe size={12} /> Anywhere: {status.anywhere.phrase}
              </div>
            )}
          </div>
        )}
      </aside>

      {/* Center Workspace */}
      <main className="workspace">
        {dragActive && (
          <div className="drop-overlay">
            <Upload size={42} />
            <div style={{ fontWeight: 800, fontSize: '1.1rem' }}>Drop files or entire folders</div>
            <div style={{ fontSize: '0.84rem' }}>Preserves folder structure & verifies every byte with BLAKE3</div>
          </div>
        )}

        <header className="topbar">
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
            <button type="button" className="icon-btn bordered mobile-header-btn" aria-label="Open menu" onClick={() => setRailOpen(true)}>
              <Menu size={17} />
            </button>
            {tab === 'spaces' ? (
              <nav className="breadcrumbs" aria-label="Folder breadcrumbs">
                <button
                  type="button"
                  className={`crumb-btn ${subSegments.length === 0 ? 'current' : ''}`}
                  onClick={() => {
                    setSubPath('');
                    refreshStatus(activeSpace?.id, '');
                  }}
                >
                  <FolderOpen size={15} color="var(--accent-text)" />
                  {activeSpace?.name || 'Shared Space'}
                </button>
                {subSegments.map((seg, idx) => {
                  const target = subSegments.slice(0, idx + 1).join('/');
                  const isLast = idx === subSegments.length - 1;
                  return (
                    <span key={target} style={{ display: 'inline-flex', alignItems: 'center', gap: 2 }}>
                      <ChevronRight size={14} color="var(--text-muted)" />
                      <button
                        type="button"
                        className={`crumb-btn ${isLast ? 'current' : ''}`}
                        onClick={() => {
                          setSubPath(target);
                          refreshStatus(activeSpace?.id, target);
                        }}
                      >
                        {seg}
                      </button>
                    </span>
                  );
                })}
              </nav>
            ) : (
              <div style={{ fontWeight: 800, fontSize: '1rem', letterSpacing: '-0.02em' }}>
                {tab === 'devices' ? 'Nearby Devices' : tab === 'transfers' ? 'Folder Transfers' : 'Clipboard Sync'}
              </div>
            )}
          </div>

          {tab === 'spaces' && (
            <div className="topbar-controls">
              <div className="search-box hide-mobile">
                <Search size={14} color="var(--text-muted)" />
                <input
                  placeholder="Filter files…"
                  value={filterQ}
                  onChange={(e) => setFilterQ(e.target.value)}
                  aria-label="Filter files"
                />
              </div>
              <div className="segmented" role="group" aria-label="View mode">
                <button type="button" className={viewMode === 'grid' ? 'active' : ''} onClick={() => setViewMode('grid')} aria-label="Grid view">
                  <LayoutGrid size={14} />
                </button>
                <button type="button" className={viewMode === 'list' ? 'active' : ''} onClick={() => setViewMode('list')} aria-label="List view">
                  <List size={14} />
                </button>
              </div>
              {(status.isHostPc || activeSpace?.permission === 'drop_two_way') && (
                <>
                  <button type="button" className="btn" onClick={() => fileInputRef.current?.click()}>
                    <Upload size={14} /> Upload Files
                  </button>
                  <button type="button" className="btn primary hide-mobile" onClick={() => folderInputRef.current?.click()}>
                    <FolderPlus size={14} /> Send Folder
                  </button>
                </>
              )}
              <input
                ref={fileInputRef}
                type="file"
                multiple
                hidden
                onChange={(e) => {
                  const list = Array.from(e.target.files || []);
                  if (list.length > 0) {
                    enqueueUploads(
                      list.map((f) => ({ file: f, relPath: subPath ? `${subPath}/${f.name}` : `Received/${f.name}` })),
                      list.length === 1 ? list[0].name : `${list.length} files`,
                      false
                    );
                  }
                  e.target.value = '';
                }}
              />
              <input
                ref={folderInputRef}
                type="file"
                multiple
                hidden
                {...({ webkitdirectory: '', directory: '' } as Record<string, string>)}
                onChange={(e) => {
                  const list = Array.from(e.target.files || []);
                  if (list.length > 0) {
                    const first = (list[0] as File & { webkitRelativePath?: string }).webkitRelativePath?.split('/')[0] || 'Folder';
                    enqueueUploads(
                      list.map((f) => ({
                        file: f,
                        relPath: (f as File & { webkitRelativePath?: string }).webkitRelativePath || f.name,
                      })),
                      `Folder: ${first}`,
                      true
                    );
                  }
                  e.target.value = '';
                }}
              />
            </div>
          )}
        </header>

        <div className="content-scroll">
          {tab === 'spaces' && (
            <>
              {activeSpace && status.isHostPc && (
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 14, flexWrap: 'wrap', gap: 8 }}>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                    <span className="tag accent">{permissionLabel(activeSpace.permission)}</span>
                    <span style={{ fontSize: '0.76rem', color: 'var(--text-muted)' }}>
                      {filteredFiles.length} item(s)
                    </span>
                  </div>
                  <select
                    className="select-input"
                    style={{ width: 'auto', padding: '4px 10px', fontSize: '0.76rem' }}
                    value={activeSpace.permission}
                    aria-label="Space permission"
                    onChange={async (e) => {
                      await api.updateSpace(activeSpace.id, { permission: e.target.value as SpacePermission });
                      refreshStatus();
                      showToast('Space permissions updated');
                    }}
                  >
                    <option value="view_only">View Only (RAM preview)</option>
                    <option value="read_download">View & Download</option>
                    <option value="drop_two_way">Two-Way Drop (Uploads on)</option>
                  </select>
                </div>
              )}

              {filteredFiles.length === 0 ? (
                <div className="empty-state">
                  <Upload size={34} color="var(--accent-text)" />
                  <h3>This space is ready for your files</h3>
                  <p>
                    Drag and drop photos, videos, PDFs, or entire folders here — they transfer straight over Wi-Fi with zero cloud fees.
                  </p>
                  <div style={{ display: 'flex', gap: 8, marginTop: 6 }}>
                    <button type="button" className="btn primary" onClick={() => fileInputRef.current?.click()}>
                      <Upload size={14} /> Choose Files
                    </button>
                    <button type="button" className="btn" onClick={() => folderInputRef.current?.click()}>
                      <FolderPlus size={14} /> Choose Folder
                    </button>
                  </div>
                </div>
              ) : viewMode === 'grid' ? (
                <div className="file-grid">
                  {filteredFiles.map((file) => {
                    const isSel = selectedFile?.relativePath === file.relativePath || multiSelected.has(file.relativePath);
                    const thumbSrc = apiUrl(`/api/thumb?space=${encodeURIComponent(activeSpace?.id || 'space_main')}&path=${encodeURIComponent(file.relativePath)}`);
                    return (
                      <button
                        key={file.relativePath}
                        type="button"
                        className={`file-card ${isSel ? 'selected' : ''}`}
                        onClick={(e) => {
                          if (e.shiftKey || e.ctrlKey || e.metaKey) {
                            setMultiSelected((prev) => {
                              const next = new Set(prev);
                              if (next.has(file.relativePath)) next.delete(file.relativePath);
                              else next.add(file.relativePath);
                              return next;
                            });
                          } else {
                            setSelectedFile(file);
                          }
                        }}
                        onDoubleClick={() => {
                          if (file.isDir) handleOpenFolder(file);
                        }}
                      >
                        <div className="file-thumb-box">
                          {file.hasThumb ? (
                            <img src={thumbSrc} alt={file.name} loading="lazy" />
                          ) : (
                            <FileIconGlyph file={file} size={36} />
                          )}
                        </div>
                        <div>
                          <div className="file-name">{file.name}</div>
                          <div className="file-meta">
                            <span className="tabular">{file.isDir ? `${file.childCount} item(s)` : formatBytes(file.sizeBytes)}</span>
                            {file.isDir && (
                              <span
                                style={{ color: 'var(--accent-text)', fontWeight: 700 }}
                                onClick={(ev) => {
                                  ev.stopPropagation();
                                  handleOpenFolder(file);
                                }}
                              >
                                Open
                              </span>
                            )}
                          </div>
                        </div>
                      </button>
                    );
                  })}
                </div>
              ) : (
                <div className="file-list">
                  <div className="file-list-row header">
                    <span />
                    <span>Name</span>
                    <span>Size</span>
                    <span className="hide-mobile">Type</span>
                    <span className="hide-mobile">Modified</span>
                  </div>
                  {filteredFiles.map((file) => {
                    const isSel = selectedFile?.relativePath === file.relativePath || multiSelected.has(file.relativePath);
                    return (
                      <div
                        key={file.relativePath}
                        className={`file-list-row ${isSel ? 'selected' : ''}`}
                        onClick={() => setSelectedFile(file)}
                        onDoubleClick={() => {
                          if (file.isDir) handleOpenFolder(file);
                        }}
                      >
                        <FileIconGlyph file={file} size={18} />
                        <div className="list-name-cell">
                          <span>{file.name}</span>
                        </div>
                        <span className="tabular" style={{ fontSize: '0.76rem', color: 'var(--text-secondary)' }}>
                          {file.isDir ? `${file.childCount} items` : formatBytes(file.sizeBytes)}
                        </span>
                        <span className="hide-mobile" style={{ fontSize: '0.74rem', color: 'var(--text-muted)' }}>
                          {file.isDir ? 'Folder' : (file.ext || 'file').toUpperCase()}
                        </span>
                        <span className="hide-mobile" style={{ fontSize: '0.74rem', color: 'var(--text-muted)' }}>
                          {formatRelativeTime(file.modifiedUnix)}
                        </span>
                      </div>
                    );
                  })}
                </div>
              )}
            </>
          )}

          {tab === 'devices' && (
            <DevicesView
              peers={status.peers}
              anywhere={status.anywhere}
              isHostPc={status.isHostPc}
              onOpenPairPhone={() => setPairDialogOpen(true)}
              onToast={showToast}
              onRefresh={() => refreshStatus()}
            />
          )}

          {tab === 'transfers' && (
            <TransferView
              batches={transfers}
              onPauseToggle={(id) => {
                if (pausedBatchesRef.current.has(id)) pausedBatchesRef.current.delete(id);
                else pausedBatchesRef.current.add(id);
                setTransfers((prev) => prev.map((b) => (b.id === id ? { ...b, paused: pausedBatchesRef.current.has(id) } : b)));
              }}
              onCancel={(id) => {
                cancelledBatchesRef.current.add(id);
                activeXhrsRef.current.get(id)?.abort();
              }}
              onClearDone={() => {
                setTransfers((prev) => prev.filter((b) => b.items.some((i) => i.status === 'queued' || i.status === 'uploading')));
              }}
            />
          )}

          {tab === 'clipboard' && (
            <div className="panel-card" style={{ maxWidth: 680, display: 'flex', flexDirection: 'column', gap: 12 }}>
              <div>
                <h3 style={{ margin: 0, fontSize: '0.98rem', fontWeight: 800 }}>Shared Wi-Fi Clipboard</h3>
                <p style={{ margin: '4px 0 0', fontSize: '0.8rem', color: 'var(--text-secondary)' }}>
                  Paste any link, note, or snippet to share it instantly with paired phones and laptops.
                </p>
              </div>
              <textarea
                className="textarea-input"
                value={clipDraft}
                onChange={(e) => setClipDraft(e.target.value)}
                placeholder="Paste text or link here…"
              />
              <div style={{ display: 'flex', gap: 8, justifyContent: 'flex-end' }}>
                <button
                  type="button"
                  className="btn"
                  onClick={() => {
                    navigator.clipboard?.writeText(clipDraft).catch(() => {});
                    showToast('Copied to this device');
                  }}
                >
                  <Copy size={14} /> Copy
                </button>
                <button
                  type="button"
                  className="btn primary"
                  onClick={async () => {
                    const r = await api.sendClipboard(clipDraft);
                    if (r.data.ok) showToast('Clipboard synced across paired devices');
                  }}
                >
                  <Send size={14} /> Send to Devices
                </button>
              </div>
            </div>
          )}
        </div>

        {/* Multi-select floating bar */}
        {multiSelected.size > 0 && (
          <div className="selection-bar">
            <span>{multiSelected.size} selected</span>
            <button
              type="button"
              onClick={async () => {
                for (const rel of multiSelected) {
                  await api.deleteFile(activeSpace?.id || 'space_main', rel);
                }
                setMultiSelected(new Set());
                refreshStatus();
                showToast('Removed selected items');
              }}
            >
              <Trash2 size={13} /> Remove
            </button>
            <button type="button" onClick={() => setMultiSelected(new Set())}>Done</button>
          </div>
        )}
      </main>

      {/* Right Slide-Over Preview & Share Inspector */}
      {selectedFile && tab === 'spaces' && (
        <PreviewInspector
          file={selectedFile}
          spaceId={activeSpace?.id || 'space_main'}
          spacePermission={activeSpace?.permission || 'drop_two_way'}
          isHostPc={status.isHostPc}
          shareLinks={shareLinks}
          onClose={() => setSelectedFile(null)}
          onDelete={handleDeleteFile}
          onRefreshLinks={refreshLinks}
          onToast={showToast}
        />
      )}

      {/* Mobile Bottom Tab Bar */}
      <nav className="mobile-nav" aria-label="Primary mobile navigation">
        <button type="button" className={tab === 'spaces' ? 'active' : ''} onClick={() => setTab('spaces')}>
          <FolderOpen size={18} /><span>Spaces</span>
        </button>
        <button type="button" className={tab === 'devices' ? 'active' : ''} onClick={() => setTab('devices')}>
          <Laptop size={18} /><span>Devices</span>
        </button>
        <button type="button" className={tab === 'transfers' ? 'active' : ''} onClick={() => setTab('transfers')}>
          <Send size={18} /><span>Transfers</span>
        </button>
        <button type="button" onClick={() => fileInputRef.current?.click()}>
          <Upload size={18} /><span>Send</span>
        </button>
      </nav>

      {/* Pair Phone / Guest Dialog */}
      <NativeDialog open={pairDialogOpen} title="Pair Phone or Guest Browser" onClose={() => setPairDialogOpen(false)}>
        <div style={{ display: 'flex', flexDirection: 'column', alignItems: 'center', gap: 12, textAlign: 'center' }}>
          {pairDialogOpen && (
            <img
              src={apiUrl('/api/qr.svg')}
              alt="Scan with phone camera to connect"
              width={196}
              height={196}
              style={{ borderRadius: 12, border: '1px solid var(--border)', background: '#fff', padding: 6 }}
            />
          )}
          <div style={{ fontSize: '0.84rem', color: 'var(--text-secondary)', lineHeight: 1.5 }}>
            Scan with your phone camera, or open <strong className="mono">{ipHost}</strong> (or <strong className="mono">{friendlyHost}</strong>) in any browser on the same Wi-Fi.
          </div>
          <div style={{ fontSize: '0.75rem', color: 'var(--text-muted)', lineHeight: 1.45 }}>
            On a phone hotspot or campus/public Wi-Fi that blocks direct device access? Open <strong>Devices</strong> and turn on <strong>Anywhere Mode</strong>.
          </div>
          {status.pairPin && (
            <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
              <span className="mono" style={{ fontSize: '1.6rem', fontWeight: 800, letterSpacing: '0.2em' }}>
                {status.pairPin}
              </span>
              <button type="button" className="btn sm" onClick={async () => { await api.rotatePin(); refreshStatus(); }}>
                <RefreshCw size={13} /> New PIN
              </button>
            </div>
          )}
          <div style={{ display: 'flex', gap: 8, width: '100%' }}>
            <button
              type="button"
              className="btn danger"
              style={{ flex: 1 }}
              onClick={async () => {
                const r = await api.revokeSessions();
                refreshStatus();
                showToast(`Revoked ${r.data.revoked || 0} paired session(s)`);
              }}
            >
              Revoke Paired ({status.pairedCount})
            </button>
          </div>
        </div>
      </NativeDialog>

      {/* Network Adapter Switcher & Firewall Dialog */}
      <NativeDialog open={networkDialogOpen} title="Wi-Fi Adapters & Firewall" onClose={() => setNetworkDialogOpen(false)}>
        <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <div style={{ fontSize: '0.82rem', color: 'var(--text-secondary)' }}>
            BlueInk automatically filters out WSL, Docker, and virtual adapters so phones and laptops always receive your real Wi-Fi address.
          </div>
          {adapters.map((ad) => (
            <button
              key={ad.ip}
              type="button"
              className="panel-card"
              style={{
                display: 'flex',
                justifyContent: 'space-between',
                alignItems: 'center',
                padding: 12,
                textAlign: 'left',
                borderColor: ad.ip === status.activeIp ? 'var(--accent)' : 'var(--border)',
              }}
              onClick={async () => {
                await api.selectAdapter(ad.ip);
                refreshStatus();
                setNetworkDialogOpen(false);
                showToast(`Using adapter ${ad.ip}`);
              }}
            >
              <div>
                <div style={{ fontWeight: 700, fontSize: '0.84rem' }}>{ad.name}</div>
                <div className="mono" style={{ fontSize: '0.75rem', color: 'var(--text-secondary)' }}>{ad.ip}</div>
              </div>
              <div style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
                {ad.is_virtual && <span className="tag warn">Virtual</span>}
                {ad.ip === status.activeIp && <span className="tag ok">Active</span>}
              </div>
            </button>
          ))}
          {status.firewall?.platform === 'windows' && (
            <button
              type="button"
              className="btn"
              onClick={async () => {
                const r = await api.allowFirewall();
                showToast(r.data.ok ? (r.data.message || 'Firewall allowed') : (r.data.error || 'Cancelled'));
                refreshStatus();
              }}
            >
              <ShieldCheck size={15} /> {status.firewall.status === 'allowed' ? 'Re-verify Firewall Rule' : 'Allow BlueInk in Windows Firewall'}
            </button>
          )}
        </div>
      </NativeDialog>

      {/* Add Shared Space Dialog */}
      <NativeDialog open={addSpaceOpen} title="Add Shared Space" onClose={() => setAddSpaceOpen(false)}>
        <form onSubmit={handleCreateSpace} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <div className="form-field">
            <label htmlFor="sp-name">Space name</label>
            <input id="sp-name" className="text-input" placeholder="e.g. Client Photos" value={newSpaceName} onChange={(e) => setNewSpaceName(e.target.value)} required />
          </div>
          <div className="form-field">
            <label htmlFor="sp-path">Folder path</label>
            <div style={{ display: 'flex', gap: 6 }}>
              <input id="sp-path" className="text-input mono" placeholder="Select a folder…" value={newSpacePath} onChange={(e) => setNewSpacePath(e.target.value)} required />
              {isTauriDesktop() && (
                <button
                  type="button"
                  className="btn"
                  onClick={async () => {
                    const p = await pickNativeFolder();
                    if (p) {
                      setNewSpacePath(p);
                      if (!newSpaceName) setNewSpaceName(p.split(/[\\/]/).filter(Boolean).pop() || 'Shared Space');
                    }
                  }}
                >
                  Browse
                </button>
              )}
            </div>
          </div>
          <div className="form-field">
            <label htmlFor="sp-perm">Guest permission</label>
            <select id="sp-perm" className="select-input" value={newSpacePerm} onChange={(e) => setNewSpacePerm(e.target.value as SpacePermission)}>
              <option value="view_only">View Only (RAM preview, no downloads)</option>
              <option value="read_download">View & Download (including folder ZIPs)</option>
              <option value="drop_two_way">Two-Way Drop (devices can upload)</option>
            </select>
          </div>
          <button type="submit" className="btn primary" style={{ height: 40 }}>Add Space</button>
        </form>
      </NativeDialog>

      {/* Custom Friendly Local Word Dialog */}
      <NativeDialog open={phraseDialogOpen} title="Customize Local Word" onClose={() => setPhraseDialogOpen(false)}>
        <form
          onSubmit={async (e) => {
            e.preventDefault();
            const r = await api.setPhrase(customPhrase);
            if (r.data.ok) {
              setPhraseDialogOpen(false);
              refreshStatus();
              showToast(`Local name set to ${r.data.localPhrase}.local`);
            }
          }}
          style={{ display: 'flex', flexDirection: 'column', gap: 12 }}
        >
          <div className="form-field">
            <label htmlFor="custom-word">Easy word (becomes &lt;word&gt;.local)</label>
            <input
              id="custom-word"
              className="text-input mono"
              value={customPhrase}
              onChange={(e) => setCustomPhrase(e.target.value)}
              placeholder="imonline"
              required
            />
          </div>
          <button type="submit" className="btn primary">Save Local Name</button>
        </form>
      </NativeDialog>

      {/* AirDrop / LocalSend-Style Incoming Consent Modal */}
      <NativeDialog
        open={pendingConsent.length > 0}
        title={pendingConsent[0]?.mode === 'transfer' ? 'Incoming Files' : 'Connection Request'}
        closedBy="none"
        onClose={() => {}}
      >
        {pendingConsent[0] && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 14, textAlign: 'center', alignItems: 'center' }}>
            <div style={{ width: 52, height: 52, borderRadius: 16, background: 'var(--accent-soft)', color: 'var(--accent-text)', display: 'flex', alignItems: 'center', justifyContent: 'center' }}>
              {pendingConsent[0].osLabel === 'mobile' ? <Smartphone size={26} /> : <Laptop size={26} />}
            </div>
            <div>
              <div style={{ fontWeight: 800, fontSize: '1.05rem' }}>{pendingConsent[0].deviceName}</div>
              <div style={{ fontSize: '0.84rem', color: 'var(--text-secondary)', marginTop: 4 }}>{pendingConsent[0].summary}</div>
            </div>
            <div style={{ display: 'flex', gap: 10, width: '100%' }}>
              <button
                type="button"
                className="btn"
                style={{ flex: 1, height: 40 }}
                onClick={async () => {
                  await api.respondConsent(pendingConsent[0].reqId, false);
                  setPendingConsent((prev) => prev.slice(1));
                }}
              >
                Decline
              </button>
              <button
                type="button"
                className="btn primary"
                style={{ flex: 1, height: 40 }}
                onClick={async () => {
                  await api.respondConsent(pendingConsent[0].reqId, true);
                  setPendingConsent((prev) => prev.slice(1));
                  refreshStatus();
                  showToast('Device connected');
                }}
              >
                Accept
              </button>
            </div>
          </div>
        )}
      </NativeDialog>

      {toast && <div className="toast-bar" role="status">{toast}</div>}
    </div>
  );
}
