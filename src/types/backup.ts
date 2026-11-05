import type { MetadataConfig } from '../services/metadataPolicy';
export const BACKUP_CATEGORIES = [
  {
    value: 'metadata',
    label: '作品资料',
    description: '名称、简介、刮削字段与来源',
  },
  { value: 'covers', label: '封面', description: '已缓存的作品和分组封面' },
  { value: 'playtime', label: '游玩记录', description: '会话、时长与修正记录' },
  {
    value: 'groups',
    label: '游戏分组',
    description: '普通分组、智能规则与成员',
  },
  {
    value: 'personal',
    label: '个人资料',
    description: '用户标签、评分与收藏',
  },
  {
    value: 'settings',
    label: '便携偏好',
    description: '界面、来源与便携设置',
  },
  {
    value: 'identity',
    label: '作品身份',
    description: '跨来源稳定标识与商店归属',
  },
  {
    value: 'domain_state',
    label: '资料与游玩状态',
    description: '个人状态、覆盖策略与时长修正',
  },
  {
    value: 'custom_fields',
    label: '自定义字段',
    description: '字段定义与作品取值',
  },
  {
    value: 'assets',
    label: '受管资源',
    description: '内容寻址资源登记与完整性信息',
  },
  {
    value: 'supplemental_data',
    label: '补充资料',
    description: '人物、评分、短评与关联图片快照',
  },
] as const;
// Older standard packages may also contain save data; keep their restore scope visible.
export const RESTORE_CATEGORIES = [
  ...BACKUP_CATEGORIES,
  {
    value: 'device_config',
    label: '本机安装配置',
    description: '设备路径、启动参数与默认版本',
  },
  {
    value: 'fonts',
    label: '自定义字体',
    description: '完整备份中包含字体文件',
  },
  {
    value: 'screenshots',
    label: '截图原图',
    description: '完整备份中包含所有受管截图',
  },
  {
    value: 'save_archives',
    label: '旧版存档快照',
    description: '软件管理的存档 ZIP 备份',
  },
  {
    value: 'current_saves',
    label: '旧版实际存档',
    description: '需要逐项确认恢复目录',
  },
] as const;
export type BackupMode = 'library_export' | 'full_backup';
export interface BackupConfig {
  categories: string[];
  directory: string;
  automatic: boolean;
  automatic_destination: 'local' | 'sync_drive' | 'webdav';
  automatic_directory: string;
  on_startup: boolean;
  on_game_exit: boolean;
  interval_minutes: number;
  retention: number;
  max_archive_gib: number;
  upload_local: boolean;
  mode: BackupMode;
  webdav_url: string;
  webdav_directory: string;
  webdav_username: string;
}
export interface BackupConfigView extends BackupConfig {
  has_webdav_password: boolean;
}
export interface SaveBackupConfig extends BackupConfig {
  webdav_password: string | null;
  confirmed_cleanup: boolean;
}
export interface ApplicationBackup {
  backup_id: string;
  path: string;
  created_at: string;
  reason: string;
  size_bytes: number;
  sha256: string;
  categories: string[];
  encrypted: boolean;
  mode: BackupMode;
  file_count: number;
  total_bytes: number;
}
export interface BackupStatus {
  running: boolean;
  phase: string;
  message: string;
  last_backup: ApplicationBackup | null;
  pending_restore: boolean;
  cloud_status: string;
  last_upload_at: string | null;
}
export interface ApplicationRestorePreview {
  preview_id: string;
  confirmation_token: string;
  created_at: string;
  categories: string[];
  game_count: number;
  attachment_count: number;
  size_bytes: number;
  save_paths: Record<string, string>;
  mode: BackupMode;
  complete: boolean;
  missing_items: string[];
  file_count: number;
  total_bytes: number;
}
export interface MetadataRefreshItem {
  game_id: string;
  title: string;
  cover_url: string | null;
  sources: string[];
  status:
    'queued' | 'running' | 'succeeded' | 'skipped' | 'failed' | 'cancelled';
  message: string;
  messages: string[];
}
export interface MetadataRefreshStatus {
  task_id: string;
  config: MetadataConfig | null;
  items: MetadataRefreshItem[];
  status: string;
  total: number;
  processed: number;
  succeeded: number;
  skipped: number;
  failed: number;
  current: string | null;
  messages: string[];
}
