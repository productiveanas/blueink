import { ArrowDownLeft, ArrowUpRight, FolderOpen, Inbox, Trash2 } from 'lucide-react';
import type { TransferBatch, TransferRecord } from '../types';
import { formatBytes, formatRelativeTime } from '../utils/format';

interface TransferViewProps {
  batches: TransferBatch[];
  history: TransferRecord[];
  receivedDir: string | null;
  onOpenReceived: (relPath?: string) => void;
  onClearDone: () => void;
  onClearHistory: () => void;
}

export function TransferView({
  batches,
  history,
  receivedDir,
  onOpenReceived,
  onClearDone,
  onClearHistory,
}: TransferViewProps) {
  const hasAny = batches.length > 0 || history.length > 0;

  return (
    <div className="devices-stack">
      <div className="section-bar">
        <div>
          <h2 className="section-title">Transfers</h2>
          <p className="section-sub">
            {receivedDir ? 'Incoming files save directly to BlueInk Received' : 'Files sent and received across your devices'}
          </p>
        </div>
        <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
          {batches.length > 0 && (
            <button type="button" className="btn sm" onClick={onClearDone}>
              Clear progress
            </button>
          )}
          {history.length > 0 && (
            <button type="button" className="btn sm danger-ghost" onClick={onClearHistory}>
              <Trash2 size={14} /> Clear History
            </button>
          )}
          <button type="button" className="btn" onClick={() => onOpenReceived()}>
            <FolderOpen size={15} /> Open Received Folder
          </button>
        </div>
      </div>

      {batches.map((batch) => {
        const total = batch.items.reduce((s, i) => s + i.sizeBytes, 0);
        const done = batch.items.reduce((s, i) => s + (i.status === 'done' ? i.sizeBytes : i.uploadedBytes), 0);
        const pct = total > 0 ? Math.min(100, Math.round((done / total) * 100)) : 100;
        return (
          <div key={batch.id} className="panel-card" style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
              <strong style={{ fontSize: '0.9rem' }}>{batch.title}</strong>
              <span className="status-pill accent tabular">{pct}%</span>
            </div>
            <div className="progress-track">
              <div className={`progress-fill ${pct >= 100 ? 'done' : ''}`} style={{ width: `${pct}%` }} />
            </div>
          </div>
        );
      })}

      {!hasAny ? (
        <div className="empty-state">
          <div className="empty-icon-ring">
            <Inbox size={26} color="var(--text-muted)" />
          </div>
          <h3>No transfers yet</h3>
          <p>Files you send to paired devices or receive from them will show up right here.</p>
        </div>
      ) : (
        <div className="transfer-list">
          {history.map((item) => {
            const isRx = item.direction === 'received';
            return (
              <div key={item.id} className="transfer-row">
                <div className={`transfer-dir-icon ${isRx ? 'rx' : 'tx'}`}>
                  {isRx ? <ArrowDownLeft size={16} /> : <ArrowUpRight size={16} />}
                </div>
                <div className="transfer-info">
                  <div className="transfer-file">{item.file_name}</div>
                  <div className="transfer-meta">
                    <span>{isRx ? 'From' : 'To'} {item.device_name}</span>
                    <span className="dot-sep">·</span>
                    <span className="tabular">{formatBytes(item.size_bytes)}</span>
                    <span className="dot-sep">·</span>
                    <span>{formatRelativeTime(item.created_unix) || 'just now'}</span>
                  </div>
                </div>
                <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                  <span className={`status-pill ${item.status === 'completed' ? 'ok' : ''}`}>
                    {item.status === 'completed' ? (isRx ? 'Saved' : 'Sent') : 'Waiting'}
                  </span>
                  {isRx && (
                    <button
                      type="button"
                      className="icon-btn bordered"
                      title="Open in folder"
                      aria-label={`Show ${item.file_name} in folder`}
                      onClick={() => onOpenReceived(item.saved_path)}
                    >
                      <FolderOpen size={14} />
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
