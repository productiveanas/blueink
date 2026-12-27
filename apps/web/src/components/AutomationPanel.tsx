import { useState } from 'react';
import { Play, Plus, Trash2, Webhook } from 'lucide-react';
import { api } from '../api';
import type { AutomationHook } from '../types';

interface AutomationPanelProps {
  hooks: AutomationHook[];
  onChanged: () => void;
  onToast: (msg: string) => void;
}

export function AutomationPanel({ hooks, onChanged, onToast }: AutomationPanelProps) {
  const [adding, setAdding] = useState(false);
  const [name, setName] = useState('');
  const [event, setEvent] = useState<'on_receive' | 'on_pair' | 'on_drop'>('on_receive');
  const [kind, setKind] = useState<'webhook' | 'command'>('webhook');
  const [target, setTarget] = useState('');
  const [allowLocal, setAllowLocal] = useState(false);
  const [saving, setSaving] = useState(false);

  const handleCreate = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!target.trim()) return;
    setSaving(true);
    try {
      const r = await api.createHook({
        name: name.trim() || 'Automation Hook',
        event,
        kind,
        target: target.trim(),
        allowLocalNetwork: allowLocal,
      });
      if (!r.data.ok) {
        onToast(r.data.error || 'Could not add hook');
      } else {
        setName('');
        setTarget('');
        setAdding(false);
        onChanged();
        onToast('Automation hook saved');
      }
    } finally {
      setSaving(false);
    }
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 8, paddingTop: 6, borderTop: '1px solid var(--border)' }}>
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
        <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontWeight: 700, fontSize: '0.88rem' }}>
          <Webhook size={14} /> Automation Hooks
        </div>
        <button type="button" className="btn sm" onClick={() => setAdding((v) => !v)}>
          <Plus size={13} /> {adding ? 'Cancel' : 'Add'}
        </button>
      </div>
      <div style={{ fontSize: '0.75rem', color: 'var(--text-secondary)' }}>
        Trigger webhooks or local executables on receive, pair, or Drop Box uploads. No shell interpolation.
      </div>

      {adding && (
        <form onSubmit={handleCreate} style={{ display: 'flex', flexDirection: 'column', gap: 8, padding: 10, borderRadius: 10, border: '1px solid var(--border)', background: 'var(--surface-muted)' }}>
          <input className="text-input" placeholder="Hook name (e.g. Notify Slack)" value={name} onChange={(e) => setName(e.target.value)} />
          <div style={{ display: 'flex', gap: 6 }}>
            <select className="text-input" value={event} onChange={(e) => setEvent(e.target.value as 'on_receive' | 'on_pair' | 'on_drop')} style={{ flex: 1 }}>
              <option value="on_receive">On file received</option>
              <option value="on_pair">On device paired</option>
              <option value="on_drop">On Drop Box upload</option>
            </select>
            <select className="text-input" value={kind} onChange={(e) => setKind(e.target.value as 'webhook' | 'command')} style={{ width: 120 }}>
              <option value="webhook">Webhook</option>
              <option value="command">Command</option>
            </select>
          </div>
          <input
            className="text-input mono"
            placeholder={kind === 'webhook' ? 'https://example.com/hook' : '/usr/local/bin/process-file'}
            value={target}
            onChange={(e) => setTarget(e.target.value)}
            required
          />
          {kind === 'webhook' && (
            <label style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontSize: '0.76rem', color: 'var(--text-secondary)' }}>
              <input type="checkbox" checked={allowLocal} onChange={(e) => setAllowLocal(e.target.checked)} />
              Allow local/private network webhook (blocks cloud metadata IPs)
            </label>
          )}
          <button type="submit" className="btn sm primary" disabled={saving}>
            {saving ? 'Saving…' : 'Save Hook'}
          </button>
        </form>
      )}

      {hooks.map((h) => (
        <div key={h.id} className="perm-row" style={{ gap: 8 }}>
          <div style={{ minWidth: 0, flex: 1 }}>
            <div style={{ fontWeight: 650, fontSize: '0.82rem', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
              {h.name} · <span style={{ color: 'var(--text-muted)', fontWeight: 500 }}>{h.event}</span>
            </div>
            <div className="mono" style={{ fontSize: '0.7rem', color: 'var(--text-secondary)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
              {h.target}
            </div>
            {h.lastStatus && (
              <div style={{ fontSize: '0.7rem', color: h.lastStatus.startsWith('ok:') ? 'var(--ok-text)' : 'var(--danger-text, #ef4444)' }}>
                Last: {h.lastStatus}
              </div>
            )}
          </div>
          <button
            type="button"
            className="icon-btn"
            title="Test hook"
            aria-label={`Test ${h.name}`}
            onClick={async () => {
              const r = await api.testHook(h.id);
              onToast(r.data.ok ? `Hook ok (${r.data.status})` : r.data.error || 'Hook failed');
              onChanged();
            }}
          >
            <Play size={13} />
          </button>
          <button
            type="button"
            className="icon-btn"
            title="Delete hook"
            aria-label={`Delete ${h.name}`}
            onClick={async () => {
              await api.deleteHook(h.id);
              onChanged();
              onToast('Hook removed');
            }}
          >
            <Trash2 size={13} />
          </button>
        </div>
      ))}
    </div>
  );
}
