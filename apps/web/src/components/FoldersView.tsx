import { useState } from 'react';
import { Check, Copy, FolderOpen, FolderPlus, Link2, Plus, Trash2 } from 'lucide-react';
import type { PairedDevice, SharedSpace, ShareLinkItem, SpacePermission } from '../types';
import { ModernSelect } from './ModernSelect';
import { NativeDialog } from './NativeDialog';
import { safeCopyText } from '../utils/safeBrowser';

interface FoldersViewProps {
  spaces: SharedSpace[];
  devices: PairedDevice[];
  shareLinks?: ShareLinkItem[];
  onAddFolder: () => void;
  onUpdatePerm: (spaceId: string, permission: SpacePermission) => void;
  onRemoveFolder: (space: SharedSpace) => void;
  onToggleDeviceFolder: (device: PairedDevice, spaceId: string) => void;
  onCreateShareLink?: (payload: { spaceId: string; relPath: string; permission: SpacePermission; pin?: string; expiresIn?: string }) => Promise<void>;
  onDeleteShareLink?: (code: string) => Promise<void>;
}

const PERM_OPTIONS: { value: SpacePermission; label: string; description: string }[] = [
  { value: 'view_only', label: 'View only', description: 'Preview files without downloading' },
  { value: 'read_download', label: 'View & download', description: 'Allow saving files and folders' },
  { value: 'drop_two_way', label: 'Allow uploads', description: 'Devices can also add files to this folder' },
];

const EXPIRY_OPTIONS: { value: string; label: string; description: string }[] = [
  { value: '1h', label: '1 hour', description: 'Link expires automatically after 1 hour' },
  { value: '24h', label: '24 hours', description: 'Link expires automatically tomorrow' },
  { value: '7d', label: '7 days', description: 'Link stays active for one week' },
  { value: 'never', label: 'No expiry', description: 'Active until you revoke it' },
];

export function FoldersView({
  spaces,
  devices,
  shareLinks = [],
  onAddFolder,
  onUpdatePerm,
  onRemoveFolder,
  onToggleDeviceFolder,
  onCreateShareLink,
  onDeleteShareLink,
}: FoldersViewProps) {
  const [linkTarget, setLinkTarget] = useState<SharedSpace | null>(null);
  const [linkPerm, setLinkPerm] = useState<SpacePermission>('read_download');
  const [linkExpiry, setLinkExpiry] = useState('24h');
  const [linkPin, setLinkPin] = useState('');
  const [creating, setCreating] = useState(false);
  const [copiedCode, setCopiedCode] = useState<string | null>(null);

  const handleCreateSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!linkTarget || !onCreateShareLink) return;
    setCreating(true);
    try {
      await onCreateShareLink({
        spaceId: linkTarget.id,
        relPath: '',
        permission: linkPerm,
        pin: linkPin.trim() || undefined,
        expiresIn: linkExpiry === 'never' ? undefined : linkExpiry,
      });
      setLinkTarget(null);
      setLinkPin('');
    } finally {
      setCreating(false);
    }
  };

  if (spaces.length === 0) {
    return (
      <div className="empty-state">
        <div className="empty-icon-ring">
          <FolderOpen size={28} color="var(--accent-text)" />
        </div>
        <h3>No folders are shared</h3>
        <p>
          Nothing on this computer is visible to paired devices unless you pick a folder to share here.
        </p>
        <button type="button" className="btn primary lg" onClick={onAddFolder}>
          <Plus size={16} /> Share a Folder
        </button>
      </div>
    );
  }

  return (
    <div className="devices-stack">
      <div className="section-bar">
        <div>
          <h2 className="section-title">Shared Folders</h2>
          <p className="section-sub">Choose which folders each paired device or private link can access</p>
        </div>
        <button type="button" className="btn primary" onClick={onAddFolder}>
          <FolderPlus size={15} /> Share a Folder
        </button>
      </div>

      <div className="folders-grid">
        {spaces.map((sp) => {
          const spLinks = shareLinks.filter((l) => l.spaceId === sp.id);
          return (
            <div key={sp.id} className="folder-card">
              <div className="folder-card-head">
                <div style={{ display: 'flex', alignItems: 'center', gap: 10, minWidth: 0 }}>
                  <div className="folder-icon-box">
                    <FolderOpen size={19} color="var(--accent-text)" />
                  </div>
                  <div style={{ minWidth: 0 }}>
                    <div className="folder-name">{sp.name}</div>
                    <div className="folder-path">{sp.root_path}</div>
                  </div>
                </div>
                <div style={{ display: 'flex', alignItems: 'center', gap: 4, flexShrink: 0 }}>
                  {onCreateShareLink && (
                    <button
                      type="button"
                      className="btn sm"
                      title="Create private link"
                      onClick={() => {
                        setLinkPerm(sp.permission);
                        setLinkExpiry('24h');
                        setLinkPin('');
                        setLinkTarget(sp);
                      }}
                    >
                      <Link2 size={13} /> Link
                    </button>
                  )}
                  <button
                    type="button"
                    className="btn danger-ghost"
                    title="Stop sharing folder"
                    aria-label={`Stop sharing ${sp.name}`}
                    onClick={() => onRemoveFolder(sp)}
                  >
                    <Trash2 size={14} />
                  </button>
                </div>
              </div>

              <div className="folder-perm-row">
                <ModernSelect<SpacePermission>
                  label="Access level"
                  value={sp.permission}
                  options={PERM_OPTIONS}
                  compact
                  onChange={(val) => onUpdatePerm(sp.id, val)}
                />
              </div>

              {devices.length > 0 && (
                <div className="folder-devices-block">
                  <div className="folder-devices-title">Visible to</div>
                  <div className="folder-device-chips">
                    {devices.map((dev) => {
                      const checked = dev.allowedFolderIds.includes(sp.id);
                      return (
                        <button
                          key={dev.id}
                          type="button"
                          className={`chip-toggle ${checked ? 'active' : ''}`}
                          aria-pressed={checked}
                          onClick={() => onToggleDeviceFolder(dev, sp.id)}
                        >
                          {dev.name}
                        </button>
                      );
                    })}
                  </div>
                </div>
              )}

              {spLinks.length > 0 && (
                <div className="folder-devices-block">
                  <div className="folder-devices-title">Private links ({spLinks.length})</div>
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                    {spLinks.map((lnk) => (
                      <div
                        key={lnk.code}
                        style={{
                          display: 'flex',
                          alignItems: 'center',
                          justifyContent: 'space-between',
                          gap: 8,
                          padding: '7px 10px',
                          borderRadius: 9,
                          border: '1px solid var(--border-subtle)',
                          background: 'var(--bg-canvas)',
                          fontSize: '0.75rem',
                        }}
                      >
                        <div style={{ minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                          <span style={{ fontFamily: "'JetBrains Mono', ui-monospace, monospace", fontWeight: 600 }}>
                            /s/{lnk.code}
                          </span>
                          <span style={{ color: 'var(--text-muted)', marginLeft: 6 }}>
                            {lnk.hasPin ? 'PIN' : 'Open'} · {lnk.permission === 'drop_two_way' ? 'Upload' : lnk.permission === 'view_only' ? 'View' : 'Download'}
                          </span>
                        </div>
                        <div style={{ display: 'flex', alignItems: 'center', gap: 4, flexShrink: 0 }}>
                          <button
                            type="button"
                            className="btn sm"
                            onClick={async () => {
                              const ok = await safeCopyText(lnk.url || lnk.ipUrl);
                              if (ok) {
                                setCopiedCode(lnk.code);
                                setTimeout(() => setCopiedCode((c) => (c === lnk.code ? null : c)), 1500);
                              }
                            }}
                          >
                            {copiedCode === lnk.code ? <Check size={12} /> : <Copy size={12} />}
                          </button>
                          {onDeleteShareLink && (
                            <button
                              type="button"
                              className="btn sm danger-ghost"
                              aria-label={`Revoke link ${lnk.code}`}
                              onClick={() => onDeleteShareLink(lnk.code)}
                            >
                              <Trash2 size={12} />
                            </button>
                          )}
                        </div>
                      </div>
                    ))}
                  </div>
                </div>
              )}
            </div>
          );
        })}
      </div>

      <NativeDialog
        open={Boolean(linkTarget)}
        title={linkTarget ? `Create Private Link — ${linkTarget.name}` : 'Create Private Link'}
        onClose={() => setLinkTarget(null)}
      >
        <form onSubmit={handleCreateSubmit} style={{ display: 'flex', flexDirection: 'column', gap: 13 }}>
          <ModernSelect<SpacePermission>
            label="Access level"
            value={linkPerm}
            options={PERM_OPTIONS}
            onChange={setLinkPerm}
          />
          <ModernSelect
            label="Expires after"
            value={linkExpiry}
            options={EXPIRY_OPTIONS}
            onChange={setLinkExpiry}
          />
          <div className="form-field">
            <label htmlFor="sl-pin">Optional PIN</label>
            <input
              id="sl-pin"
              className="text-input"
              placeholder="Leave blank for no PIN"
              value={linkPin}
              onChange={(e) => setLinkPin(e.target.value)}
            />
          </div>
          <button type="submit" className="btn primary" disabled={creating} style={{ height: 40 }}>
            {creating ? 'Creating…' : 'Create Private Link'}
          </button>
        </form>
      </NativeDialog>
    </div>
  );
}
