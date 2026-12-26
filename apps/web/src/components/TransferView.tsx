import { ArrowDownLeft, ArrowUpRight, FolderOpen, Inbox, Pause, Play, Trash2, X } from 'lucide-react';
import type { ActiveTransfer, TransferBatch, TransferRecord } from '../types';
import { formatBytes, formatRelativeTime } from '../utils/format';

interface TransferViewProps {
  activeTransfers?: ActiveTransfer[];
  batches: TransferBatch[];
  history: TransferRecord[];
  receivedDir: string | null;
  onOpenReceived: (relPath?: string) => void;
  onPauseBatch?: (batchId: string) => void;
  onCancelBatch?: (batchId: string) => void;
  onClearDone: () => void;
  onClearHistory: () => void;
}

function formatEta(remainingBytes: number, speedBps: number): string {
  if (speedBps <= 0 || remainingBytes <= 0) return '';
  const sec = Math.max(1, Math.round(remainingBytes / speedBps));
  if (sec < 60) return `~${sec}s left`;
  const min = Math.floor(sec / 60);
  const rem = sec % 60;
  return `~${min}m ${rem}s left`;
}

export function TransferView({
  activeTransfers = [],
  batches,
  history,
  receivedDir,
  onOpenReceived,
  onPauseBatch,
  onCancelBatch,
  onClearDone,
  onClearHistory,
}: TransferViewProps) {
  const hasAny = activeTransfers.length > 0 || batches.length > 0 || history.length > 0;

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

      {activeTransfers.map((tx) => {
        const isRx = tx.direction === 'incoming';
        const pct = tx.totalBytes > 0 ? Math.min(100, Math.round((tx.bytesDone / tx.totalBytes) * 100)) : 0;
        const eta = tx.totalBytes > tx.bytesDone ? formatEta(tx.totalBytes - tx.bytesDone, tx.speedBps) : '';
        const transportLabel =
          tx.transport === 'lan_turbo'
            ? 'LAN Turbo'
            : tx.transport === 'p2p'
            ? 'Direct P2P'
            : tx.transport === 'drop_box'
            ? 'Drop Box'
            : tx.transport === 'relay'
            ? 'Encrypted Relay'
            : 'Direct';
        return (
          <div key={tx.id} className="panel-card transfer-live-card">
            <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 10 }}>
              <div style={{ display: 'flex', alignItems: 'center', gap: 10, minWidth: 0 }}>
                <div className={`transfer-dir-icon ${isRx ? 'rx' : 'tx'}`}>
                  {isRx ? <ArrowDownLeft size={16} /> : <ArrowUpRight size={16} />}
                </div>
                <div style={{ minWidth: 0 }}>
                  <strong style={{ fontSize: '0.9rem', display: 'block', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                    {isRx ? 'Receiving' : 'Sending'} {tx.fileName}
                  </strong>
                  <div className="transfer-meta tabular">
                    <span>{isRx ? 'From' : 'To'} {tx.deviceName}</span>
                    <span className="dot-sep">·</span>
                    <span>{transportLabel}</span>
                    <span className="dot-sep">·</span>
                    <span>{formatBytes(tx.bytesDone)}{tx.totalBytes > 0 ? ` / ${formatBytes(tx.totalBytes)}` : ''}</span>
                    {tx.speedBps > 0 && (
                      <>
                        <span className="dot-sep">·</span>
                        <span>{formatBytes(tx.speedBps)}/s</span>
                      </>
                    )}
                    {eta && (
                      <>
                        <span className="dot-sep">·</span>
                        <span>{eta}</span>
                      </>
                    )}
                  </div>
                </div>
              </div>
              <span className="status-pill accent tabular">{pct}%</span>
            </div>
            <div className="progress-track">
              <div className="progress-fill" style={{ width: `${pct}%` }} />
            </div>
          </div>
        );
      })}

      {batches.map((batch) => {
        const total = batch.items.reduce((s, i) => s + i.sizeBytes, 0);
        const done = batch.items.reduce((s, i) => s + (i.status === 'done' ? i.sizeBytes : i.uploadedBytes), 0);
        const doneFiles = batch.items.filter((i) => i.status === 'done').length;
        const pct = total > 0 ? Math.min(100, Math.round((done / total) * 100)) : 100;
        const activeSpeed = batch.items.reduce((s, i) => s + (i.status === 'uploading' ? Number(i.speedBps || 0) : 0), 0);
        const elapsedSec = Math.max(0.5, (Date.now() - batch.startedAt) / 1000);
        const speedBps = activeSpeed > 0 ? activeSpeed : done > 0 && pct < 100 ? done / elapsedSec : 0;
        const eta = pct < 100 && !batch.paused ? formatEta(total - done, speedBps) : '';
        const isActive = pct < 100 && !batch.cancelled;

        return (
          <div key={batch.id} className="panel-card transfer-live-card">
            <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 10 }}>
              <div style={{ minWidth: 0 }}>
                <strong style={{ fontSize: '0.9rem', display: 'block', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                  {batch.title}
                </strong>
                <div className="transfer-meta tabular">
                  <span>{formatBytes(done)} / {formatBytes(total)}</span>
                  <span className="dot-sep">·</span>
                  <span>{doneFiles} / {batch.items.length} file{batch.items.length === 1 ? '' : 's'}</span>
                  {speedBps > 0 && isActive && (
                    <>
                      <span className="dot-sep">·</span>
                      <span>{formatBytes(speedBps)}/s</span>
                    </>
                  )}
                  {eta && (
                    <>
                      <span className="dot-sep">·</span>
                      <span>{eta}</span>
                    </>
                  )}
                  {batch.paused && <span className="dot-sep">·</span>}
                  {batch.paused && <span>Paused</span>}
                </div>
              </div>
              <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexShrink: 0 }}>
                <span className={`status-pill tabular ${pct >= 100 ? 'ok' : 'accent'}`}>{pct}%</span>
                {isActive && onPauseBatch && (
                  <button type="button" className="icon-btn bordered" title={batch.paused ? 'Resume' : 'Pause'} onClick={() => onPauseBatch(batch.id)}>
                    {batch.paused ? <Play size={13} /> : <Pause size={13} />}
                  </button>
                )}
                {isActive && onCancelBatch && (
                  <button type="button" className="icon-btn bordered" title="Cancel" onClick={() => onCancelBatch(batch.id)}>
                    <X size={13} />
                  </button>
                )}
              </div>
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
          <p>Drop files or folders anywhere in this window, or pick a device to send to.</p>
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
