import { Check, Clock, Copy, Flame, Link2, Lock, Plus, Send, Trash2 } from 'lucide-react';
import { useState } from 'react';
import type { OutboxPackage } from '../types';
import { formatBytes } from '../utils/format';
import { safeCopyText } from '../utils/safeBrowser';

interface OutboxViewProps {
  packages: OutboxPackage[];
  onOpenSendLater: () => void;
  onOpenApproval: (pkg: OutboxPackage) => void;
  onDelete: (id: string) => Promise<void>;
  onToast: (msg: string, tone?: 'info' | 'success' | 'error') => void;
  compact?: boolean;
}

export function OutboxView({
  packages,
  onOpenSendLater,
  onOpenApproval,
  onDelete,
  onToast,
  compact = false,
}: OutboxViewProps) {
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);

  const ready = packages.filter((p) => p.status === 'ready_for_approval');
  const waiting = packages.filter((p) => p.status === 'waiting' || p.status === 'sending');
  const history = packages.filter((p) => ['completed', 'cancelled', 'expired'].includes(p.status));

  const copyLink = async (pkg: OutboxPackage) => {
    if (!pkg.pickupUrl) return;
    await safeCopyText(pkg.pickupUrl);
    setCopiedId(pkg.id);
    onToast('Link copied', 'success');
    setTimeout(() => setCopiedId((cur) => (cur === pkg.id ? null : cur)), 1800);
  };

  const handleDelete = async (pkg: OutboxPackage) => {
    setBusyId(pkg.id);
    try {
      await onDelete(pkg.id);
    } finally {
      setBusyId(null);
    }
  };

  const renderCard = (pkg: OutboxPackage) => {
    const isReady = pkg.status === 'ready_for_approval';
    const isHold = pkg.storageMode === 'encrypted_hold';
    const isDone = pkg.status === 'completed';
    const isExpired = pkg.status === 'expired';
    const itemCount = pkg.items.length;
    const totalLabel = pkg.totalBytes > 0 ? formatBytes(pkg.totalBytes) : `${itemCount} item${itemCount === 1 ? '' : 's'}`;

    return (
      <div key={pkg.id} className={`outbox-card ${isReady ? 'ready' : ''}`}>
        <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 10 }}>
          <div style={{ minWidth: 0, flex: 1 }}>
            <div className="device-name" style={{ fontSize: '0.95rem' }}>
              {pkg.label}
            </div>
            <div style={{ fontSize: '0.77rem', color: 'var(--text-secondary)', marginTop: 3 }}>
              {pkg.targetKind === 'first_time_pickup'
                ? 'Private share link'
                : `For ${pkg.targetDeviceName || 'Paired device'}`}{' '}
              · {itemCount} item{itemCount === 1 ? '' : 's'} · {totalLabel}
            </div>
          </div>
          <span
            className={`status-pill ${
              isReady ? 'accent' : isDone ? 'ok' : isExpired ? 'danger' : ''
            }`}
          >
            {isReady ? 'Ready to send' : isDone ? 'Sent' : isExpired ? 'Expired' : 'Waiting'}
          </span>
        </div>

        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6 }}>
          <span className="status-pill">
            {isHold ? <Lock size={11} /> : <Clock size={11} />}
            {isHold ? '24h private link' : 'Waiting on this device'}
          </span>
          {pkg.burnAfterRead && (
            <span className="status-pill warn">
              <Flame size={11} /> One-time download
            </span>
          )}
          {pkg.releasePolicy === 'auto_deliver' && (
            <span className="status-pill">
              {isHold ? 'Download right away' : 'Auto-send when online'}
            </span>
          )}
        </div>

        {pkg.pendingRequester && isReady && (
          <div className="outbox-requester-banner">
            <span>
              <strong>{pkg.pendingRequester.deviceName}</strong> is ready to receive
            </span>
            {pkg.pendingRequester.verificationCode && (
              <span className="mono" style={{ fontWeight: 700, fontSize: '0.75rem' }}>
                {pkg.pendingRequester.verificationCode}
              </span>
            )}
          </div>
        )}

        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, paddingTop: 2 }}>
          {isReady && (
            <button type="button" className="btn sm primary" onClick={() => onOpenApproval(pkg)}>
              <Send size={13} /> Review &amp; Send
            </button>
          )}
          {pkg.pickupUrl && !isDone && !isExpired && (
            <button type="button" className="btn sm" onClick={() => copyLink(pkg)}>
              {copiedId === pkg.id ? <Check size={13} /> : <Copy size={13} />}
              {copiedId === pkg.id ? 'Copied' : 'Copy Link'}
            </button>
          )}
          <button
            type="button"
            className="btn sm danger-ghost"
            disabled={busyId === pkg.id}
            onClick={() => handleDelete(pkg)}
            title={isHold ? 'Cancel link and delete now' : 'Remove from waiting list'}
          >
            <Trash2 size={13} /> {isHold && !isDone && !isExpired ? 'Cancel Link' : 'Remove'}
          </button>
        </div>
      </div>
    );
  };

  if (compact) {
    return (
      <div className="panel-card bi-stack-sm">
        <div className="bi-row-between">
          <span className="bi-section-label">
            Waiting &amp; Share Links{ready.length + waiting.length > 0 ? ` (${ready.length + waiting.length})` : ''}
          </span>
          <button type="button" className="btn sm primary" onClick={onOpenSendLater}>
            <Plus size={13} /> New Link
          </button>
        </div>
        {packages.length === 0 ? (
          <div className="bi-muted-copy">
            No waiting files or active links. Create a 24-hour private link or queue files for an offline device anytime.
          </div>
        ) : (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            {[...ready, ...waiting, ...history.slice(0, 4)].map(renderCard)}
          </div>
        )}
      </div>
    );
  }

  return (
    <div className="devices-stack">
      <div className="section-bar">
        <div>
          <h2 className="section-title">Waiting</h2>
          <p className="section-sub">
            Send files to offline devices or create a private 24-hour share link for anyone.
          </p>
        </div>
        <button type="button" className="btn primary" onClick={onOpenSendLater}>
          <Plus size={15} /> Send Offline
        </button>
      </div>

      {packages.length === 0 ? (
        <div className="empty-state device-empty">
          <div className="empty-icon-ring">
            <Link2 size={26} color="var(--accent-text)" />
          </div>
          <h3>Nothing waiting right now</h3>
          <p>
            Send to an offline device and it waits here until they reconnect — or create a private 24-hour link anyone can open in a browser.
          </p>
          <button type="button" className="btn primary lg" onClick={onOpenSendLater}>
            <Plus size={16} /> Send Offline / Create Link
          </button>
        </div>
      ) : (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 20 }}>
          {ready.length > 0 && (
            <section style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              <div className="outbox-section-head accent">Ready to Send ({ready.length})</div>
              <div className="outbox-grid">{ready.map(renderCard)}</div>
            </section>
          )}
          {waiting.length > 0 && (
            <section style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              <div className="outbox-section-head">Waiting ({waiting.length})</div>
              <div className="outbox-grid">{waiting.map(renderCard)}</div>
            </section>
          )}
          {history.length > 0 && (
            <section style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              <div className="outbox-section-head">Recent ({history.length})</div>
              <div className="outbox-grid">{history.map(renderCard)}</div>
            </section>
          )}
        </div>
      )}
    </div>
  );
}
