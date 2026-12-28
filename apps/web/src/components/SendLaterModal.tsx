import { useEffect, useRef, useState } from 'react';
import {
  Clock,
  File as FileIcon,
  Flame,
  FolderOpen,
  Link2,
  Lock,
  Plus,
  StickyNote,
  X,
} from 'lucide-react';
import { api, isAndroidApp, isTauriDesktop, pickNativeFiles, pickNativeFolder } from '../api';
import type { OutboxPackage, PairedDevice } from '../types';
import { formatBytes } from '../utils/format';
import { bytesToBase64 } from '../utils/blueinkCrypto';
import {
  encryptedHoldSize,
  encryptHoldFileToBlob,
  generateHoldKey,
  sealHoldManifest,
  toBase64Url,
} from '../utils/blueinkHoldCrypto';
import { NativeDialog } from './NativeDialog';

const DEFAULT_HOLD_API = 'https://api.redlineseal.com';
const MAX_HOLD_BYTES = 50 * 1024 * 1024;

interface DraftItem {
  id: string;
  kind: 'file' | 'folder' | 'text' | 'url';
  name: string;
  relPath: string;
  sourcePath?: string;
  fileObj?: File;
  sizeBytes: number;
  mime?: string;
  text?: string;
  url?: string;
}

interface SendLaterModalProps {
  open: boolean;
  onClose: () => void;
  pairedDevices: PairedDevice[];
  defaultRelayUrl?: string;
  senderName: string;
  onCreated: (pkg: OutboxPackage) => void;
  onToast: (msg: string, tone?: 'info' | 'success' | 'error') => void;
}

export function SendLaterModal({
  open,
  onClose,
  pairedDevices,
  defaultRelayUrl,
  senderName,
  onCreated,
  onToast,
}: SendLaterModalProps) {
  const [label, setLabel] = useState('');
  const [targetKind, setTargetKind] = useState<'first_time_pickup' | 'paired_device'>('first_time_pickup');
  const [targetDeviceId, setTargetDeviceId] = useState<string>(pairedDevices[0]?.id || '');
  const [storageMode, setStorageMode] = useState<'local' | 'encrypted_hold'>('encrypted_hold');
  const [releasePolicy, setReleasePolicy] = useState<'ask_approval' | 'auto_deliver'>('auto_deliver');
  const [burnAfterRead, setBurnAfterRead] = useState(false);
  const [items, setItems] = useState<DraftItem[]>([]);
  const [noteDraft, setNoteDraft] = useState('');
  const [urlDraft, setUrlDraft] = useState('');
  const [busy, setBusy] = useState(false);
  const [uploadPct, setUploadPct] = useState<number | null>(null);
  const [statusMsg, setStatusMsg] = useState('');
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const androidStageIdRef = useRef<string>(`stg_${Date.now()}`);

  useEffect(() => {
    if (!targetDeviceId && pairedDevices.length > 0) {
      setTargetDeviceId(pairedDevices[0].id);
    }
  }, [pairedDevices, targetDeviceId]);

  // Listen for native Android SAF file/folder staging results for local ("Send when online") transfers
  useEffect(() => {
    if (!open || !isAndroidApp()) return;
    const onStaged = (ev: Event) => {
      const detail = (ev as CustomEvent<{
        ok?: boolean;
        packageId?: string;
        cancelled?: boolean;
        error?: string;
        items?: Array<{
          kind?: string;
          name?: string;
          relPath?: string;
          sourcePath?: string;
          sizeBytes?: number;
          mime?: string;
        }>;
      }>).detail;
      if (!detail || detail.packageId !== androidStageIdRef.current) return;
      if (detail.cancelled) return;
      if (!detail.ok || !Array.isArray(detail.items) || detail.items.length === 0) {
        onToast(detail.error || 'Could not attach selected files.', 'error');
        return;
      }
      const next: DraftItem[] = detail.items.map((it, idx) => ({
        id: `as_${Date.now()}_${idx}`,
        kind: 'file',
        name: it.name || 'file',
        relPath: it.relPath || it.name || 'file',
        sourcePath: it.sourcePath,
        sizeBytes: Number(it.sizeBytes || 0),
        mime: it.mime || 'application/octet-stream',
      }));
      setItems((prev) => [...prev, ...next]);
    };
    window.addEventListener('blueink-outbox-staged', onStaged);
    return () => window.removeEventListener('blueink-outbox-staged', onStaged);
  }, [open, onToast]);

  const totalBytes = items.reduce((s, it) => s + (it.sizeBytes || 0), 0);
  const overHoldCap = totalBytes > MAX_HOLD_BYTES;
  const hasFolder = items.some((i) => i.kind === 'folder');
  const hasNativeOnlyFiles = items.some((i) => i.kind === 'file' && !i.fileObj);
  const canUseHold = !overHoldCap && !hasFolder && !hasNativeOnlyFiles;

  const addFiles = async () => {
    if (storageMode === 'local') {
      if (isAndroidApp() && window.BlueInkAndroid?.pickFilesForOutbox) {
        window.BlueInkAndroid.pickFilesForOutbox(androidStageIdRef.current);
        return;
      }
      if (isTauriDesktop() && !isAndroidApp()) {
        const paths = await pickNativeFiles();
        if (paths.length === 0) return;
        const next: DraftItem[] = paths.map((p, idx) => {
          const name = p.split(/[\\/]/).pop() || 'file';
          return {
            id: `it_${Date.now()}_${idx}`,
            kind: 'file',
            name,
            relPath: name,
            sourcePath: p,
            sizeBytes: 0,
          };
        });
        setItems((prev) => [...prev, ...next]);
        return;
      }
    }
    fileInputRef.current?.click();
  };

  const addFolder = async () => {
    if (isAndroidApp() && window.BlueInkAndroid?.pickFolderForOutbox) {
      setStorageMode('local');
      window.BlueInkAndroid.pickFolderForOutbox(androidStageIdRef.current);
      return;
    }
    if (isTauriDesktop() && !isAndroidApp()) {
      const dir = await pickNativeFolder();
      if (!dir) return;
      const name = dir.split(/[\\/]/).pop() || 'Folder';
      setItems((prev) => [
        ...prev,
        { id: `fd_${Date.now()}`, kind: 'folder', name, relPath: name, sourcePath: dir, sizeBytes: 0 },
      ]);
      setStorageMode('local');
      return;
    }
    onToast('Select files for a 24h private link, or use Desktop/Android local mode for full folders.', 'info');
  };

  const onPickedBrowserFiles = (fl: FileList | null) => {
    if (!fl || fl.length === 0) return;
    const next: DraftItem[] = [];
    for (let i = 0; i < fl.length; i += 1) {
      const f = fl[i];
      next.push({
        id: `bf_${Date.now()}_${i}`,
        kind: 'file',
        name: f.name,
        relPath: (f as File & { webkitRelativePath?: string }).webkitRelativePath || f.name,
        fileObj: f,
        sizeBytes: f.size,
        mime: f.type || 'application/octet-stream',
      });
    }
    setItems((prev) => [...prev, ...next]);
    if (fileInputRef.current) fileInputRef.current.value = '';
  };

  const addNote = () => {
    const t = noteDraft.trim();
    if (!t) return;
    setItems((prev) => [
      ...prev,
      { id: `nt_${Date.now()}`, kind: 'text', name: t.slice(0, 36) + (t.length > 36 ? '…' : ''), relPath: '', sizeBytes: t.length, text: t },
    ]);
    setNoteDraft('');
  };

  const addLink = () => {
    const u = urlDraft.trim();
    if (!/^https?:\/\/\S+$/i.test(u)) {
      onToast('Enter a valid http:// or https:// link.', 'error');
      return;
    }
    setItems((prev) => [
      ...prev,
      { id: `lk_${Date.now()}`, kind: 'url', name: u.replace(/^https?:\/\//i, '').slice(0, 40), relPath: '', sizeBytes: 0, url: u },
    ]);
    setUrlDraft('');
  };

  const handleCreate = async () => {
    if (items.length === 0) {
      onToast('Add at least one file, note, or link first.', 'error');
      return;
    }
    const effectiveMode = storageMode === 'encrypted_hold' && canUseHold ? 'encrypted_hold' : 'local';
    if (storageMode === 'encrypted_hold' && !canUseHold) {
      onToast('24h private links require files under 50 MB. Switching to "Send when online".', 'info');
    }
    if (effectiveMode === 'local' && items.some((i) => i.kind === 'file' && !i.sourcePath)) {
      onToast('For "Send when online", re-pick files after selecting that option so they stay saved on this device.', 'error');
      return;
    }

    setBusy(true);
    setUploadPct(null);
    setStatusMsg('');
    try {
      const targetDev = pairedDevices.find((d) => d.id === targetDeviceId);
      const pkgLabel = label.trim() || (items.length === 1 ? items[0].name : `${items.length} items`);

      if (effectiveMode === 'encrypted_hold') {
        const relayBase = (defaultRelayUrl || DEFAULT_HOLD_API).replace(/\/$/, '');
        const fileItems = items.filter((i) => i.kind === 'file' && i.fileObj);
        const encBlobs: Array<{ item: DraftItem; blobId: string; dek: Uint8Array; encBlob: Blob }> = [];

        setUploadPct(5);
        setStatusMsg('Encrypting on this device…');
        for (let idx = 0; idx < fileItems.length; idx += 1) {
          const it = fileItems[idx];
          const dek = generateHoldKey();
          const blobId = `b${idx}_${Date.now()}`;
          const encBlob = await encryptHoldFileToBlob(dek, it.fileObj!, undefined, undefined, (done, total) => {
            const base = Math.round((idx / Math.max(1, fileItems.length)) * 42);
            const part = Math.round(((done / Math.max(1, total)) * 42) / Math.max(1, fileItems.length));
            setUploadPct(Math.min(46, Math.max(5, base + part)));
          });
          if (encBlob.size !== encryptedHoldSize(it.fileObj!.size)) {
            throw new Error('Encrypted file size check failed.');
          }
          encBlobs.push({ item: it, blobId, dek, encBlob });
        }

        const manifestKey = generateHoldKey();
        const manifestItems = items.map((it) => {
          const found = encBlobs.find((e) => e.item.id === it.id);
          return {
            id: it.id,
            kind: it.kind,
            name: it.name,
            relPath: it.relPath,
            sizeBytes: it.sizeBytes,
            mime: it.mime,
            blobId: found?.blobId,
            fileDekB64: found && releasePolicy === 'auto_deliver' ? bytesToBase64(found.dek) : undefined,
            text: it.text,
            url: it.url,
          };
        });
        const sealedManifest = sealHoldManifest(manifestKey, {
          version: 1,
          label: pkgLabel,
          senderName,
          createdUnix: Math.floor(Date.now() / 1000),
          burnAfterRead,
          items: manifestItems,
        });

        setStatusMsg('Creating private link…');
        setUploadPct(50);
        const createRes = await fetch(`${relayBase}/relay/hold/create`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            mode: releasePolicy === 'auto_deliver' ? 'handsoff' : 'approval',
            burnAfterRead,
            maxDownloads: burnAfterRead ? 1 : 3,
            ttlSeconds: 86400,
            senderDeviceName: senderName,
            encryptedManifestB64: releasePolicy === 'auto_deliver' ? sealedManifest : '',
            blobs: encBlobs.map((e) => ({ blobId: e.blobId, encryptedSizeBytes: e.encBlob.size })),
          }),
        });
        const createData = await createRes.json().catch(() => ({}));
        if (!createRes.ok || !createData.ok) {
          throw new Error(createData.error || `Could not create private link (${createRes.status}).`);
        }

        for (let idx = 0; idx < encBlobs.length; idx += 1) {
          const e = encBlobs[idx];
          const up = (createData.uploads || []).find((u: { blobId: string }) => u.blobId === e.blobId);
          if (!up?.putUrl) throw new Error('Missing upload slot.');
          setStatusMsg(`Uploading ${idx + 1} of ${encBlobs.length}…`);
          const putRes = await fetch(up.putUrl, {
            method: 'PUT',
            headers: { 'Content-Type': 'application/octet-stream' },
            body: e.encBlob,
          });
          if (!putRes.ok) throw new Error(`Encrypted upload failed (${putRes.status}).`);
          setUploadPct(50 + Math.round(((idx + 1) / Math.max(1, encBlobs.length)) * 42));
        }

        setStatusMsg('Finalizing link…');
        const compRes = await fetch(`${relayBase}/relay/hold/${encodeURIComponent(createData.code)}/complete`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json', 'X-Delete-Token': createData.deleteToken },
          body: JSON.stringify({
            encryptedManifestB64: releasePolicy === 'auto_deliver' ? sealedManifest : '',
          }),
        });
        const compData = await compRes.json().catch(() => ({}));
        if (!compRes.ok || compData.ok === false) {
          throw new Error(compData.error || `Could not finalize link (${compRes.status}).`);
        }
        setUploadPct(100);

        const { data: res } = await api.createOutbox({
          label: pkgLabel,
          targetKind,
          targetDeviceId: targetKind === 'paired_device' ? targetDeviceId : undefined,
          targetDeviceName: targetKind === 'paired_device' ? targetDev?.name : undefined,
          storageMode: 'encrypted_hold',
          releasePolicy,
          burnAfterRead,
          holdCode: createData.code,
          holdDeleteToken: createData.deleteToken,
          relayBaseUrl: relayBase,
          expiresUnix: createData.expiresUnix,
          manifestKeyB64Url: releasePolicy === 'auto_deliver' ? toBase64Url(manifestKey) : undefined,
          items: items.map((it) => {
            const found = encBlobs.find((e) => e.item.id === it.id);
            return {
              id: it.id,
              kind: it.kind,
              name: it.name,
              relPath: it.relPath,
              sizeBytes: it.sizeBytes,
              mime: it.mime,
              text: it.text,
              url: it.url,
              blobId: found?.blobId,
              fileDekB64: found ? bytesToBase64(found.dek) : undefined,
            };
          }),
        });
        if (!res?.ok || !res.package) throw new Error(res?.error || 'Could not save share link.');
        onCreated(res.package);
      } else {
        const { data: res } = await api.createOutbox({
          label: pkgLabel,
          targetKind,
          targetDeviceId: targetKind === 'paired_device' ? targetDeviceId : undefined,
          targetDeviceName: targetKind === 'paired_device' ? targetDev?.name : undefined,
          storageMode: 'local',
          releasePolicy,
          burnAfterRead,
          items: items.map((it) => ({
            id: it.id,
            kind: it.kind,
            name: it.name,
            relPath: it.relPath,
            sourcePath: it.sourcePath,
            sizeBytes: it.sizeBytes,
            mime: it.mime,
            text: it.text,
            url: it.url,
          })),
        });
        if (!res?.ok || !res.package) throw new Error(res?.error || 'Could not save to Waiting.');
        onCreated(res.package);
      }

      androidStageIdRef.current = `stg_${Date.now()}`;
      setItems([]);
      setLabel('');
      setNoteDraft('');
      setUrlDraft('');
      setBurnAfterRead(false);
      onClose();
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Could not create link.', 'error');
    } finally {
      setBusy(false);
      setUploadPct(null);
      setStatusMsg('');
    }
  };

  return (
    <NativeDialog open={open} onClose={() => !busy && onClose()} title="Send Offline">
      <input ref={fileInputRef} type="file" multiple hidden onChange={(e) => onPickedBrowserFiles(e.target.files)} />
      <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
        <div className="outbox-segmented" role="tablist" aria-label="Recipient type">
          <button
            type="button"
            role="tab"
            aria-selected={targetKind === 'first_time_pickup'}
            className={`outbox-seg-btn ${targetKind === 'first_time_pickup' ? 'active' : ''}`}
            onClick={() => setTargetKind('first_time_pickup')}
          >
            <Link2 size={14} /> Someone new
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={targetKind === 'paired_device'}
            className={`outbox-seg-btn ${targetKind === 'paired_device' ? 'active' : ''}`}
            disabled={pairedDevices.length === 0}
            onClick={() => {
              setTargetKind('paired_device');
              setStorageMode('local');
              setReleasePolicy('ask_approval');
            }}
          >
            Paired device
          </button>
        </div>

        {targetKind === 'paired_device' && pairedDevices.length > 0 && (
          <select
            className="text-input"
            value={targetDeviceId}
            onChange={(e) => setTargetDeviceId(e.target.value)}
          >
            {pairedDevices.map((d) => (
              <option key={d.id} value={d.id}>
                {d.name} ({d.online ? 'online' : 'offline'})
              </option>
            ))}
          </select>
        )}

        <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
          <div className="outbox-section-head">How should it be delivered?</div>
          <button
            type="button"
            className={`mode-option-card ${storageMode === 'encrypted_hold' ? 'selected' : ''} ${overHoldCap || hasFolder ? 'disabled' : ''}`}
            disabled={overHoldCap || hasFolder}
            onClick={() => setStorageMode('encrypted_hold')}
          >
            <span className="mode-option-icon"><Lock size={16} /></span>
            <div style={{ minWidth: 0, flex: 1 }}>
              <div style={{ fontWeight: 700, fontSize: '0.86rem', color: 'var(--text-primary)' }}>
                24h private link
              </div>
              <div style={{ fontSize: '0.76rem', color: 'var(--text-secondary)', marginTop: 2, lineHeight: 1.35 }}>
                {overHoldCap
                  ? 'Over 50 MB limit — use "Send when online" instead.'
                  : hasFolder
                  ? 'Folders stay on your device — pick files for a 24h link.'
                  : hasNativeOnlyFiles
                  ? 'Re-pick files below to encrypt into a 24h link.'
                  : 'Works even while you are offline · Up to 50 MB · Auto-deletes.'}
              </div>
            </div>
          </button>

          <button
            type="button"
            className={`mode-option-card ${storageMode === 'local' ? 'selected' : ''}`}
            onClick={() => setStorageMode('local')}
          >
            <span className="mode-option-icon"><Clock size={16} /></span>
            <div style={{ minWidth: 0, flex: 1 }}>
              <div style={{ fontWeight: 700, fontSize: '0.86rem', color: 'var(--text-primary)' }}>
                Send when online
              </div>
              <div style={{ fontSize: '0.76rem', color: 'var(--text-secondary)', marginTop: 2, lineHeight: 1.35 }}>
                Stays on your device · No size limit · Sends once both sides connect.
              </div>
            </div>
          </button>
        </div>

        <input
          className="text-input"
          placeholder="Optional title (e.g. Project Handover)"
          value={label}
          disabled={busy}
          onChange={(e) => setLabel(e.target.value)}
        />

        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8 }}>
          <button type="button" className="btn" disabled={busy} onClick={() => void addFiles()}>
            <FileIcon size={14} /> Add Files
          </button>
          {storageMode === 'local' && (isTauriDesktop() || isAndroidApp()) && (
            <button type="button" className="btn" disabled={busy} onClick={() => void addFolder()}>
              <FolderOpen size={14} /> Add Folder
            </button>
          )}
        </div>

        <div style={{ display: 'grid', gridTemplateColumns: '1fr auto', gap: 6 }}>
          <input
            className="text-input"
            placeholder="Add a note or message…"
            value={noteDraft}
            disabled={busy}
            onChange={(e) => setNoteDraft(e.target.value)}
          />
          <button type="button" className="btn" disabled={busy || !noteDraft.trim()} onClick={addNote}>
            <StickyNote size={14} /> Add
          </button>
        </div>

        <div style={{ display: 'grid', gridTemplateColumns: '1fr auto', gap: 6 }}>
          <input
            className="text-input"
            placeholder="Add a web link (https://…)"
            value={urlDraft}
            disabled={busy}
            onChange={(e) => setUrlDraft(e.target.value)}
          />
          <button type="button" className="btn" disabled={busy || !urlDraft.trim()} onClick={addLink}>
            <Plus size={14} /> Add
          </button>
        </div>

        {items.length > 0 && (
          <div className="outbox-item-list">
            {items.map((it) => (
              <div key={it.id} className="outbox-item-row">
                <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', fontWeight: 600 }}>
                  {it.name}
                  {it.sizeBytes > 0 ? (
                    <span style={{ color: 'var(--text-muted)', fontWeight: 500 }}> · {formatBytes(it.sizeBytes)}</span>
                  ) : null}
                </span>
                <button
                  type="button"
                  className="icon-btn"
                  style={{ width: 24, height: 24 }}
                  aria-label={`Remove ${it.name}`}
                  disabled={busy}
                  onClick={() => setItems((prev) => prev.filter((x) => x.id !== it.id))}
                >
                  <X size={13} />
                </button>
              </div>
            ))}
          </div>
        )}

        <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
          <div className="perm-row">
            <div>
              <div style={{ fontWeight: 700, fontSize: '0.84rem' }}>Ask me before sending</div>
              <div style={{ fontSize: '0.74rem', color: 'var(--text-secondary)' }}>
                {releasePolicy === 'ask_approval'
                  ? 'You choose which items to release when they connect'
                  : storageMode === 'encrypted_hold'
                  ? 'Anyone with the link can download right away'
                  : 'Delivers automatically as soon as they come online'}
              </div>
            </div>
            <button
              type="button"
              role="switch"
              className="toggle-switch"
              aria-checked={releasePolicy === 'ask_approval'}
              aria-label="Ask me before sending"
              disabled={busy}
              onClick={() => setReleasePolicy((p) => (p === 'ask_approval' ? 'auto_deliver' : 'ask_approval'))}
            />
          </div>

          <div className="perm-row">
            <div>
              <div style={{ fontWeight: 700, fontSize: '0.84rem', display: 'inline-flex', alignItems: 'center', gap: 5 }}>
                <Flame size={13} color={burnAfterRead ? 'var(--warn-text)' : 'var(--text-muted)'} />
                One-time download
              </div>
              <div style={{ fontSize: '0.74rem', color: 'var(--text-secondary)' }}>
                Deletes automatically after the first download
              </div>
            </div>
            <button
              type="button"
              role="switch"
              className="toggle-switch"
              aria-checked={burnAfterRead}
              aria-label="One-time download"
              disabled={busy}
              onClick={() => setBurnAfterRead((v) => !v)}
            />
          </div>
        </div>

        {uploadPct !== null && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            <div style={{ display: 'flex', justifyContent: 'space-between', fontSize: '0.78rem', fontWeight: 650 }}>
              <span>{statusMsg || 'Encrypting…'}</span>
              <span className="mono">{uploadPct}%</span>
            </div>
            <div className="progress-track">
              <div className="progress-fill" style={{ width: `${uploadPct}%` }} />
            </div>
          </div>
        )}

        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, paddingTop: 2 }}>
          <button type="button" className="btn" onClick={onClose} disabled={busy}>
            Cancel
          </button>
          <button
            type="button"
            className="btn primary"
            onClick={() => void handleCreate()}
            disabled={busy || items.length === 0}
          >
            <Link2 size={14} />
            {busy ? 'Saving…' : targetKind === 'first_time_pickup' ? 'Create Link' : 'Save to Waiting'}
          </button>
        </div>
      </div>
    </NativeDialog>
  );
}
