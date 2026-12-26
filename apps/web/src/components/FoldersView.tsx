import { FolderOpen, FolderPlus, Plus, Trash2 } from 'lucide-react';
import type { PairedDevice, SharedSpace, SpacePermission } from '../types';
import { ModernSelect } from './ModernSelect';

interface FoldersViewProps {
  spaces: SharedSpace[];
  devices: PairedDevice[];
  onAddFolder: () => void;
  onUpdatePerm: (spaceId: string, permission: SpacePermission) => void;
  onRemoveFolder: (space: SharedSpace) => void;
  onToggleDeviceFolder: (device: PairedDevice, spaceId: string) => void;
}

const PERM_OPTIONS: { value: SpacePermission; label: string; description: string }[] = [
  { value: 'view_only', label: 'View only', description: 'Preview files without downloading' },
  { value: 'read_download', label: 'View & download', description: 'Allow saving files and folders' },
  { value: 'drop_two_way', label: 'Allow uploads', description: 'Devices can also add files to this folder' },
];

export function FoldersView({
  spaces,
  devices,
  onAddFolder,
  onUpdatePerm,
  onRemoveFolder,
  onToggleDeviceFolder,
}: FoldersViewProps) {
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
          <p className="section-sub">Choose which folders each paired device can access</p>
        </div>
        <button type="button" className="btn primary" onClick={onAddFolder}>
          <FolderPlus size={15} /> Share a Folder
        </button>
      </div>

      <div className="folders-grid">
        {spaces.map((sp) => (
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
          </div>
        ))}
      </div>
    </div>
  );
}
