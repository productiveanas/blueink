import { useState } from 'react';
import { Check, Clipboard, ClipboardPaste, Copy, ExternalLink, Send, Trash2 } from 'lucide-react';
import type { ClipboardEntry, PairedDevice } from '../types';
import { formatRelativeTime } from '../utils/format';

interface ClipboardViewProps {
  draft: string;
  onDraftChange: (text: string) => void;
  history: ClipboardEntry[];
  devices: PairedDevice[];
  onSend: (text: string) => Promise<void>;
  onCopy: (text: string) => void;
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
  onSend,
  onCopy,
  onClear,
  onToggleDeviceClipboard,
}: ClipboardViewProps) {
  const [sending, setSending] = useState(false);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [pasteErr, setPasteErr] = useState('');

  const handlePasteFromPc = async () => {
    setPasteErr('');
    try {
      const text = await navigator.clipboard.readText();
      if (!text) {
        setPasteErr('Your clipboard is empty right now.');
        return;
      }
      onDraftChange(text);
    } catch {
      setPasteErr('Clipboard read was blocked. Press Ctrl+V inside the box instead.');
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const text = draft.trim();
    if (!text) return;
    setSending(true);
    try {
      await onSend(draft);
    } finally {
      setSending(false);
    }
  };

  const handleCopyItem = (id: string, text: string) => {
    onCopy(text);
    setCopiedId(id);
    setTimeout(() => setCopiedId((cur) => (cur === id ? null : cur)), 1500);
  };

  return (
    <div className="devices-stack">
      <div className="section-bar">
        <div>
          <h2 className="section-title">Clipboard</h2>
          <p className="section-sub">Send text, notes, or links straight between this computer and your paired devices</p>
        </div>
        {history.length > 0 && (
          <button type="button" className="btn sm danger-ghost" onClick={onClear}>
            <Trash2 size={14} /> Clear History
          </button>
        )}
      </div>

      <form className="panel-card clipboard-composer" onSubmit={handleSubmit}>
        <textarea
          className="textarea-input"
          rows={4}
          placeholder="Paste text, a link, or a code to send to your connected devices…"
          value={draft}
          onChange={(e) => onDraftChange(e.target.value)}
        />
        {pasteErr && <div className="clipboard-note">{pasteErr}</div>}
        <div className="clipboard-actions-row">
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
            <button type="button" className="btn" onClick={handlePasteFromPc}>
              <ClipboardPaste size={15} /> Paste from PC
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
          <button type="submit" className="btn primary" disabled={sending || !draft.trim()}>
            <Send size={14} /> {sending ? 'Sending…' : 'Send'}
          </button>
        </div>
      </form>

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
          <p>Anything you send from this computer or from a connected phone will show up here for 1-click copying.</p>
        </div>
      ) : (
        <div className="transfer-list">
          {history.map((entry) => {
            const url = isSafeUrl(entry.text);
            return (
              <div key={entry.id} className="clipboard-item-card">
                <div className="clipboard-item-head">
                  <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
                    <span className="status-pill accent">{entry.sender_name}</span>
                    <span className="clipboard-time">{formatRelativeTime(entry.created_unix) || 'just now'}</span>
                  </div>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexShrink: 0 }}>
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
