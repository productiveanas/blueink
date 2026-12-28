import { useRef, useState } from 'react';
import {
  Clipboard,
  FolderUp,
  Laptop,
  Link2,
  Lock,
  Mic,
  MicOff,
  Pencil,
  Plus,
  Send,
  Settings2,
  Smartphone,
  Trash2,
  Wifi,
} from 'lucide-react';
import type { DiscoveredPeer, PairedDevice, SharedSpace } from '../types';
import { formatRelativeTime } from '../utils/format';

interface DevicesViewProps {
  devices: PairedDevice[];
  peers?: DiscoveredPeer[];
  connectingPeerFp?: string | null;
  spaces: SharedSpace[];
  pendingOfferCounts?: Record<string, number>;
  isHostPc: boolean;
  rtcMode?: 'p2p' | 'relay';
  canListenAcoustic?: boolean;
  acousticListening?: boolean;
  onToggleAcousticListen?: () => void;
  onPairDevice: () => void;
  onOpenSendLater?: () => void;
  onConnectPeer: (peer: DiscoveredPeer) => void;
  onSendFiles: (device: PairedDevice, files?: FileList | null) => void;
  onSendFolder?: (device: PairedDevice) => void;
  onSendLink?: (device: PairedDevice) => void;
  onOpenPermissions: (device: PairedDevice) => void;
  onOpenClipboard: (device: PairedDevice) => void;
  onRemoveDevice: (device: PairedDevice) => void;
}

export function DevicesView({
  devices,
  peers = [],
  connectingPeerFp = null,
  spaces,
  pendingOfferCounts = {},
  isHostPc,
  rtcMode = 'relay',
  canListenAcoustic = false,
  acousticListening = false,
  onToggleAcousticListen,
  onPairDevice,
  onOpenSendLater,
  onConnectPeer,
  onSendFiles,
  onSendFolder,
  onSendLink,
  onOpenPermissions,
  onOpenClipboard,
  onRemoveDevice,
}: DevicesViewProps) {
  const fileRefs = useRef<Record<string, HTMLInputElement | null>>({});
  const [openVerifyId, setOpenVerifyId] = useState<string | null>(null);

  const nearbySection = isHostPc && peers.length > 0 && (
    <div className="nearby-section">
      <div className="nearby-head">
        <Wifi size={14} color="var(--accent-text)" />
        <span>Nearby on this Wi-Fi</span>
        <span className="count-badge accent">{peers.length}</span>
      </div>
      <div className="nearby-grid">
        {peers.map((peer) => {
          const busy = connectingPeerFp === peer.fingerprint;
          return (
            <div key={peer.fingerprint} className="nearby-peer-card">
              <div className="device-avatar online" style={{ width: 40, height: 40 }}>
                <Laptop size={19} />
              </div>
              <div className="device-meta">
                <div className="device-name">{peer.device_name}</div>
                <div className="device-status-line">
                  <span className="status-dot ok" />
                  <span className="status-text">Ready to pair</span>
                  <span className="dot-sep">·</span>
                  <span className="status-text">{peer.os_label}</span>
                </div>
              </div>
              <button
                type="button"
                className="btn sm primary"
                disabled={busy}
                onClick={() => onConnectPeer(peer)}
              >
                {busy ? 'Waiting…' : 'Connect'}
              </button>
            </div>
          );
        })}
      </div>
    </div>
  );

  const listenBtn = isHostPc && canListenAcoustic && onToggleAcousticListen ? (
    <button
      type="button"
      className={`btn ${acousticListening ? 'primary' : ''}`}
      onClick={onToggleAcousticListen}
      title="Listen for a nearby phone or computer broadcasting a pairing tone"
    >
      {acousticListening ? <MicOff size={15} /> : <Mic size={15} />}
      {acousticListening ? 'Stop Listening' : 'Listen Nearby'}
    </button>
  ) : null;

  if (devices.length === 0) {
    return (
      <div className="devices-stack">
        {nearbySection}
        <div className="empty-state device-empty" style={peers.length > 0 ? { minHeight: '38vh' } : undefined}>
          <div className="empty-icon-ring">
            <Smartphone size={28} color="var(--accent-text)" />
          </div>
          <h3>No devices connected yet</h3>
          <p>
            Pair a phone or computer to send files, screenshots, and clipboard text straight between your devices. No folders are shared until you choose them.
          </p>
          {isHostPc && (
            <div style={{ display: 'flex', gap: 10, flexWrap: 'wrap', justifyContent: 'center' }}>
              <button type="button" className="btn primary lg" onClick={onPairDevice}>
                <Plus size={16} /> Pair Device
              </button>
              {onOpenSendLater && (
                <button type="button" className="btn lg" onClick={onOpenSendLater}>
                  <Link2 size={16} /> Send Offline / Share Link
                </button>
              )}
              {listenBtn}
            </div>
          )}
        </div>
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
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
            {listenBtn}
            {onOpenSendLater && (
              <button type="button" className="btn" onClick={onOpenSendLater}>
                <Link2 size={15} /> Send Offline
              </button>
            )}
            <button type="button" className="btn primary" onClick={onPairDevice}>
              <Plus size={15} /> Pair Device
            </button>
          </div>
        )}
      </div>

      {nearbySection}

      <div className="devices-grid">
        {devices.map((dev) => {
          const isMobile = /mobile|ios|android/i.test(dev.osLabel);
          const sharedCount = dev.allowedFolderIds.filter((fid) => spaces.some((s) => s.id === fid)).length;
          const waitingCount = pendingOfferCounts[dev.id] || 0;
          const showVerify = openVerifyId === dev.id;
          return (
            <div key={dev.id} className="device-hero-card">
              <div className="device-card-head">
                <div className={`device-avatar ${dev.online ? 'online' : ''}`}>
                  {isMobile ? <Smartphone size={22} /> : <Laptop size={22} />}
                </div>
                <div className="device-meta">
                  <div className="device-name-row">
                    <div className="device-name">{dev.name}</div>
                    <button
                      type="button"
                      className="device-rename-btn"
                      title="Rename device"
                      aria-label={`Rename ${dev.name}`}
                      onClick={() => onOpenPermissions(dev)}
                    >
                      <Pencil size={12} />
                    </button>
                  </div>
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
                <button
                  type="button"
                  className="encrypted-pill"
                  aria-expanded={showVerify}
                  onClick={() => setOpenVerifyId(showVerify ? null : dev.id)}
                  title="View encryption verification code"
                >
                  <Lock size={11} />
                  <span>Encrypted</span>
                </button>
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

              {showVerify && (
                <div className="verify-popover" role="region" aria-label="Encryption verification">
                  <div className="verify-popover-label">
                    <Lock size={12} />
                    <span>{dev.verificationCode ? 'Verification code' : 'Local Wi-Fi session'}</span>
                  </div>
                  {dev.verificationCode ? (
                    <>
                      <div className="verify-code-mono">{dev.verificationCode}</div>
                      <div className="verify-popover-note">
                        Match this code on both screens to verify private end-to-end encryption.
                      </div>
                      <div className="verify-popover-note" style={{ color: rtcMode === 'p2p' ? 'var(--ok-text, #10b981)' : 'var(--text-secondary)', fontWeight: 600 }}>
                        Transport: {dev.transport === 'lan' ? 'Local Wi-Fi' : rtcMode === 'p2p' ? 'Direct P2P' : 'Encrypted Relay'}
                      </div>
                    </>
                  ) : (
                    <div className="verify-popover-note">
                      Connected directly over your local Wi-Fi network without passing through the cloud.
                    </div>
                  )}
                </div>
              )}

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
                <div className="device-actions-primary">
                  <button
                    type="button"
                    className="btn primary"
                    onClick={() => onSendFiles(dev, null)}
                  >
                    <Send size={14} /> Send Files
                  </button>
                  {onSendFolder && (
                    <button
                      type="button"
                      className="btn"
                      onClick={() => onSendFolder(dev)}
                    >
                      <FolderUp size={14} /> Send Folder
                    </button>
                  )}
                </div>
                <div className="device-actions-toolbar">
                  <button
                    type="button"
                    className="device-tool-btn"
                    title={dev.allowClipboard ? 'Open Clipboard' : 'Enable Clipboard'}
                    aria-label={`Clipboard for ${dev.name}`}
                    onClick={() => onOpenClipboard(dev)}
                  >
                    <Clipboard size={14} />
                    <span>Clipboard</span>
                  </button>
                  {onSendLink && (
                    <button
                      type="button"
                      className="device-tool-btn"
                      title="Open link on device"
                      aria-label={`Send link to ${dev.name}`}
                      onClick={() => onSendLink(dev)}
                    >
                      <Link2 size={14} />
                      <span>Link</span>
                    </button>
                  )}
                  <button
                    type="button"
                    className="device-tool-btn"
                    title="Rename & permissions"
                    aria-label={`Permissions for ${dev.name}`}
                    onClick={() => onOpenPermissions(dev)}
                  >
                    <Settings2 size={14} />
                    <span>Settings</span>
                  </button>
                  <button
                    type="button"
                    className="device-tool-btn danger"
                    title="Disconnect device"
                    aria-label={`Disconnect ${dev.name}`}
                    onClick={() => onRemoveDevice(dev)}
                  >
                    <Trash2 size={14} />
                    <span>Remove</span>
                  </button>
                </div>
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
