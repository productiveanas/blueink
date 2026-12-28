import { useRef, useState } from 'react';
import { Clock, File as FileIcon, Flame, FolderOpen, Link2, Lock, Plus, StickyNote, X } from 'lucide-react';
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
  const [storageMode, setStorageMode] = useState<'local' | 'encrypted_hold'>('local');
  const [releasePolicy, setReleasePolicy] = useState<'ask_approval' | 'auto_deliver'>('ask_approval');
  const [burnAfterRead, setBurnAfterRead] = useState(false);
  const [items, setItems] = useState<DraftItem[]>([]);
  const [noteDraft, setNoteDraft] = useState('');
  const [urlDraft, setUrlDraft] = useState('');
  const [busy, setBusy] = useState(false);
  const [uploadPct, setUploadPct] = useState<number | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const totalBytes = items.reduce((s, it) => s + (it.sizeBytes || 0), 0);
  const overHoldCap = totalBytes > MAX_HOLD_BYTES;
  const hasFolder = items.some((i) => i.kind === 'folder');
  const canUseHold = !overHoldCap && !hasFolder && items.every((i) => i.kind !== 'file' || Boolean(i.fileObj));

  const addFiles = async () => {
    if (isTauriDesktop() && storageMode === 'local') {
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
    fileInputRef.current?.click();
  };

  const addFolder = async () => {
    if (isTauriDesktop()) {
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
    onToast('Select files for 24h encrypted hold, or use Desktop for full folders.', 'info');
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
      { id: `nt_${Date.now()}`, kind: 'text', name: t.slice(0, 32) + (t.length > 32 ? '…' : ''), relPath: '', sizeBytes: t.length, text: t },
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
      onToast('24h encrypted hold requires picked files under 50 MB. Switching to Wait on my device.', 'info');
    }
    setBusy(true);
    setUploadPct(null);
    try {
      const targetDev = pairedDevices.find((d) => d.id === targetDeviceId);
      const pkgLabel = label.trim() || (items.length === 1 ? items[0].name : `${items.length} queued items`);

      if (effectiveMode === 'encrypted_hold') {
        const relayBase = (defaultRelayUrl || DEFAULT_HOLD_API).replace(/\/$/, '');
        const fileItems = items.filter((i) => i.kind === 'file' && i.fileObj);
        const encBlobs: Array<{ item: DraftItem; blobId: string; dek: Uint8Array; encBlob: Blob }> = [];

        setUploadPct(5);
        for (let idx = 0; idx < fileItems.length; idx += 1) {
          const it = fileItems[idx];
          const dek = generateHoldKey();
          const blobId = `b${idx}_${Date.now()}`;
          const encBlob = await encryptHoldFileToBlob(dek, it.fileObj!, undefined, undefined, (done, total) => {
            const base = Math.round((idx / Math.max(1, fileItems.length)) * 45);
            const part = Math.round(((done / Math.max(1, total)) * 45) / Math.max(1, fileItems.length));
            setUploadPct(Math.min(50, base + part));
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
          throw new Error(createData.error || 'Could not start encrypted hold.');
        }

        for (let idx = 0; idx < encBlobs.length; idx += 1) {
          const e = encBlobs[idx];
          const up = (createData.uploads || []).find((u: { blobId: string }) => u.blobId === e.blobId);
          if (!up?.putUrl) throw new Error('Missing upload URL.');
          const putRes = await fetch(up.putUrl, {
            method: 'PUT',
            headers: { 'Content-Type': 'application/octet-stream' },
            body: e.encBlob,
          });
          if (!putRes.ok) throw new Error(`Upload failed (${putRes.status}).`);
          setUploadPct(50 + Math.round(((idx + 1) / Math.max(1, encBlobs.length)) * 45));
        }

        await fetch(`${relayBase}/relay/hold/${encodeURIComponent(createData.code)}/complete`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json', 'X-Delete-Token': createData.deleteToken },
          body: JSON.stringify({
            encryptedManifestB64: releasePolicy === 'auto_deliver' ? sealedManifest : '',
          }),
        });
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
        if (!res?.ok || !res.package) throw new Error(res?.error || 'Could not save pickup link.');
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
        if (!res?.ok || !res.package) throw new Error(res?.error || 'Could not queue package.');
        onCreated(res.package);
      }

      setItems([]);
      setLabel('');
      setNoteDraft('');
      setUrlDraft('');
      setBurnAfterRead(false);
      onClose();
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Could not queue items.', 'error');
    } finally {
      setBusy(false);
      setUploadPct(null);
    }
  };

  return (
    <NativeDialog open={open} onClose={onClose} title="Send Later / Pickup Link">
      <input ref={fileInputRef} type="file" multiple hidden onChange={(e) => onPickedBrowserFiles(e.target.files)} />
      <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
        <input
          className="bi-input"
          placeholder="Optional label (e.g. Client Handover)"
          value={label}
          onChange={(e) => setLabel(e.target.value)}
        />

        <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 8 }}>
          <button
            type="button"
            className={`bi-btn ${targetKind === 'first_time_pickup' ? 'bi-btn-primary' : ''}`}
            onClick={() => setTargetKind('first_time_pickup')}
          >
            <Link2 size={14} /> Someone new
          </button>
          <button
            type="button"
            className={`bi-btn ${targetKind === 'paired_device' ? 'bi-btn-primary' : ''}`}
            disabled={pairedDevices.length === 0}
            onClick={() => setTargetKind('paired_device')}
          >
            Paired device
          </button>
        </div>

        {targetKind === 'paired_device' && pairedDevices.length > 0 && (
          <select
            className="bi-input"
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
          <div style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-muted)' }}>Where should it wait?</div>
          <label className="bi-card" style={{ padding: 10, display: 'flex', alignItems: 'center', gap: 10, cursor: 'pointer' }}>
            <input type="radio" checked={storageMode === 'local'} onChange={() => setStorageMode('local')} />
            <Clock size={16} />
            <div style={{ fontSize: 12.5 }}>
              <strong>Wait on my device · Unlimited</strong>
              <div style={{ color: 'var(--text-muted)' }}>Free forever, zero cloud copy. Sends when both devices are online.</div>
            </div>
          </label>
          <label className="bi-card" style={{ padding: 10, display: 'flex', alignItems: 'center', gap: 10, cursor: overHoldCap || hasFolder ? 'not-allowed' : 'pointer', opacity: overHoldCap || hasFolder ? 0.55 : 1 }}>
            <input
              type="radio"
              disabled={overHoldCap || hasFolder}
              checked={storageMode === 'encrypted_hold'}
              onChange={() => setStorageMode('encrypted_hold')}
            />
            <Lock size={16} />
            <div style={{ fontSize: 12.5 }}>
              <strong>Ready while I&apos;m offline · 24h encrypted hold</strong>
              <div style={{ color: 'var(--text-muted)' }}>
                {overHoldCap
                  ? 'Over 50 MB limit — use Wait on my device.'
                  : hasFolder
                  ? 'Folders wait on your device (select files for 24h hold).'
                  : !canUseHold && items.some((i) => i.kind === 'file')
                  ? 'Re-pick files below to encrypt them for 24h hold.'
                  : 'Encrypted before upload, up to 50 MB, auto-deletes after pickup.'}
              </div>
            </div>
          </label>
        </div>

        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8 }}>
          <button type="button" className="bi-btn" onClick={addFiles}>
            <FileIcon size={14} /> Add files
          </button>
          {isTauriDesktop() && !isAndroidApp() && storageMode === 'local' && (
            <button type="button" className="bi-btn" onClick={addFolder}>
              <FolderOpen size={14} /> Add folder
            </button>
          )}
        </div>

        <div style={{ display: 'grid', gridTemplateColumns: '1fr auto', gap: 6 }}>
          <input
            className="bi-input"
            placeholder="Add a note or secret…"
            value={noteDraft}
            onChange={(e) => setNoteDraft(e.target.value)}
          />
          <button type="button" className="bi-btn" onClick={addNote}>
            <StickyNote size={14} /> Add
          </button>
        </div>
        <div style={{ display: 'grid', gridTemplateColumns: '1fr auto', gap: 6 }}>
          <input
            className="bi-input"
            placeholder="Add a link (https://…)"
            value={urlDraft}
            onChange={(e) => setUrlDraft(e.target.value)}
          />
          <button type="button" className="bi-btn" onClick={addLink}>
            <Plus size={14} /> Add
          </button>
        </div>

        {items.length > 0 && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6, maxHeight: 150, overflowY: 'auto' }}>
            {items.map((it) => (
              <div
                key={it.id}
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'space-between',
                  padding: '6px 10px',
                  borderRadius: 8,
                  border: '1px solid var(--border)',
                  fontSize: 12.5,
                }}
              >
                <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                  {it.name} {it.sizeBytes > 0 ? `· ${formatBytes(it.sizeBytes)}` : ''}
                </span>
                <button
                  type="button"
                  style={{ background: 'none', border: 'none', color: 'var(--text-muted)', cursor: 'pointer' }}
                  onClick={() => setItems((prev) => prev.filter((x) => x.id !== it.id))}
                >
                  <X size={14} />
                </button>
              </div>
            ))}
          </div>
        )}

        <div style={{ display: 'flex', flexDirection: 'column', gap: 6, fontSize: 12.5 }}>
          <label style={{ display: 'flex', alignItems: 'center', gap: 8, cursor: 'pointer' }}>
            <input
              type="radio"
              checked={releasePolicy === 'ask_approval'}
              onChange={() => setReleasePolicy('ask_approval')}
            />
            Ask me to approve &amp; choose items before sending (recommended)
          </label>
          <label style={{ display: 'flex', alignItems: 'center', gap: 8, cursor: 'pointer' }}>
            <input
              type="radio"
              checked={releasePolicy === 'auto_deliver'}
              onChange={() => setReleasePolicy('auto_deliver')}
            />
            {storageMode === 'encrypted_hold'
              ? 'Hands-off pickup link (recipient can pull while I sleep)'
              : 'Deliver automatically when recipient comes online'}
          </label>
          <label style={{ display: 'flex', alignItems: 'center', gap: 8, cursor: 'pointer', marginTop: 4 }}>
            <input
              type="checkbox"
              checked={burnAfterRead}
              onChange={(e) => setBurnAfterRead(e.target.checked)}
            />
            <Flame size={13} /> Burn after read (1 pickup only, delete immediately)
          </label>
        </div>

        {uploadPct !== null && (
          <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>
            Encrypting &amp; staging… {uploadPct}%
            <div style={{ height: 6, borderRadius: 99, background: 'var(--border)', marginTop: 4, overflow: 'hidden' }}>
              <div style={{ width: `${uploadPct}%`, height: '100%', background: '#2563eb' }} />
            </div>
          </div>
        )}

        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
          <button type="button" className="bi-btn" onClick={onClose} disabled={busy}>
            Cancel
          </button>
          <button type="button" className="bi-btn bi-btn-primary" onClick={handleCreate} disabled={busy || items.length === 0}>
            {busy ? 'Saving…' : targetKind === 'first_time_pickup' ? 'Create Pickup Link' : 'Queue in Outbox'}
          </button>
        </div>
      </div>
    </NativeDialog>
  );
}
