export type SpacePermission = 'view_only' | 'read_download' | 'drop_two_way';

export interface SharedSpace {
  id: string;
  name: string;
  root_path: string;
  permission: SpacePermission;
  created_unix: number;
}

export interface FileEntry {
  name: string;
  relativePath: string;
  isDir: boolean;
  sizeBytes: number;
  childCount: number;
  modifiedUnix: number;
  ext: string;
  mimeType: string;
  hasThumb: boolean;
}

export interface DiscoveredPeer {
  device_name: string;
  fingerprint: string;
  public_key_hex: string;
  lan_url: string;
  mdns_url: string;
  local_phrase: string;
  os_label: string;
  tls: boolean;
  port: number;
  version: string;
  last_seen_unix: number;
}

export interface NetworkAdapter {
  name: string;
  ip: string;
  netmask: string;
  broadcast: string;
  is_virtual: boolean;
  is_wifi_preferred: boolean;
  priority: number;
}

export interface FirewallStatus {
  platform: string;
  status: 'allowed' | 'missing' | 'non_windows' | string;
  rule_name: string;
  message: string;
}

export interface AnywhereStatus {
  enabled: boolean;
  connected: boolean;
  lastError?: string | null;
  phrase: string;
  relayUrl: string;
  connectUrl?: string;
  hostPubKeyHex: string;
  activeSessions: number;
  encryption: string;
}

export interface ShareLinkItem {
  code: string;
  spaceId: string;
  relPath: string;
  permission: SpacePermission;
  hasPin: boolean;
  expiresUnix: number | null;
  url: string;
  ipUrl: string;
}

export interface PendingConsentRequest {
  reqId: string;
  deviceName: string;
  osLabel: string;
  mode: 'pair' | 'transfer';
  summary: string;
  totalBytes: number;
  fileCount: number;
  createdUnix: number;
}

export interface DaemonStatus {
  ok: boolean;
  paired: boolean;
  isHostPc: boolean;
  version: string;
  osLabel: string;
  tlsEnabled: boolean;
  sharingPaused: boolean;
  maxUploadMb: number;
  deviceName: string;
  fingerprint: string;
  localPhrase: string;
  mdnsUrl: string;
  lanUrl: string;
  activeIp: string;
  port: number;
  isDefaultHttpPort: boolean;
  pairPin: string | null;
  pairedCount: number;
  pendingCount: number;
  peers: DiscoveredPeer[];
  spaces: SharedSpace[];
  activeSpaceId: string;
  activeSpacePermission: SpacePermission;
  currentSub: string;
  files: FileEntry[];
  clipboard: string;
  anywhere: AnywhereStatus | null;
  firewall: FirewallStatus | null;
  webdavUrl: string;
  timeline: string[];
}

export interface TransferFileItem {
  id: string;
  name: string;
  relativePath: string;
  sizeBytes: number;
  uploadedBytes: number;
  status: 'queued' | 'uploading' | 'paused' | 'done' | 'error' | 'cancelled';
  blake3?: string;
  error?: string;
  speedBps?: number;
}

export interface TransferBatch {
  id: string;
  title: string;
  isFolder: boolean;
  spaceId: string;
  startedAt: number;
  paused: boolean;
  cancelled: boolean;
  items: TransferFileItem[];
}

export type ActiveTab = 'spaces' | 'devices' | 'transfers' | 'clipboard';
export type ViewMode = 'grid' | 'list';
