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
        <div
          className="bi-card"
          style={{
            padding: 12,
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: 10,
          }}
        >
          <div>
            <div style={{ fontWeight: 600, fontSize: 14.5 }}>{requesterName}</div>
            <div style={{ fontSize: 12.5, color: 'var(--text-muted)' }}>
              {isFirstTimer ? 'First-time pickup request' : 'Back online — waiting items ready'}
            </div>
          </div>
          {vcode && (
            <span className="bi-pill" style={{ fontFamily: 'var(--font-mono)', fontSize: 11.5 }}>
              <Lock size={11} /> {vcode}
            </span>
          )}
        </div>

        <div style={{ display: 'flex', flexDirection: 'column', gap: 8, maxHeight: 280, overflowY: 'auto' }}>
          {pkg.items.map((it) => {
            const missing = it.status === 'missing';
            const modified = it.status === 'modified';
            return (
              <label
                key={it.id}
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'space-between',
                  gap: 10,
                  padding: '10px 12px',
                  borderRadius: 10,
                  border: '1px solid var(--border)',
                  opacity: missing ? 0.5 : 1,
                  cursor: missing ? 'not-allowed' : 'pointer',
                }}
              >
                <div style={{ display: 'flex', alignItems: 'center', gap: 10, minWidth: 0 }}>
                  <input
                    type="checkbox"
                    disabled={missing}
                    checked={selected.has(it.id)}
                    onChange={() => toggle(it.id)}
                  />
                  <div style={{ minWidth: 0 }}>
                    <div style={{ fontSize: 13.5, fontWeight: 500, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                      {it.name}
                    </div>
                    <div style={{ fontSize: 11.5, color: 'var(--text-muted)' }}>
                      {it.kind.toUpperCase()} {it.sizeBytes > 0 ? `· ${formatBytes(it.sizeBytes)}` : ''}
                      {missing ? ' · File moved or deleted' : ''}
                      {modified ? ' · File changed since queued' : ''}
                    </div>
                  </div>
                </div>
                {(missing || modified) && <AlertTriangle size={15} color="#f59e0b" />}
              </label>
            );
          })}
        </div>

        {isFirstTimer && (
          <label style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12.5, cursor: 'pointer' }}>
            <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
            Remember &ldquo;{requesterName}&rdquo; as a paired device for future drops
          </label>
        )}

        <div style={{ display: 'flex', justifyContent: 'space-between', flexWrap: 'wrap', gap: 8 }}>
          <button type="button" className="bi-btn" disabled={busy} onClick={handleDecline}>
            Decline
          </button>
          <div style={{ display: 'flex', gap: 8 }}>
            <button type="button" className="bi-btn" disabled={busy} onClick={onClose}>
              Keep Waiting
            </button>
            <button
              type="button"
              className="bi-btn bi-btn-primary"
              disabled={busy || selected.size === 0}
              onClick={handleSend}
            >
              <Send size={14} /> Send Selected ({selected.size})
            </button>
          </div>
        </div>
      </div>
    </NativeDialog>
  );
}
