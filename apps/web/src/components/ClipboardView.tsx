import { useRef, useState } from 'react';
import {
  Check,
  Clipboard,
  ClipboardPaste,
  Copy,
  Download,
  ExternalLink,
  Flame,
  Image as ImageIcon,
  Send,
  Trash2,
} from 'lucide-react';
import { apiUrl } from '../api';
import type { ClipboardEntry, PairedDevice } from '../types';
import { formatBytes, formatRelativeTime } from '../utils/format';
import { canWriteClipboardImage, safeReadClipboardText } from '../utils/safeBrowser';

interface ClipboardViewProps {
  draft: string;
  onDraftChange: (text: string) => void;
  history: ClipboardEntry[];
  devices: PairedDevice[];
  isDesktop?: boolean;
  autoSyncEnabled?: boolean;
  autoSyncPaused?: boolean;
  onToggleAutoSync?: (enabled: boolean) => Promise<void>;
  onToggleAutoSyncPaused?: (paused: boolean) => Promise<void>;
  onSend: (text: string, burnAfterRead?: boolean) => Promise<void>;
  onSendImage: (file: File | Blob, fileName?: string) => Promise<void>;
  onReadBurn?: (burnId: string) => Promise<{ ok: boolean; text?: string; error?: string }>;
  onHandoffUrl?: (url: string) => Promise<void>;
  onCopy: (text: string) => void;
  onCopyImage: (entry: ClipboardEntry) => Promise<void>;
  onClear: () => Promise<void>;
  onToggleDeviceClipboard: (device: PairedDevice) => Promise<void>;
}

function isSafeUrl(text: string): boolean {
  const s = text.trim();
  return /^https?:\/\/\S+$/i.test(s);
}

export function ClipboardView({
  draft,
  onDraftChange,
  history,
  devices,
  isDesktop = false,
  autoSyncEnabled = false,
  autoSyncPaused = false,
  onToggleAutoSync,
  onToggleAutoSyncPaused,
  onSend,
  onSendImage,
  onReadBurn,
  onHandoffUrl,
  onCopy,
  onCopyImage,
  onClear,
  onToggleDeviceClipboard,
}: ClipboardViewProps) {
  const [sending, setSending] = useState(false);
  const [sendingImage, setSendingImage] = useState(false);
  const [burnMode, setBurnMode] = useState(false);
  const [revealedBurns, setRevealedBurns] = useState<Record<string, string>>({});
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [pasteErr, setPasteErr] = useState('');
  const imageInputRef = useRef<HTMLInputElement | null>(null);

  const handlePasteFromPc = async () => {
    setPasteErr('');
    const res = await safeReadClipboardText();
    if (!res.ok) {
      setPasteErr(res.reason || 'Press Ctrl+V inside the box instead.');
      return;
    }
    onDraftChange(res.text);
  };

  const handleImageFile = async (file: File | Blob, fileName?: string) => {
    setPasteErr('');
    setSendingImage(true);
    try {
      await onSendImage(file, fileName);
    } finally {
      setSendingImage(false);
    }
  };

  const handleComposerPaste = async (e: React.ClipboardEvent<HTMLTextAreaElement>) => {
    const items = Array.from(e.clipboardData?.items || []);
    const imgItem = items.find((it) => it.type.startsWith('image/'));
    if (imgItem) {
      const blob = imgItem.getAsFile();
      if (blob) {
        e.preventDefault();
        const ext = imgItem.type.includes('jpeg') ? 'jpg' : imgItem.type.includes('webp') ? 'webp' : 'png';
        await handleImageFile(blob, `screenshot.${ext}`);
      }
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const text = draft.trim();
    if (!text) return;
    setSending(true);
    try {
      await onSend(draft, burnMode);
      if (burnMode) setBurnMode(false);
    } finally {
      setSending(false);
    }
  };

  const handleCopyItem = (id: string, text: string) => {
    onCopy(text);
    setCopiedId(id);
    setTimeout(() => setCopiedId((cur) => (cur === id ? null : cur)), 1500);
  };

  const handleCopyImg = async (entry: ClipboardEntry) => {
    await onCopyImage(entry);
    setCopiedId(entry.id);
    setTimeout(() => setCopiedId((cur) => (cur === entry.id ? null : cur)), 1500);
  };

  const allowCopyImg = canWriteClipboardImage();

  return (
    <div className="devices-stack">
      <div className="section-bar">
        <div>
          <h2 className="section-title">Clipboard</h2>
          <p className="section-sub">Send text, links, or screenshots straight between this computer and your paired devices</p>
        </div>
        {history.length > 0 && (
          <button type="button" className="btn sm danger-ghost" onClick={onClear}>
            <Trash2 size={14} /> Clear History
          </button>
        )}
      </div>

      <input
        ref={imageInputRef}
        type="file"
        accept="image/png,image/jpeg,image/webp"
        hidden
        onChange={async (e) => {
          const f = e.target.files?.[0];
          if (f) await handleImageFile(f, f.name);
          e.target.value = '';
        }}
      />

      <form className="panel-card clipboard-composer" onSubmit={handleSubmit}>
        <textarea
          className="textarea-input"
          rows={4}
          placeholder="Paste text, a link, or press Ctrl+V with a screenshot to send immediately…"
          value={draft}
          onChange={(e) => onDraftChange(e.target.value)}
          onPaste={handleComposerPaste}
        />
        {pasteErr && <div className="clipboard-note">{pasteErr}</div>}
        <div className="clipboard-actions-row">
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
            <button type="button" className="btn" onClick={handlePasteFromPc}>
              <ClipboardPaste size={15} /> Paste Text
            </button>
            <button
              type="button"
              className="btn"
              disabled={sendingImage}
              onClick={() => imageInputRef.current?.click()}
            >
              <ImageIcon size={15} /> {sendingImage ? 'Sending Image…' : 'Send Image'}
            </button>
            <button
              type="button"
              className="btn"
              disabled={!draft}
              onClick={() => handleCopyItem('draft', draft)}
            >
              {copiedId === 'draft' ? <Check size={14} /> : <Copy size={14} />} {copiedId === 'draft' ? 'Copied' : 'Copy'}
            </button>
          </div>
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', alignItems: 'center' }}>
            <button
              type="button"
              className={`btn sm ${burnMode ? 'primary' : ''}`}
              aria-pressed={burnMode}
              onClick={() => setBurnMode((v) => !v)}
              title="One-time secret auto-expires in 5 minutes and is wiped after first view"
            >
              <Flame size={13} /> {burnMode ? 'Burn After Read: On (5m)' : 'Burn After Read'}
            </button>
            <button type="submit" className="btn primary" disabled={sending || !draft.trim()}>
              <Send size={14} /> {sending ? 'Sending…' : burnMode ? 'Send Secret' : 'Send'}
            </button>
          </div>
        </div>
      </form>

      {isDesktop && onToggleAutoSync && (
        <div className="panel-card perm-row" style={{ gap: 12 }}>
          <div style={{ minWidth: 0 }}>
            <div style={{ fontWeight: 700, fontSize: '0.88rem' }}>Auto-sync PC clipboard</div>
            <div style={{ fontSize: '0.76rem', color: 'var(--text-secondary)', marginTop: 2 }}>
              Syncs copied text &amp; screenshots automatically; skips password managers.
            </div>
          </div>
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexShrink: 0 }}>
            {autoSyncEnabled && onToggleAutoSyncPaused && (
              <button
                type="button"
                className="btn sm"
                onClick={() => onToggleAutoSyncPaused(!autoSyncPaused)}
              >
                {autoSyncPaused ? 'Resume' : 'Pause'}
              </button>
            )}
            <button
              type="button"
              role="switch"
              className="toggle-switch"
              aria-checked={autoSyncEnabled}
              aria-label="Auto-sync PC clipboard"
              onClick={() => onToggleAutoSync(!autoSyncEnabled)}
            />
          </div>
        </div>
      )}

      {devices.length > 0 && (
        <div className="panel-card" style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <div className="folder-devices-title">Synced devices</div>
          <div className="folder-device-chips">
            {devices.map((dev) => (
              <button
                key={dev.id}
                type="button"
                className={`chip-toggle ${dev.allowClipboard ? 'active' : ''}`}
                aria-pressed={dev.allowClipboard}
                onClick={() => onToggleDeviceClipboard(dev)}
              >
                {dev.name} {dev.allowClipboard ? '· On' : '· Off'}
              </button>
            ))}
          </div>
        </div>
      )}

      {history.length === 0 ? (
        <div className="empty-state">
          <div className="empty-icon-ring">
            <Clipboard size={26} color="var(--text-muted)" />
          </div>
          <h3>No synced clipboard items yet</h3>
          <p>Anything you copy or paste here — text, links, or screenshots up to 10 MB — syncs across your connected devices.</p>
        </div>
      ) : (
        <div className="transfer-list">
          {history.map((entry) => {
            if (entry.kind === 'image' && entry.image_id) {
              const imgUrl = apiUrl(`/api/clipboard/image/${encodeURIComponent(entry.image_id)}`);
              return (
                <div key={entry.id} className="clipboard-item-card">
                  <div className="clipboard-item-head">
                    <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
                      <span className="status-pill accent">{entry.sender_name}</span>
                      <span className="clipboard-time">
                        {entry.file_name || 'Image'}
                        {entry.size_bytes ? ` · ${formatBytes(entry.size_bytes)}` : ''}
                        {' · '}
                        {formatRelativeTime(entry.created_unix) || 'just now'}
                      </span>
                    </div>
                    <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexShrink: 0 }}>
                      {allowCopyImg && (
                        <button
                          type="button"
                          className="btn sm"
                          onClick={() => handleCopyImg(entry)}
                        >
                          {copiedId === entry.id ? <Check size={13} /> : <Copy size={13} />}{' '}
                          {copiedId === entry.id ? 'Copied' : 'Copy Image'}
                        </button>
                      )}
                      <a
                        className="btn sm"
                        href={imgUrl}
                        download={entry.file_name || 'clipboard.png'}
                      >
                        <Download size={13} /> Save
                      </a>
                    </div>
                  </div>
                  <div className="clipboard-image-preview">
                    <img src={imgUrl} alt={entry.file_name || 'Shared clipboard screenshot'} loading="lazy" />
                  </div>
                </div>
              );
            }

            if (entry.kind === 'burn' && entry.burn_id) {
              const revealed = revealedBurns[entry.burn_id];
              return (
                <div key={entry.id} className="clipboard-item-card">
                  <div className="clipboard-item-head">
                    <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
                      <span className="status-pill accent"><Flame size={11} style={{ marginRight: 4 }} />One-time secret</span>
                      <span className="clipboard-time">{entry.sender_name} · {entry.burned && !revealed ? 'Burned' : '5m TTL'}</span>
                    </div>
                    <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexShrink: 0 }}>
                      {revealed ? (
                        <button type="button" className="btn sm" onClick={() => handleCopyItem(entry.id, revealed)}>
                          {copiedId === entry.id ? <Check size={13} /> : <Copy size={13} />} {copiedId === entry.id ? 'Copied' : 'Copy'}
                        </button>
                      ) : !entry.burned && onReadBurn ? (
                        <button
                          type="button"
                          className="btn sm primary"
                          onClick={async () => {
                            const r = await onReadBurn(entry.burn_id!);
                            if (r.ok && typeof r.text === 'string') {
                              setRevealedBurns((prev) => ({ ...prev, [entry.burn_id!]: r.text! }));
                            }
                          }}
                        >
                          <Flame size={13} /> Reveal &amp; Burn
                        </button>
                      ) : null}
                    </div>
                  </div>
                  <div className="clipboard-item-text" style={revealed ? undefined : { color: 'var(--text-muted)', fontStyle: 'italic' }}>
                    {revealed ?? (entry.burned ? 'This secret was viewed and permanently wiped from memory.' : '•••••••••• (hidden until opened once)')}
                  </div>
                </div>
              );
            }

            const url = isSafeUrl(entry.text);
            return (
              <div key={entry.id} className="clipboard-item-card">
                <div className="clipboard-item-head">
                  <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
                    <span className="status-pill accent">{entry.sender_name}</span>
                    <span className="clipboard-time">{formatRelativeTime(entry.created_unix) || 'just now'}</span>
                  </div>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexShrink: 0 }}>
                    {url && onHandoffUrl && (
                      <button type="button" className="btn sm" onClick={() => onHandoffUrl(entry.text.trim())}>
                        <Send size={12} /> Open on Device
                      </button>
                    )}
                    {url && (
                      <a
                        className="btn sm"
                        href={entry.text.trim()}
                        target="_blank"
                        rel="noopener noreferrer"
                      >
                        <ExternalLink size={13} /> Open
                      </a>
                    )}
                    <button
                      type="button"
                      className="btn sm"
                      onClick={() => handleCopyItem(entry.id, entry.text)}
                    >
                      {copiedId === entry.id ? <Check size={13} /> : <Copy size={13} />}{' '}
                      {copiedId === entry.id ? 'Copied' : 'Copy'}
                    </button>
                  </div>
                </div>
                <div className="clipboard-item-text">{entry.text}</div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
