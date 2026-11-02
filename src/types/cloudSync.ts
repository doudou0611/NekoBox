export const CLOUD_SYNC_PROVIDERS = ['r2', 's3', 'webdav'] as const;
export type CloudSyncProvider = (typeof CLOUD_SYNC_PROVIDERS)[number];

export interface StorageConfig {
  provider: CloudSyncProvider;
  endpoint: string;
  bucket: string;
  region: string;
  prefix: string;
  access_key_id: string;
  username: string;
  path_style: boolean;
}

export interface CloudSyncConfig {
  enabled: boolean;
  automatic: boolean;
  interval_minutes: number;
  device_name: string;
  storage: StorageConfig;
}

export interface View {
  config: CloudSyncConfig;
  has_secret: boolean;
  device_id: string;
}

export interface SyncReport {
  games: number;
  sessions: number;
  collections: number;
  records: number;
  conflicts: number;
  uploaded: number;
  downloaded: number;
  deferred: number;
  snapshot_bytes: number;
  published: boolean;
  phase: string;
  synced_at: string;
  complete?: boolean;
  failures?: SyncFailure[];
  missing_fonts?: { id: string; name: string }[];
}

export interface SyncFailure {
  object: string;
  direction: string;
  size_bytes: number | null;
  code: string;
  reason: string;
}

export interface SyncProgress {
  completed: number;
  total: number;
  remaining: number;
  batch: number;
  failed: number;
  current_object: string;
}

export interface Status {
  running: boolean;
  phase: string;
  last_sync_at: string | null;
  last_error: string | null;
  last_error_code: string | null;
  devices: number;
  report: SyncReport | null;
  progress?: SyncProgress | null;
}

export const DEFAULT_STORAGE_CONFIG: StorageConfig = {
  provider: 'r2',
  endpoint: '',
  bucket: '',
  region: 'auto',
  prefix: 'nekobox-sync',
  access_key_id: '',
  username: '',
  path_style: true,
};

export function defaultCloudSyncConfig(): CloudSyncConfig {
  return {
    enabled: false,
    automatic: true,
    interval_minutes: 15,
    device_name: '这台电脑',
    storage: { ...DEFAULT_STORAGE_CONFIG },
  };
}

export function cloneCloudSyncConfig(value: CloudSyncConfig): CloudSyncConfig {
  return {
    ...value,
    storage: { ...value.storage },
  };
}
