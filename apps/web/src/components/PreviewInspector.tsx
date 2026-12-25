import { useEffect, useState } from 'react';
import { Download, FileArchive, Link2, ShieldCheck, Trash2, X, Copy, Check } from 'lucide-react';
import type { FileEntry, ShareLinkItem, SpacePermission } from '../types';
import { api, apiUrl } from '../api';
import {
  formatBytes,
  formatRelativeTime,
  isAudio,
  isCodeOrText,
  isImage,
  isPdf,
  isVideo,
  permissionLabel,
} from '../utils/format';

interface PreviewInspectorProps {
  file: FileEntry;
  spaceId: string;
  spacePermission: SpacePermission;
  isHostPc: boolean;
  shareLinks: ShareLinkItem[];
  onClose: () => void;
  onDelete: (file: FileEntry) => void;
  onRefreshLinks: () => void;
  onToast: (msg: string) => void;
}

export function PreviewInspector({
  file,
  spaceId,
  spacePermission,
  isHostPc,
  shareLinks,
  onClose,
  onDelete,
  onRefreshLinks,
  onToast,
}: PreviewInspectorProps) {
  const [tab, setTab] = useState<'preview' | 'share'>('preview');
  const [textBody, setTextBody] = useState<string>('');
  const [hash, setHash] = useState<string>('');
  const [linkPerm, setLinkPerm] = useState<SpacePermission>('read_download');
  const [linkExpiry, setLinkExpiry] = useState<string>('24h');
  const [linkPin, setLinkPin] = useState<string>('');
  const [copiedCode, setCopiedCode] = useState<string>('');

  const dlInline = apiUrl(
    `/api/download?space=${encodeURIComponent(spaceId)}&path=${encodeURIComponent(file.relativePath)}&inline=1`
  );
  const dlAttach = apiUrl(
    `/api/download?space=${encodeURIComponent(spaceId)}&path=${encodeURIComponent(file.relativePath)}`
  );
  const dlZip = apiUrl(
    `/api/download/zip?space=${encodeURIComponent(spaceId)}&path=${encodeURIComponent(file.relativePath)}`
  );

  useEffect(() => {
    setHash('');
    setTextBody('');
    if (!file.isDir && isCodeOrText(file.ext) && file.sizeBytes < 256 * 1024) {
      fetch(dlInline, { credentials: 'include' })
        .then((r) => (r.ok ? r.text() : ''))
        .then((t) => setTextBody(t.slice(0, 12000)))
        .catch(() => {});
    }
    if (!file.isDir && file.sizeBytes <= 64 * 1024 * 1024) {
      api.getManifest(spaceId, file.relativePath).then((res) => {
        const h = res.data.root_blake3_hex || res.data.blake3 || res.data.file_blake3;
        if (h) setHash(h);
      }).catch(() => {});
    }
  }, [file.relativePath, file.isDir, file.ext, file.sizeBytes, spaceId, dlInline]);

  const relatedLinks = shareLinks.filter(
    (l) => l.spaceId === spaceId && l.relPath === file.relativePath
  );

  const handleCreateLink = async () => {
    const res = await api.createShareLink({
      spaceId,
      relPath: file.relativePath,
      permission: linkPerm,
      pin: linkPin.trim() || undefined,
      expiresIn: linkExpiry,
    });
    if (res.data.ok) {
      setLinkPin('');
      onRefreshLinks();
      navigator.clipboard?.writeText(res.data.url).catch(() => {});
      onToast(`Share link copied: ${res.data.url}`);
    } else {
      onToast(res.data.error || 'Could not create share link');
    }
  };

  return (
    <aside className="inspector" aria-label="File preview and share inspector">
      <div className="inspector-head">
        <div className="segmented">
          <button
            type="button"
            className={tab === 'preview' ? 'active' : ''}
            onClick={() => setTab('preview')}
          >
            Preview
          </button>
          {isHostPc && (
            <button
              type="button"
              className={tab === 'share' ? 'active' : ''}
              onClick={() => setTab('share')}
            >
              Share
            </button>
          )}
        </div>
        <button type="button" className="icon-btn" onClick={onClose} aria-label="Close preview">
          <X size={18} />
        </button>
      </div>

      <div className="inspector-body">
        <div>
          <div style={{ fontWeight: 750, fontSize: '0.96rem', wordBreak: 'break-word' }}>
            {file.name}
          </div>
          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', marginTop: 6 }}>
            <span className="tag">{file.isDir ? 'Folder' : (file.ext || 'file').toUpperCase()}</span>
            {spacePermission === 'view_only' && !isHostPc && (
              <span className="tag warn">View Only · RAM Mode</span>
            )}
            {hash && (
              <span className="tag ok">
                <ShieldCheck size={12} /> BLAKE3 Verified
              </span>
            )}
          </div>
        </div>

        {tab === 'preview' && (
          <>
            {!file.isDir && (
              <div className="preview-stage">
                {isImage(file.ext) ? (
                  <img src={dlInline} alt={file.name} />
                ) : isVideo(file.ext) ? (
                  <video src={dlInline} controls preload="metadata" />
                ) : isAudio(file.ext) ? (
                  <div style={{ padding: 20, width: '100%' }}>
                    <audio src={dlInline} controls style={{ width: '100%' }} />
                  </div>
                ) : isPdf(file.ext) ? (
                  <iframe src={dlInline} title={file.name} />
                ) : isCodeOrText(file.ext) && textBody ? (
                  <pre className="code-preview">{textBody}</pre>
                ) : (
                  <div style={{ padding: 28, textAlign: 'center', color: 'var(--text-muted)', fontSize: '0.82rem' }}>
                    Preview ready for download
                  </div>
                )}
              </div>
            )}

            <dl className="meta-table">
              <dt>Size</dt>
              <dd className="tabular">{file.isDir ? `${file.childCount} item(s)` : formatBytes(file.sizeBytes)}</dd>
              <dt>Modified</dt>
              <dd>{formatRelativeTime(file.modifiedUnix) || '—'}</dd>
              <dt>Path</dt>
              <dd className="mono" style={{ fontSize: '0.73rem' }}>{file.relativePath}</dd>
              {hash && (
                <>
                  <dt>BLAKE3</dt>
                  <dd className="mono" style={{ fontSize: '0.71rem' }}>{hash.slice(0, 24)}…</dd>
                </>
              )}
            </dl>

            <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
              {(isHostPc || spacePermission !== 'view_only') && (
                file.isDir ? (
                  <a href={dlZip} className="btn primary" style={{ textDecoration: 'none', flex: 1 }}>
                    <FileArchive size={15} /> Download ZIP
                  </a>
                ) : (
                  <a href={dlAttach} className="btn primary" style={{ textDecoration: 'none', flex: 1 }}>
                    <Download size={15} /> Download
                  </a>
                )
              )}
              {(isHostPc || spacePermission === 'drop_two_way') && (
                <button type="button" className="btn danger" onClick={() => onDelete(file)}>
                  <Trash2 size={15} />
                </button>
              )}
            </div>
          </>
        )}

        {tab === 'share' && isHostPc && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            <div className="form-field">
              <label htmlFor="share-perm">Guest access</label>
              <select
                id="share-perm"
                className="select-input"
                value={linkPerm}
                onChange={(e) => setLinkPerm(e.target.value as SpacePermission)}
              >
                <option value="view_only">View Only (RAM preview)</option>
                <option value="read_download">View & Download</option>
                <option value="drop_two_way">Two-Way Drop (upload allowed)</option>
              </select>
            </div>
            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 8 }}>
              <div className="form-field">
                <label htmlFor="share-exp">Expires</label>
                <select
                  id="share-exp"
                  className="select-input"
                  value={linkExpiry}
                  onChange={(e) => setLinkExpiry(e.target.value)}
                >
                  <option value="1h">1 hour</option>
                  <option value="24h">24 hours</option>
                  <option value="7d">7 days</option>
                  <option value="never">Never</option>
                </select>
              </div>
              <div className="form-field">
                <label htmlFor="share-pin">Optional PIN</label>
                <input
                  id="share-pin"
                  className="text-input mono"
                  placeholder="No PIN"
                  maxLength={6}
                  value={linkPin}
                  onChange={(e) => setLinkPin(e.target.value.replace(/\D/g, ''))}
                />
              </div>
            </div>
            <button type="button" className="btn primary" onClick={handleCreateLink}>
              <Link2 size={15} /> Create & Copy Share Link
            </button>

            {relatedLinks.length > 0 && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 8, marginTop: 6 }}>
                <div style={{ fontSize: '0.72rem', fontWeight: 700, color: 'var(--text-muted)', textTransform: 'uppercase' }}>
                  Active links for this item
                </div>
                {relatedLinks.map((lnk) => (
                  <div key={lnk.code} className="panel-card" style={{ padding: 10, display: 'flex', flexDirection: 'column', gap: 6 }}>
                    <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 6 }}>
                      <span className="mono" style={{ fontSize: '0.76rem', fontWeight: 700 }}>/s/{lnk.code}</span>
                      <span className="tag">{permissionLabel(lnk.permission)}</span>
                    </div>
                    <div style={{ display: 'flex', gap: 6 }}>
                      <button
                        type="button"
                        className="btn sm"
                        style={{ flex: 1 }}
                        onClick={() => {
                          navigator.clipboard?.writeText(lnk.url).catch(() => {});
                          setCopiedCode(lnk.code);
                          setTimeout(() => setCopiedCode(''), 1500);
                        }}
                      >
                        {copiedCode === lnk.code ? <Check size={13} /> : <Copy size={13} />}
                        {copiedCode === lnk.code ? 'Copied' : 'Copy'}
                      </button>
                      <button
                        type="button"
                        className="btn sm danger"
                        onClick={async () => {
                          await api.deleteShareLink(lnk.code);
                          onRefreshLinks();
                          onToast('Share link revoked');
                        }}
                      >
                        Revoke
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
    </aside>
  );
}
