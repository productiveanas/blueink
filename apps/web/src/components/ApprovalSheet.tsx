import { useEffect, useState } from 'react';
import { AlertTriangle, Lock, Send } from 'lucide-react';
import type { OutboxPackage } from '../types';
import { formatBytes } from '../utils/format';
import { NativeDialog } from './NativeDialog';

interface ApprovalSheetProps {
  pkg: OutboxPackage | null;
  onClose: () => void;
  onApprove: (pkgId: string, selectedItemIds: string[], rememberDevice: boolean) => Promise<void>;
  onDecline: (pkgId: string) => Promise<void>;
}

export function ApprovalSheet({ pkg, onClose, onApprove, onDecline }: ApprovalSheetProps) {
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [remember, setRemember] = useState(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!pkg) return;
    const valid = new Set(
      pkg.items
        .filter((i) => i.status !== 'missing' && i.status !== 'sent' && i.status !== 'skipped')
        .map((i) => i.id)
    );
    setSelected(valid);
    setRemember(false);
  }, [pkg?.id]);

  if (!pkg) return null;

  const toggle = (id: string) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const requesterName =
    pkg.pendingRequester?.deviceName || pkg.targetDeviceName || 'Connected device';
  const vcode = pkg.pendingRequester?.verificationCode;
  const isFirstTimer = pkg.targetKind === 'first_time_pickup';

  const handleSend = async () => {
    if (selected.size === 0) return;
    setBusy(true);
    try {
      await onApprove(pkg.id, Array.from(selected), remember);
      onClose();
    } finally {
      setBusy(false);
    }
  };

  const handleDecline = async () => {
    setBusy(true);
    try {
      await onDecline(pkg.id);
      onClose();
    } finally {
      setBusy(false);
    }
  };

  return (
    <NativeDialog open={Boolean(pkg)} onClose={onClose} title="Choose what to send">
      <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
        <div className="outbox-requester-banner">
          <div>
            <div style={{ fontWeight: 700, fontSize: '0.9rem' }}>{requesterName}</div>
            <div style={{ fontSize: '0.76rem', color: 'var(--text-secondary)', marginTop: 2 }}>
              {isFirstTimer ? 'Opened your share link' : 'Back online — waiting items ready'}
            </div>
          </div>
          {vcode && (
            <span className="status-pill accent mono">
              <Lock size={11} /> {vcode}
            </span>
          )}
        </div>

        <div style={{ display: 'flex', flexDirection: 'column', gap: 8, maxHeight: 280, overflowY: 'auto' }}>
          {pkg.items.map((it) => {
            const missing = it.status === 'missing';
            const modified = it.status === 'modified';
            const checked = selected.has(it.id);
            return (
              <label
                key={it.id}
                className={`outbox-checklist-row ${checked ? 'checked' : ''} ${missing ? 'missing' : ''}`}
              >
                <div style={{ display: 'flex', alignItems: 'center', gap: 10, minWidth: 0 }}>
                  <input
                    type="checkbox"
                    disabled={missing}
                    checked={checked}
                    onChange={() => toggle(it.id)}
                  />
                  <div style={{ minWidth: 0 }}>
                    <div style={{ fontSize: '0.85rem', fontWeight: 650, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                      {it.name}
                    </div>
                    <div style={{ fontSize: '0.74rem', color: 'var(--text-secondary)' }}>
                      {it.kind.toUpperCase()} {it.sizeBytes > 0 ? `· ${formatBytes(it.sizeBytes)}` : ''}
                      {missing ? ' · File moved or deleted' : ''}
                      {modified ? ' · File changed since queued' : ''}
                    </div>
                  </div>
                </div>
                {(missing || modified) && <AlertTriangle size={15} color="var(--warn-text)" />}
              </label>
            );
          })}
        </div>

        {isFirstTimer && (
          <div className="perm-row">
            <div>
              <div style={{ fontWeight: 650, fontSize: '0.82rem' }}>Remember &ldquo;{requesterName}&rdquo;</div>
              <div style={{ fontSize: '0.73rem', color: 'var(--text-secondary)' }}>Save as a paired device for future drops</div>
            </div>
            <button
              type="button"
              role="switch"
              className="toggle-switch"
              aria-checked={remember}
              aria-label="Remember device"
              onClick={() => setRemember((v) => !v)}
            />
          </div>
        )}

        <div style={{ display: 'flex', justifyContent: 'space-between', flexWrap: 'wrap', gap: 8, paddingTop: 2 }}>
          <button type="button" className="btn danger-ghost" disabled={busy} onClick={() => void handleDecline()}>
            Decline
          </button>
          <div style={{ display: 'flex', gap: 8 }}>
            <button type="button" className="btn" disabled={busy} onClick={onClose}>
              Keep Waiting
            </button>
            <button
              type="button"
              className="btn primary"
              disabled={busy || selected.size === 0}
              onClick={() => void handleSend()}
            >
              <Send size={14} /> Send Selected ({selected.size})
            </button>
          </div>
        </div>
      </div>
    </NativeDialog>
  );
}
