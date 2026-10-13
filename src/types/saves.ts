export interface SaveProfile {
  id: string;
  game_id: string;
  install_id: string;
  source_path: string;
  backup_before_launch: boolean;
  backup_after_exit: boolean;
  retention_count: number;
  source_available: boolean;
  last_error: string | null;
}
export interface ConfigureSaveProfile {
  id: string | null;
  install_id: string;
  source_path: string;
  backup_before_launch: boolean;
  backup_after_exit: boolean;
  retention_count: number;
}
export interface RestorePreview {
  preview_id: string;
  confirmation_token: string;
  snapshot_id: string;
  source_path: string;
  expires_at: string;
  added_files: number;
  modified_files: number;
  deleted_files: number;
  preserved_files: number;
  changes: { path: string; change: 'added' | 'modified' | 'deleted' }[];
  truncated: boolean;
}

export interface CloudSaveBinding {
  mode?: 'link' | 'mirror';
  source: string;
  target: string;
  root: string;
}
export interface CloudSaveStatus {
  root: string | null;
  binding: CloudSaveBinding | null;
  available: boolean;
  recovery_pending?: boolean;
}
export interface CloudSavePreview {
  preview_id: string;
  confirmation_token: string;
  profile_id: string;
  action: 'connect' | 'disconnect';
  source: string;
  target: string;
  conflict: boolean;
  local_files: number;
  cloud_files: number;
}

export interface CloudRecoveryFile {
  recovery_id: string;
  source_path: string;
  file_count: number;
  size_bytes: number;
}
