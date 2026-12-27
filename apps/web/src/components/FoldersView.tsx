import { useState } from 'react';
import { Check, Copy, FolderOpen, FolderPlus, Link2, Plus, Trash2 } from 'lucide-react';
import type { PairedDevice, SharedSpace, ShareLinkItem, SpacePermission, SyncRule } from '../types';
import { AutoSyncPanel } from './AutoSyncPanel';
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
  onCreateShareLink?: (payload: {
    spaceId: string;
    relPath: string;
    permission: SpacePermission;
    mode?: 'share' | 'drop_box';
    burnAfterRead?: boolean;
    maxUploadMb?: number;
    pin?: string;
    expiresIn?: string;
  }) => Promise<void>;
  onDeleteShareLink?: (code: string) => Promise<void>;
  syncRules?: SyncRule[];
  onRefreshSync?: () => void;
  onToast?: (msg: string) => void;
}

const PERM_OPTIONS: { value: SpacePermission; label: string; description: string }[] = [
  { value: 'view_only', label: 'View only', description: 'Preview files without downloading' },
  { value: 'read_download', label: 'View & download', description: 'Allow saving files and folders' },
  { value: 'drop_two_way', label: 'Allow uploads', description: 'Devices can also add files to this folder' },
];

const EXPIRY_OPTIONS: { value: string; label: string; description: string }[] = [
  { value: '5m', label: '5 minutes', description: 'Expires quickly for sensitive items' },
  { value: '1h', label: '1 hour', description: 'Link expires automatically after 1 hour' },
  { value: '24h', label: '24 hours', description: 'Link expires automatically tomorrow' },
  { value: '7d', label: '7 days', description: 'Link stays active for one week' },
  { value: 'never', label: 'No expiry', description: 'Active until you revoke it' },
];

const LINK_MODE_OPTIONS: { value: 'share' | 'drop_box'; label: string; description: string }[] = [
  { value: 'drop_box', label: 'Blind Drop Box (receive files)', description: 'Write-only cross-internet link — senders cannot view existing files' },
  { value: 'share', label: 'Share Link (browse / download)', description: 'View, download, or collaborate over local Wi-Fi' },
];

const DROP_CAP_OPTIONS: { value: string; label: string; description: string }[] = [
  { value: '100', label: '100 MB max', description: 'Best for documents and photos' },
  { value: '500', label: '500 MB max', description: 'Good for short videos or archives' },
  { value: '2048', label: '2 GB max', description: 'Large project handoffs' },
  { value: '0', label: 'No limit', description: 'Accept up to daemon upload limit' },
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
  syncRules = [],
  onRefreshSync,
  onToast,
}: FoldersViewProps) {
  const [linkTarget, setLinkTarget] = useState<SharedSpace | null>(null);
  const [linkMode, setLinkMode] = useState<'share' | 'drop_box'>('drop_box');
  const [linkPerm, setLinkPerm] = useState<SpacePermission>('read_download');
  const [linkExpiry, setLinkExpiry] = useState('24h');
  const [linkMaxMb, setLinkMaxMb] = useState('500');
  const [linkBurn, setLinkBurn] = useState(false);
  const [linkPin, setLinkPin] = useState('');
  const [creating, setCreating] = useState(false);
  const [copiedCode, setCopiedCode] = useState<string | null>(null);

  const handleCreateSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!linkTarget || !onCreateShareLink) return;
    setCreating(true);
    try {
      const capNum = Number(linkMaxMb) || 0;
      await onCreateShareLink({
        spaceId: linkTarget.id,
        relPath: '',
        permission: linkMode === 'drop_box' ? 'drop_two_way' : linkPerm,
        mode: linkMode,
        burnAfterRead: linkMode === 'share' ? linkBurn : false,
        maxUploadMb: linkMode === 'drop_box' && capNum > 0 ? capNum : undefined,
        pin: linkPin.trim() || undefined,
        expiresIn: linkMode === 'share' && linkBurn ? '5m' : linkExpiry === 'never' ? undefined : linkExpiry,
      });
      setLinkTarget(null);
      setLinkPin('');
      setLinkBurn(false);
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
                        setLinkMode('drop_box');
                        setLinkPerm(sp.permission);
                        setLinkExpiry('24h');
                        setLinkMaxMb('500');
                        setLinkBurn(false);
                        setLinkPin('');
                        setLinkTarget(sp);
                      }}
                    >
                      <Link2 size={13} /> Link / Drop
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
                            {lnk.mode === 'drop_box' ? `/drop/${lnk.code}` : `/s/${lnk.code}`}
                          </span>
                          <span style={{ color: 'var(--text-muted)', marginLeft: 6 }}>
                            {lnk.mode === 'drop_box' ? 'Drop Box · Write-only' : lnk.burnAfterRead ? 'Burn after read' : lnk.permission === 'drop_two_way' ? 'Upload' : lnk.permission === 'view_only' ? 'View' : 'Download'}
                            {lnk.hasPin ? ' · PIN' : ''}
                          </span>
                        </div>
                        <div style={{ display: 'flex', alignItems: 'center', gap: 4, flexShrink: 0 }}>
                          <button
                            type="button"
                            className="btn sm"
                            onClick={async () => {
                              const ok = await safeCopyText(lnk.dropUrl || lnk.url || lnk.ipUrl);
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
        title={linkTarget ? `Create Link or Drop Box — ${linkTarget.name}` : 'Create Link'}
        onClose={() => setLinkTarget(null)}
      >
        <form onSubmit={handleCreateSubmit} style={{ display: 'flex', flexDirection: 'column', gap: 13 }}>
          <ModernSelect<'share' | 'drop_box'>
            label="Link type"
            value={linkMode}
            options={LINK_MODE_OPTIONS}
            onChange={setLinkMode}
          />
          {linkMode === 'drop_box' ? (
            <ModernSelect
              label="Max total uploads"
              value={linkMaxMb}
              options={DROP_CAP_OPTIONS}
              onChange={setLinkMaxMb}
            />
          ) : (
            <>
              <ModernSelect<SpacePermission>
                label="Access level"
                value={linkPerm}
                options={PERM_OPTIONS}
                onChange={setLinkPerm}
              />
              <div className="perm-row" style={{ gap: 10 }}>
                <div>
                  <div style={{ fontWeight: 700, fontSize: '0.84rem' }}>Burn After Read (1 download · 5m)</div>
                  <div style={{ fontSize: '0.73rem', color: 'var(--text-secondary)' }}>Auto-revokes right after the first download</div>
                </div>
                <button
                  type="button"
                  role="switch"
                  className="toggle-switch"
                  aria-checked={linkBurn}
                  aria-label="Burn After Read"
                  onClick={() => setLinkBurn((v) => !v)}
                />
              </div>
            </>
          )}
          <ModernSelect
            label="Expires after"
            value={linkMode === 'share' && linkBurn ? '5m' : linkExpiry}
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
            {creating ? 'Creating…' : linkMode === 'drop_box' ? 'Create Blind Drop Box' : 'Create Private Link'}
          </button>
        </form>
      </NativeDialog>

      <AutoSyncPanel
        rules={syncRules}
        onChanged={() => onRefreshSync?.()}
        onToast={(msg) => onToast?.(msg)}
      />
    </div>
  );
}
