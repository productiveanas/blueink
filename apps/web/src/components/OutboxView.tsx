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
}

export function OutboxView({
  packages,
  onOpenSendLater,
  onOpenApproval,
  onDelete,
  onToast,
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
    onToast('Pickup link copied', 'success');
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
      <div
        key={pkg.id}
        className="bi-card"
        style={{
          padding: 16,
          display: 'flex',
          flexDirection: 'column',
          gap: 10,
          borderColor: isReady ? 'var(--accent)' : undefined,
        }}
      >
        <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 12 }}>
          <div style={{ minWidth: 0 }}>
            <div style={{ fontWeight: 600, fontSize: 15, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
              {pkg.label}
            </div>
            <div style={{ fontSize: 12.5, color: 'var(--text-muted)', marginTop: 2 }}>
              {pkg.targetKind === 'first_time_pickup'
                ? 'First-time pickup link'
                : `For ${pkg.targetDeviceName || 'Paired device'}`}{' '}
              · {itemCount} item{itemCount === 1 ? '' : 's'} · {totalLabel}
            </div>
          </div>
          <span
            className="bi-pill"
            style={{
              fontSize: 11,
              whiteSpace: 'nowrap',
              color: isReady ? '#2563eb' : isExpired ? '#ef4444' : isDone ? '#10b981' : 'var(--text-muted)',
            }}
          >
            {isReady
              ? 'Ready to send'
              : isDone
              ? 'Delivered'
              : isExpired
              ? 'Expired'
              : 'Waiting'}
          </span>
        </div>

        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6 }}>
          <span className="bi-pill" style={{ fontSize: 11 }}>
            {isHold ? <Lock size={11} /> : <Clock size={11} />}
            {isHold ? '24h encrypted hold' : 'Waiting on your device'}
          </span>
          {pkg.burnAfterRead && (
            <span className="bi-pill" style={{ fontSize: 11, color: '#f59e0b' }}>
              <Flame size={11} /> Burn after read
            </span>
          )}
          {pkg.releasePolicy === 'auto_deliver' && (
            <span className="bi-pill" style={{ fontSize: 11 }}>
              Hands-off pickup
            </span>
          )}
        </div>

        {pkg.pendingRequester && isReady && (
          <div
            style={{
              fontSize: 12.5,
              padding: '8px 10px',
              borderRadius: 10,
              background: 'rgba(37, 99, 235, 0.1)',
              color: 'var(--text)',
            }}
          >
            <strong>{pkg.pendingRequester.deviceName}</strong> is ready to receive
            {pkg.pendingRequester.verificationCode ? ` · ${pkg.pendingRequester.verificationCode}` : ''}
          </div>
        )}

        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, marginTop: 2 }}>
          {isReady && (
            <button type="button" className="bi-btn bi-btn-primary" onClick={() => onOpenApproval(pkg)}>
              <Send size={14} /> Review &amp; Send
            </button>
          )}
          {pkg.pickupUrl && !isDone && !isExpired && (
            <button type="button" className="bi-btn" onClick={() => copyLink(pkg)}>
              {copiedId === pkg.id ? <Check size={14} /> : <Copy size={14} />}
              {copiedId === pkg.id ? 'Copied' : 'Copy pickup link'}
            </button>
          )}
          <button
            type="button"
            className="bi-btn"
            disabled={busyId === pkg.id}
            onClick={() => handleDelete(pkg)}
            title={isHold ? 'Delete encrypted hold now' : 'Remove from outbox'}
          >
            <Trash2 size={14} /> {isHold && !isDone && !isExpired ? 'Delete hold' : 'Remove'}
          </button>
        </div>
      </div>
    );
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 20 }}>
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', flexWrap: 'wrap', gap: 12 }}>
        <div>
          <h1 style={{ margin: 0, fontSize: 22, fontWeight: 700 }}>Outbox</h1>
          <p style={{ margin: '4px 0 0', fontSize: 13.5, color: 'var(--text-muted)' }}>
            Queue files, folders, notes, or links for offline devices or first-time pickups.
          </p>
        </div>
        <button type="button" className="bi-btn bi-btn-primary" onClick={onOpenSendLater}>
          <Plus size={15} /> Send Later / Pickup Link
        </button>
      </div>

      {packages.length === 0 ? (
        <div
          className="bi-card"
          style={{
            padding: '44px 20px',
            textAlign: 'center',
            display: 'flex',
            flexDirection: 'column',
            alignItems: 'center',
            gap: 10,
          }}
        >
          <Link2 size={28} style={{ opacity: 0.5 }} />
          <div style={{ fontWeight: 600, fontSize: 15 }}>Nothing waiting right now</div>
          <div style={{ fontSize: 13, color: 'var(--text-muted)', maxWidth: 420 }}>
            Send to an offline device and it queues here automatically. Or create a private pickup link for someone new.
          </div>
          <button type="button" className="bi-btn bi-btn-primary" style={{ marginTop: 6 }} onClick={onOpenSendLater}>
            <Plus size={15} /> Create Pickup Link
          </button>
        </div>
      ) : (
        <>
          {ready.length > 0 && (
            <section style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              <div style={{ fontSize: 12, fontWeight: 700, letterSpacing: '0.04em', textTransform: 'uppercase', color: '#2563eb' }}>
                Ready to Approve ({ready.length})
              </div>
              <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fill, minmax(290px, 1fr))', gap: 12 }}>
                {ready.map(renderCard)}
              </div>
            </section>
          )}
          {waiting.length > 0 && (
            <section style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              <div style={{ fontSize: 12, fontWeight: 700, letterSpacing: '0.04em', textTransform: 'uppercase', color: 'var(--text-muted)' }}>
                Waiting ({waiting.length})
              </div>
              <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fill, minmax(290px, 1fr))', gap: 12 }}>
                {waiting.map(renderCard)}
              </div>
            </section>
          )}
          {history.length > 0 && (
            <section style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              <div style={{ fontSize: 12, fontWeight: 700, letterSpacing: '0.04em', textTransform: 'uppercase', color: 'var(--text-muted)' }}>
                Recent ({history.length})
              </div>
              <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fill, minmax(290px, 1fr))', gap: 12 }}>
                {history.map(renderCard)}
              </div>
            </section>
          )}
        </>
      )}
    </div>
  );
}
