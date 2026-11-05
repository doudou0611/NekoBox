export interface NekoBoxUser {
  id: string;
  username: string;
  display_name: string;
  avatar_asset_id?: string | null;
  role: string;
  status: string;
  quota_bytes: number;
  used_bytes: number;
}
export interface HostedStorage {
  quota_bytes: number;
  used_bytes: number;
  reserved_bytes: number;
}
export interface NekoBoxAccountView {
  config: { endpoint: string; automatic: boolean; device_name: string };
  user: NekoBoxUser | null;
  status: {
    phase: string;
    running: boolean;
    last_sync_at: string | null;
    last_applied_at?: string | null;
    error: string | null;
    pending_uploads: number;
  };
  storage: HostedStorage | null;
  requires_reconcile: boolean;
  avatar_path?: string | null;
}
export type ReconcileMode = 'local' | 'cloud' | 'merge';
export interface HostedPreview {
  preview_id: string;
  local_games?: number;
  cloud_games?: number;
  message?: string;
  [key: string]: unknown;
}
export interface NekoBoxAction {
  action: string;
  [key: string]: unknown;
}
