import { useState } from 'react';
import { FolderSync, Plus, RefreshCw, Trash2 } from 'lucide-react';
import { api, isTauriDesktop, pickNativeFolder } from '../api';
import type { SyncRule } from '../types';

interface AutoSyncPanelProps {
  rules: SyncRule[];
  onChanged: () => void;
  onToast: (msg: string) => void;
}

export function AutoSyncPanel({ rules, onChanged, onToast }: AutoSyncPanelProps) {
  const [adding, setAdding] = useState(false);
  const [localPath, setLocalPath] = useState('');
  const [peerUrl, setPeerUrl] = useState('');
  const [name, setName] = useState('');
  const [runningId, setRunningId] = useState<string | null>(null);

  const handlePickFolder = async () => {
    const picked = await pickNativeFolder();
    if (picked) {
      setLocalPath(picked);
      if (!name) {
        const parts = picked.replace(/\\/g, '/').split('/').filter(Boolean);
        setName(parts[parts.length - 1] || '');
      }
    }
  };

  const handleCreate = async (e: React.FormEvent) => {
    e.preventDefault();
    const r = await api.createSyncRule({
      name: name.trim() || undefined,
      localPath: localPath.trim(),
      peerLanUrl: peerUrl.trim(),
      direction: 'push',
      intervalSecs: 15,
    });
    if (!r.data.ok) {
      onToast(r.data.error || 'Could not create sync rule');
      return;
    }
    setLocalPath('');
    setPeerUrl('');
    setName('');
    setAdding(false);
    onChanged();
    onToast('Auto-sync folder enabled');
  };

  return (
    <div className="panel-card" style={{ marginTop: 16, display: 'flex', flexDirection: 'column', gap: 10 }}>
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
        <div>
          <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontWeight: 750, fontSize: '0.92rem' }}>
            <FolderSync size={16} color="var(--accent-text)" /> Live Auto-Sync Folders (BLAKE3 Delta)
          </div>
          <div style={{ fontSize: '0.76rem', color: 'var(--text-secondary)' }}>
            Watches folders and pushes only changed files over direct LAN with conflict-copy protection.
          </div>
        </div>
        <button type="button" className="btn sm" onClick={() => setAdding((v) => !v)}>
          <Plus size={13} /> {adding ? 'Cancel' : 'Add Rule'}
        </button>
      </div>

      {adding && (
        <form onSubmit={handleCreate} style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
          <div style={{ display: 'flex', gap: 6 }}>
            <input className="text-input" placeholder="Local folder path" value={localPath} onChange={(e) => setLocalPath(e.target.value)} style={{ flex: 1 }} required />
            {isTauriDesktop() && (
              <button type="button" className="btn sm" onClick={handlePickFolder}>Browse…</button>
            )}
          </div>
          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
            <input className="text-input" placeholder="Sync name (optional)" value={name} onChange={(e) => setName(e.target.value)} style={{ flex: 1, minWidth: 140 }} />
            <input className="text-input mono" placeholder="http://192.168.1.40:4310" value={peerUrl} onChange={(e) => setPeerUrl(e.target.value)} style={{ flex: 1, minWidth: 200 }} required />
          </div>
          <button type="submit" className="btn sm primary" style={{ alignSelf: 'flex-start' }}>Enable Auto-Sync</button>
        </form>
      )}

      {rules.length === 0 ? (
        <div style={{ fontSize: '0.78rem', color: 'var(--text-muted)' }}>
          No auto-sync rules configured yet. Add a folder and peer LAN URL to keep files mirrored automatically.
        </div>
      ) : (
        rules.map((r) => (
          <div key={r.id} className="perm-row" style={{ gap: 8 }}>
            <div style={{ minWidth: 0, flex: 1 }}>
              <div style={{ fontWeight: 700, fontSize: '0.84rem' }}>{r.name}</div>
              <div className="mono" style={{ fontSize: '0.7rem', color: 'var(--text-secondary)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                {r.localPath} → {r.peerLanUrl}
              </div>
              <div style={{ fontSize: '0.71rem', color: 'var(--text-muted)' }}>
                {r.lastStatus || 'Waiting'} · {r.filesSynced} synced
              </div>
            </div>
            <button
              type="button"
              className="btn sm"
              disabled={runningId === r.id}
              onClick={async () => {
                setRunningId(r.id);
                try {
                  const res = await api.runSyncRule(r.id);
                  onToast(res.data.ok ? `Synced ${res.data.filesSynced ?? 0} file(s)` : res.data.error || 'Sync failed');
                  onChanged();
                } finally {
                  setRunningId(null);
                }
              }}
            >
              <RefreshCw size={13} /> Sync Now
            </button>
            <button
              type="button"
              className="icon-btn"
              aria-label={`Remove ${r.name}`}
              onClick={async () => {
                await api.deleteSyncRule(r.id);
                onChanged();
                onToast('Sync rule removed');
              }}
            >
              <Trash2 size={13} />
            </button>
          </div>
        ))
      )}
    </div>
  );
}
