import { useState } from 'react';
import {
  ArrowRight,
  Globe,
  Laptop,
  QrCode,
  RefreshCw,
  Search,
  ShieldCheck,
  Smartphone,
  Copy,
  Check,
} from 'lucide-react';
import type { AnywhereStatus, DiscoveredPeer } from '../types';
import { api } from '../api';
import { stripHostDecorations } from '../utils/format';

interface DevicesViewProps {
  peers: DiscoveredPeer[];
  anywhere: AnywhereStatus | null;
  isHostPc: boolean;
  onOpenPairPhone: () => void;
  onToast: (msg: string) => void;
  onRefresh: () => void;
}

export function DevicesView({
  peers,
  anywhere,
  isHostPc,
  onOpenPairPhone,
  onToast,
  onRefresh,
}: DevicesViewProps) {
  const [word, setWord] = useState('');
  const [busy, setBusy] = useState(false);
  const [found, setFound] = useState<{ url: string; deviceName: string; mdnsUrl?: string } | null>(null);
  const [copiedAw, setCopiedAw] = useState(false);

  const handleWordConnect = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!word.trim()) return;
    setBusy(true);
    setFound(null);
    const res = await api.connectByWord(word.trim());
    setBusy(false);
    if (res.data.ok && res.data.url) {
      setFound({
        url: res.data.url,
        mdnsUrl: res.data.mdnsUrl,
        deviceName: res.data.deviceName || word.trim(),
      });
      onToast(`Found ${res.data.deviceName || word.trim()} on local Wi-Fi`);
    } else {
      onToast(res.data.error || 'No nearby device found for that word.');
    }
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 18 }}>
      {/* Connect by Word — zero http://, zero .local, zero :4310 */}
      <div className="panel-card" style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
          <div>
            <h3 style={{ margin: 0, fontSize: '0.98rem', fontWeight: 800 }}>Connect by Word</h3>
            <p style={{ margin: '2px 0 0', fontSize: '0.8rem', color: 'var(--text-secondary)' }}>
              Type the single word shown on another laptop or phone (like <span className="mono">imonline</span>) — no IP address or port needed.
            </p>
          </div>
          {isHostPc && (
            <button type="button" className="btn" onClick={onOpenPairPhone}>
              <QrCode size={15} /> Pair Phone (QR / PIN)
            </button>
          )}
        </div>

        <form onSubmit={handleWordConnect} style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
          <div className="search-box" style={{ flex: 1, minWidth: 200, height: 38 }}>
            <Search size={15} color="var(--text-muted)" />
            <input
              placeholder="e.g. imonline or senditover"
              value={word}
              onChange={(e) => setWord(e.target.value)}
              aria-label="Connect by word"
            />
          </div>
          <button type="submit" className="btn primary" style={{ height: 38 }} disabled={busy}>
            {busy ? 'Finding…' : 'Connect'} <ArrowRight size={15} />
          </button>
        </form>

        {found && (
          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              gap: 10,
              padding: '10px 12px',
              borderRadius: 10,
              background: 'var(--ok-soft)',
              color: 'var(--ok-text)',
              fontSize: '0.82rem',
              fontWeight: 600,
              flexWrap: 'wrap',
            }}
          >
            <span>Ready: {found.deviceName} ({stripHostDecorations(found.mdnsUrl || found.url)})</span>
            <a href={found.url} target="_blank" rel="noreferrer" className="btn sm primary" style={{ textDecoration: 'none' }}>
              Open Device <ArrowRight size={13} />
            </a>
          </div>
        )}
      </div>

      {/* Nearby Devices Radar */}
      <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
          <div style={{ fontSize: '0.84rem', fontWeight: 750 }}>
            Nearby on Local Wi-Fi ({peers.length})
          </div>
          <button type="button" className="btn sm" onClick={onRefresh}>
            <RefreshCw size={13} /> Scan Again
          </button>
        </div>

        {peers.length === 0 ? (
          <div className="empty-state" style={{ padding: '32px 20px' }}>
            <Laptop size={30} color="var(--text-muted)" />
            <h3>Listening for nearby BlueInk devices</h3>
            <p>
              Open BlueInk on another laptop or phone on the same Wi-Fi. It will appear here automatically — no QR scan needed between computers.
            </p>
          </div>
        ) : (
          <div className="devices-grid">
            {peers.map((peer) => {
              const isMobile = peer.os_label === 'mobile' || peer.os_label === 'ios' || peer.os_label === 'android';
              return (
                <div key={peer.fingerprint} className="device-card">
                  <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
                    <div
                      style={{
                        width: 40,
                        height: 40,
                        borderRadius: 12,
                        background: 'var(--accent-soft)',
                        color: 'var(--accent-text)',
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'center',
                        flexShrink: 0,
                      }}
                    >
                      {isMobile ? <Smartphone size={20} /> : <Laptop size={20} />}
                    </div>
                    <div style={{ minWidth: 0, flex: 1 }}>
                      <div style={{ fontWeight: 750, fontSize: '0.92rem', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                        {peer.device_name}
                      </div>
                      <div className="mono" style={{ fontSize: '0.73rem', color: 'var(--accent-text)' }}>
                        {peer.local_phrase ? `${peer.local_phrase}.local` : stripHostDecorations(peer.lan_url)}
                      </div>
                    </div>
                  </div>
                  <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 8 }}>
                    <span className="tag ok">
                      <ShieldCheck size={12} /> Verified
                    </span>
                    <a
                      href={peer.lan_url}
                      target="_blank"
                      rel="noreferrer"
                      className="btn sm primary"
                      style={{ textDecoration: 'none' }}
                    >
                      Open & Share
                    </a>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* Opt-In Anywhere Mode (E2E Encrypted Blind Relay) */}
      {isHostPc && anywhere && (
        <div className="panel-card" style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 10 }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
              <Globe size={19} color={anywhere.enabled ? 'var(--accent-text)' : 'var(--text-muted)'} />
              <div>
                <div style={{ fontWeight: 750, fontSize: '0.92rem' }}>Anywhere / Public Wi-Fi Mode</div>
                <div style={{ fontSize: '0.76rem', color: 'var(--text-secondary)' }}>
                  Off by default. Turn on for campus/hotel Wi-Fi or mobile data via an encrypted zero-disk blind relay.
                </div>
              </div>
            </div>
            <button
              type="button"
              role="switch"
              className="toggle-switch"
              aria-checked={anywhere.enabled}
              aria-label="Toggle Anywhere Mode"
              onClick={async () => {
                await api.toggleAnywhere(!anywhere.enabled);
                onRefresh();
                onToast(!anywhere.enabled ? 'Anywhere Mode enabled (encrypted relay)' : 'Anywhere Mode off (Local Wi-Fi only)');
              }}
            />
          </div>

          {anywhere.enabled && (
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, paddingTop: 6, flexWrap: 'wrap' }}>
              <div className="phrase-pill" style={{ flex: 1, minWidth: 200 }}>
                <span className="phrase-text">{anywhere.phrase}</span>
                <div className="phrase-actions">
                  <button
                    type="button"
                    className="phrase-mini-btn"
                    title="Copy 2-word code"
                    onClick={() => {
                      navigator.clipboard?.writeText(anywhere.phrase).catch(() => {});
                      setCopiedAw(true);
                      setTimeout(() => setCopiedAw(false), 1400);
                    }}
                  >
                    {copiedAw ? <Check size={14} /> : <Copy size={14} />}
                  </button>
                  <button
                    type="button"
                    className="phrase-mini-btn"
                    title="Shuffle 2-word code"
                    onClick={async () => {
                      await api.shuffleAnywhere();
                      onRefresh();
                    }}
                  >
                    <RefreshCw size={13} />
                  </button>
                </div>
              </div>
              <span className="tag ok">
                <ShieldCheck size={12} /> End-to-End Encrypted
              </span>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
