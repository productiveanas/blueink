import { useState } from 'react';
import {
  ChevronDown,
  ChevronRight,
  FolderArchive,
  Pause,
  Play,
  ShieldCheck,
  X,
  File as FileIcon,
} from 'lucide-react';
import type { TransferBatch } from '../types';
import { formatBytes, formatEta, formatSpeed } from '../utils/format';

interface TransferViewProps {
  batches: TransferBatch[];
  onPauseToggle: (batchId: string) => void;
  onCancel: (batchId: string) => void;
  onClearDone: () => void;
}

export function TransferView({ batches, onPauseToggle, onCancel, onClearDone }: TransferViewProps) {
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});

  if (batches.length === 0) {
    return (
      <div className="empty-state">
        <FolderArchive size={36} color="var(--text-muted)" />
        <h3>No active transfers</h3>
        <p>
          Drag and drop files or entire folders anywhere onto BlueInk to watch live folder progress,
          transfer speed, and BLAKE3 integrity verification here.
        </p>
      </div>
    );
  }

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
        <div style={{ fontSize: '0.84rem', color: 'var(--text-secondary)', fontWeight: 600 }}>
          {batches.length} transfer batch(es)
        </div>
        <button type="button" className="btn sm" onClick={onClearDone}>
          Clear completed
        </button>
      </div>

      {batches.map((batch) => {
        const totalBytes = batch.items.reduce((s, i) => s + i.sizeBytes, 0);
        const doneBytes = batch.items.reduce((s, i) => s + (i.status === 'done' ? i.sizeBytes : i.uploadedBytes), 0);
        const pct = totalBytes > 0 ? Math.min(100, Math.round((doneBytes / totalBytes) * 100)) : 100;
        const doneCount = batch.items.filter((i) => i.status === 'done').length;
        const activeItem = batch.items.find((i) => i.status === 'uploading');
        const allDone = batch.items.every((i) => i.status === 'done' || i.status === 'cancelled' || i.status === 'error');
        const speedBps = activeItem?.speedBps || 0;
        const isOpen = expanded[batch.id] ?? true;

        return (
          <div key={batch.id} className="panel-card" style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 12, flexWrap: 'wrap' }}>
              <button
                type="button"
                onClick={() => setExpanded((e) => ({ ...e, [batch.id]: !isOpen }))}
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 8,
                  border: 'none',
                  background: 'transparent',
                  padding: 0,
                  textAlign: 'left',
                }}
              >
                {isOpen ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
                <FolderArchive size={18} color="var(--accent-text)" />
                <div>
                  <div style={{ fontWeight: 750, fontSize: '0.92rem' }}>{batch.title}</div>
                  <div style={{ fontSize: '0.74rem', color: 'var(--text-secondary)' }} className="tabular">
                    {doneCount}/{batch.items.length} file(s) · {formatBytes(doneBytes)} / {formatBytes(totalBytes)}
                    {!allDone && speedBps > 0 && ` · ${formatSpeed(speedBps)} · ETA ${formatEta(totalBytes - doneBytes, speedBps)}`}
                  </div>
                </div>
              </button>

              <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                {allDone && batch.items.some((i) => i.status === 'done') ? (
                  <span className="tag ok">
                    <ShieldCheck size={12} /> BLAKE3 Verified
                  </span>
                ) : (
                  <>
                    <span className="tag accent tabular">{pct}%</span>
                    <button
                      type="button"
                      className="btn sm"
                      onClick={() => onPauseToggle(batch.id)}
                    >
                      {batch.paused ? <Play size={13} /> : <Pause size={13} />}
                      {batch.paused ? 'Resume' : 'Pause'}
                    </button>
                    <button type="button" className="btn sm danger" onClick={() => onCancel(batch.id)}>
                      <X size={13} /> Cancel
                    </button>
                  </>
                )}
              </div>
            </div>

            <div className="progress-track">
              <div
                className={`progress-fill ${allDone ? 'done' : ''}`}
                style={{ width: `${pct}%` }}
              />
            </div>

            {isOpen && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 6, borderTop: '1px solid var(--border)', paddingTop: 10 }}>
                {batch.items.map((item) => {
                  const ipct = item.sizeBytes > 0 ? Math.min(100, Math.round((item.uploadedBytes / item.sizeBytes) * 100)) : (item.status === 'done' ? 100 : 0);
                  return (
                    <div
                      key={item.id}
                      style={{
                        display: 'grid',
                        gridTemplateColumns: 'minmax(0, 1fr) 90px 100px',
                        alignItems: 'center',
                        gap: 10,
                        fontSize: '0.78rem',
                      }}
                    >
                      <div style={{ display: 'flex', alignItems: 'center', gap: 7, minWidth: 0 }}>
                        <FileIcon size={14} color="var(--text-muted)" />
                        <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                          {item.relativePath}
                        </span>
                      </div>
                      <div className="progress-track" style={{ height: 5 }}>
                        <div
                          className={`progress-fill ${item.status === 'done' ? 'done' : ''}`}
                          style={{ width: `${item.status === 'done' ? 100 : ipct}%` }}
                        />
                      </div>
                      <div style={{ textAlign: 'right' }}>
                        {item.status === 'done' ? (
                          <span className="tag ok" style={{ fontSize: '0.65rem' }}>
                            {item.blake3 ? item.blake3.slice(0, 6) : 'Done'}
                          </span>
                        ) : item.status === 'error' ? (
                          <span className="tag danger" style={{ fontSize: '0.65rem' }}>Error</span>
                        ) : item.status === 'cancelled' ? (
                          <span className="tag" style={{ fontSize: '0.65rem' }}>Cancelled</span>
                        ) : (
                          <span className="mono" style={{ fontSize: '0.7rem', color: 'var(--text-muted)' }}>
                            {ipct}%
                          </span>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}
