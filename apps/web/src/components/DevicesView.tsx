import { useRef } from 'react';
import {
  Clipboard,
  Laptop,
  Plus,
  Send,
  Settings2,
  Smartphone,
  Trash2,
  Wifi,
} from 'lucide-react';
import type { PairedDevice, SharedSpace } from '../types';
import { formatRelativeTime } from '../utils/format';

interface DevicesViewProps {
  devices: PairedDevice[];
  spaces: SharedSpace[];
  pendingOfferCounts?: Record<string, number>;
  isHostPc: boolean;
  onPairDevice: () => void;
  onSendFiles: (device: PairedDevice, files?: FileList | null) => void;
  onOpenPermissions: (device: PairedDevice) => void;
  onOpenClipboard: (device: PairedDevice) => void;
  onRemoveDevice: (device: PairedDevice) => void;
}

export function DevicesView({
  devices,
  spaces,
  pendingOfferCounts = {},
  isHostPc,
  onPairDevice,
  onSendFiles,
  onOpenPermissions,
  onOpenClipboard,
  onRemoveDevice,
}: DevicesViewProps) {
  const fileRefs = useRef<Record<string, HTMLInputElement | null>>({});

  if (devices.length === 0) {
    return (
      <div className="empty-state device-empty">
        <div className="empty-icon-ring">
          <Smartphone size={28} color="var(--accent-text)" />
        </div>
        <h3>No devices connected yet</h3>
        <p>
          Pair a phone or computer to send files, photos, and clipboard text straight between your devices. No folders are shared until you choose them.
        </p>
        {isHostPc && (
          <button type="button" className="btn primary lg" onClick={onPairDevice}>
            <Plus size={16} /> Pair Device
          </button>
        )}
      </div>
    );
  }

  return (
    <div className="devices-stack">
      <div className="section-bar">
        <div>
          <h2 className="section-title">Your Devices</h2>
          <p className="section-sub">{devices.filter((d) => d.online).length} online now · {devices.length} paired</p>
        </div>
        {isHostPc && (
          <button type="button" className="btn primary" onClick={onPairDevice}>
            <Plus size={15} /> Pair Device
          </button>
        )}
      </div>

      <div className="devices-grid">
        {devices.map((dev) => {
          const isMobile = /mobile|ios|android/i.test(dev.osLabel);
          const sharedCount = dev.allowedFolderIds.filter((fid) => spaces.some((s) => s.id === fid)).length;
          const waitingCount = pendingOfferCounts[dev.id] || 0;
          return (
            <div key={dev.id} className="device-hero-card">
              <div className="device-card-head">
                <div className={`device-avatar ${dev.online ? 'online' : ''}`}>
                  {isMobile ? <Smartphone size={22} /> : <Laptop size={22} />}
                </div>
                <div className="device-meta">
                  <div className="device-name">{dev.name}</div>
                  <div className="device-status-line">
                    <span className={`status-dot ${dev.online ? 'ok' : 'off'}`} />
                    <span className="status-text">
                      {dev.online ? 'Connected' : `Seen ${formatRelativeTime(dev.lastSeenUnix) || 'recently'}`}
                    </span>
                    <span className="dot-sep">·</span>
                    <Wifi size={12} className="status-wifi-icon" />
                    <span className="status-text">{dev.transport === 'lan' ? 'Same Wi-Fi' : 'Direct Link'}</span>
                  </div>
                </div>
              </div>

              <div className="device-perm-summary">
                <span className={`status-pill ${sharedCount > 0 ? 'accent' : ''}`}>
                  {sharedCount === 0 ? 'No folders shared' : `${sharedCount} folder${sharedCount === 1 ? '' : 's'} shared`}
                </span>
                <span className={`status-pill ${dev.allowClipboard ? 'ok' : ''}`}>
                  {dev.allowClipboard ? 'Clipboard on' : 'Clipboard off'}
                </span>
                {waitingCount > 0 && (
                  <span className="status-pill accent">
                    {waitingCount} file{waitingCount === 1 ? '' : 's'} waiting
                  </span>
                )}
              </div>

              <div className="device-actions">
                <input
                  ref={(el) => { fileRefs.current[dev.id] = el; }}
                  type="file"
                  multiple
                  hidden
                  onChange={(e) => {
                    onSendFiles(dev, e.target.files);
                    e.target.value = '';
                  }}
                />
                <button
                  type="button"
                  className="btn primary"
                  style={{ flex: 1 }}
                  onClick={() => onSendFiles(dev, null)}
                >
                  <Send size={14} /> Send Files
                </button>
                <button
                  type="button"
                  className="btn"
                  title={dev.allowClipboard ? 'Open Clipboard' : 'Enable Clipboard'}
                  aria-label={`Clipboard for ${dev.name}`}
                  onClick={() => onOpenClipboard(dev)}
                >
                  <Clipboard size={14} />
                </button>
                <button
                  type="button"
                  className="btn"
                  title="Rename & permissions"
                  aria-label={`Permissions for ${dev.name}`}
                  onClick={() => onOpenPermissions(dev)}
                >
                  <Settings2 size={14} />
                </button>
                <button
                  type="button"
                  className="btn danger-ghost"
                  title="Disconnect device"
                  aria-label={`Disconnect ${dev.name}`}
                  onClick={() => onRemoveDevice(dev)}
                >
                  <Trash2 size={14} />
                </button>
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
