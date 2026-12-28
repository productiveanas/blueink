export type SpacePermission = 'view_only' | 'read_download' | 'drop_two_way';

export interface SharedSpace {
  id: string;
  name: string;
  root_path: string;
  permission: SpacePermission;
  created_unix: number;
}

export interface PairedDevice {
  id: string;
  name: string;
  osLabel: string;
  transport: 'lan' | 'relay' | string;
  verificationCode?: string | null;
  allowClipboard: boolean;
  autoOpenLinks?: boolean;
  allowedFolderIds: string[];
  pairedUnix: number;
  lastSeenUnix: number;
  online: boolean;
}

export interface ActiveTransfer {
  id: string;
  fileName: string;
  direction: 'incoming' | 'outgoing' | string;
  deviceName: string;
  bytesDone: number;
  totalBytes: number;
  speedBps: number;
  transport: string;
  startedMs: number;
  updatedMs: number;
}

export interface TransferRecord {
  id: string;
  direction: 'sent' | 'received';
  device_id: string;
  device_name: string;
  file_name: string;
  saved_path: string;
  size_bytes: number;
  status: 'pending' | 'completed';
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
  mode?: 'share' | 'drop_box';
  burnAfterRead?: boolean;
  maxUploadBytes?: number | null;
  receivedBytes?: number;
  dropUrl?: string | null;
  hasPin: boolean;
  expiresUnix: number | null;
  url: string;
  ipUrl: string;
}

export interface HandoffItem {
  id: string;
  url: string;
  device_id: string;
  sender_name: string;
  auto_open: boolean;
  created_unix: number;
}

export interface PendingConsentRequest {
  reqId: string;
  deviceName: string;
  osLabel: string;
  mode: 'pair' | 'transfer' | 'anywhere';
  summary: string;
  totalBytes: number;
  fileCount: number;
  verificationCode?: string | null;
  callerLanUrl?: string | null;
  source?: string;
  createdUnix: number;
}

export interface ClipboardEntry {
  id: string;
  kind?: 'text' | 'image' | 'burn';
  text: string;
  image_id?: string | null;
  mime?: string | null;
  size_bytes?: number | null;
  file_name?: string | null;
  burn_id?: string | null;
  expires_unix?: number | null;
  burned?: boolean;
  sender_name: string;
  created_unix: number;
}

export interface DiscoveredPeer {
  device_name: string;
  fingerprint: string;
  public_key_hex: string;
  lan_url: string;
  mdns_url?: string;
  local_phrase?: string;
  os_label: string;
  tls: boolean;
  port: number;
  version: string;
  relay_code?: string | null;
  fallback_lan_url?: string | null;
  last_seen_unix: number;
}

export interface AutomationHook {
  id: string;
  name: string;
  event: 'on_receive' | 'on_pair' | 'on_drop';
  kind: 'webhook' | 'command';
  target: string;
  args: string[];
  secret?: string | null;
  allowLocalNetwork: boolean;
  enabled: boolean;
  lastRunUnix?: number | null;
  lastStatus?: string | null;
}

export interface SyncRule {
  id: string;
  name: string;
  localPath: string;
  peerDeviceId: string;
  peerLanUrl: string;
  direction: 'push' | 'two_way';
  enabled: boolean;
  intervalSecs: number;
  lastSyncUnix?: number | null;
  lastStatus?: string | null;
  filesSynced: number;
}

export interface BleNearbyPeer {
  fingerprintHex: string;
  pairCode: string;
  deviceName: string;
  rssiDbm: number;
  closeRange: boolean;
  lastSeenUnix: number;
}

export interface TapLinkInfo {
  enabled: boolean;
  connected: boolean;
  token: string;
  url: string;
  lastError?: string | null;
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
  devices: PairedDevice[];
  pendingOfferCounts?: Record<string, number>;
  transfers: TransferRecord[];
  activeTransfers?: ActiveTransfer[];
  receivedDir: string | null;
  peers?: DiscoveredPeer[];
  spaces: SharedSpace[];
  activeSpaceId: string;
  activeSpacePermission: SpacePermission;
  currentSub: string;
  files: FileEntry[];
  clipboard: string;
  clipboardSeq?: number;
  clipboardHistory?: ClipboardEntry[];
  pendingHandoffs?: HandoffItem[];
  anywhere: AnywhereStatus | null;
  tapLink?: TapLinkInfo | null;
  nearbyVisible?: boolean;
  firewall: FirewallStatus | null;
  hooks?: AutomationHook[];
  syncRules?: SyncRule[];
  outboxCount?: number;
  outboxReadyCount?: number;
  bleEnabled?: boolean;
  webdavUrl: string;
  timeline: string[];
}

export interface ClipboardAutoSyncStatus {
  enabled: boolean;
  paused: boolean;
}

export interface TransferFileItem {
  id: string;
  name: string;
  relativePath: string;
  sizeBytes: number;
  uploadedBytes: number;
  status: 'queued' | 'uploading' | 'paused' | 'done' | 'error' | 'cancelled';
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

export interface UpdateInfo {
  available: boolean;
  version?: string;
  notes?: string;
  error?: string;
}

export type ActiveTab = 'devices' | 'transfers' | 'outbox' | 'clipboard' | 'folders';

export type OutboxStorageMode = 'local' | 'encrypted_hold';
export type OutboxTargetKind = 'paired_device' | 'first_time_pickup';
export type OutboxReleasePolicy = 'ask_approval' | 'auto_deliver';

export interface OutboxItem {
  id: string;
  kind: 'file' | 'folder' | 'text' | 'url';
  name: string;
  relPath: string;
  sourcePath?: string | null;
  sizeBytes: number;
  mime?: string | null;
  text?: string | null;
  url?: string | null;
  blobId?: string | null;
  status: 'queued' | 'missing' | 'modified' | 'sent' | 'skipped' | string;
}

export interface PendingPickupRequester {
  reqId: string;
  deviceName: string;
  osLabel: string;
  sessionId?: string | null;
  verificationCode?: string | null;
  requestedUnix: number;
}

export interface OutboxPackage {
  id: string;
  label: string;
  targetKind: OutboxTargetKind;
  targetDeviceId?: string | null;
  targetDeviceName?: string | null;
  storageMode: OutboxStorageMode;
  releasePolicy: OutboxReleasePolicy;
  burnAfterRead: boolean;
  pickupCode?: string | null;
  pickupUrl?: string | null;
  holdCode?: string | null;
  hasHold?: boolean;
  relayBaseUrl?: string | null;
  items: OutboxItem[];
  totalBytes: number;
  status: 'waiting' | 'ready_for_approval' | 'sending' | 'completed' | 'cancelled' | 'expired' | string;
  createdUnix: number;
  expiresUnix?: number | null;
  pendingRequester?: PendingPickupRequester | null;
}
export type ViewMode = 'grid' | 'list';
