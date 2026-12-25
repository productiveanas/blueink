export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let idx = 0;
  let val = bytes;
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024;
    idx += 1;
  }
  return idx === 0 ? `${Math.round(val)} B` : `${val.toFixed(val >= 10 ? 1 : 2)} ${units[idx]}`;
}

export function formatSpeed(bps: number): string {
  if (!Number.isFinite(bps) || bps <= 0) return '—';
  return `${formatBytes(bps)}/s`;
}

export function formatEta(remainingBytes: number, bps: number): string {
  if (bps <= 0 || remainingBytes <= 0) return '—';
  const secs = Math.ceil(remainingBytes / bps);
  if (secs < 60) return `${secs}s`;
  const mins = Math.floor(secs / 60);
  const rem = secs % 60;
  return `${mins}m ${rem}s`;
}

export function formatRelativeTime(unixSecs: number): string {
  if (!unixSecs) return '';
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - unixSecs);
  if (diff < 60) return 'Just now';
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  const d = new Date(unixSecs * 1000);
  return d.toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
}

export function permissionLabel(perm: string): string {
  switch (perm) {
    case 'view_only':
      return 'View Only (RAM)';
    case 'read_download':
      return 'View & Download';
    case 'drop_two_way':
      return 'Two-Way Drop';
    default:
      return perm;
  }
}

export function isCodeOrText(ext: string): boolean {
  return [
    'txt', 'md', 'json', 'csv', 'log', 'js', 'mjs', 'ts', 'tsx', 'jsx',
    'css', 'html', 'htm', 'rs', 'py', 'go', 'java', 'sql', 'toml', 'yaml', 'yml', 'xml', 'sh',
  ].includes(ext.toLowerCase());
}

export function isImage(ext: string): boolean {
  return ['png', 'jpg', 'jpeg', 'webp', 'gif', 'svg'].includes(ext.toLowerCase());
}

export function isVideo(ext: string): boolean {
  return ['mp4', 'webm', 'mov', 'm4v'].includes(ext.toLowerCase());
}

export function isAudio(ext: string): boolean {
  return ['mp3', 'wav', 'ogg', 'm4a', 'flac'].includes(ext.toLowerCase());
}

export function isPdf(ext: string): boolean {
  return ext.toLowerCase() === 'pdf';
}

export function stripHostDecorations(url: string): string {
  return url.replace(/^https?:\/\//i, '').replace(/\/$/, '');
}
