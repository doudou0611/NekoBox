import { reactive } from 'vue';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { api, desktop, errorText } from './library';
import {
  cloneCloudSyncConfig,
  defaultCloudSyncConfig,
  type CloudSyncConfig,
  type Status,
  type SyncReport,
  type View,
} from '../types/cloudSync';
import { EVENTS } from '../types/events';

const EVENT_NAME = EVENTS.cloud_sync_completed;
const POLL_INTERVAL = 4_000;

export const cloudSyncState = reactive({
  loaded: !desktop,
  view: null as View | null,
  status: null as Status | null,
  report: null as SyncReport | null,
  loading: false,
  saving: false,
  testing: false,
  syncing: false,
  disconnecting: false,
  error: '',
});

let status_request: Promise<Status | null> | null = null;
let unlisten_completed: UnlistenFn | undefined;
let poll_timer: ReturnType<typeof setInterval> | undefined;
let monitoring_generation = 0;
let last_status_token = '';
let last_handler_token = '';
let completion_handler:
  ((report: SyncReport) => void | Promise<void>) | undefined;

function eventReport(value: unknown): SyncReport | null {
  if (!value || typeof value !== 'object') return null;
  const root = value as Record<string, unknown>;
  const candidate =
    root.payload && typeof root.payload === 'object'
      ? (root.payload as Record<string, unknown>)
      : root;
  return typeof candidate.synced_at === 'string' &&
    typeof candidate.games === 'number' &&
    typeof candidate.sessions === 'number' &&
    typeof candidate.published === 'boolean' &&
    typeof candidate.phase === 'string'
    ? (candidate as unknown as SyncReport)
    : null;
}

function completed(
  report: SyncReport,
  refresh_status = true,
  record_success = true,
) {
  const token = report.synced_at;
  cloudSyncState.report = report;
  if (record_success) {
    if (token !== last_status_token) last_status_token = token;
  }
  if (completion_handler && token !== last_handler_token) {
    last_handler_token = token;
    void Promise.resolve(completion_handler(report)).catch(() => {});
  }
  if (refresh_status)
    void refreshCloudSyncStatus(record_success).catch(() => {});
}

export async function refreshCloudSyncStatus(
  dispatch_report = true,
): Promise<Status | null> {
  if (!desktop) return null;
  if (status_request) return status_request;
  status_request = api('get_cloud_sync_status', {})
    .then((value) => {
      cloudSyncState.status = value;
      // Polling recovers an event that arrived before the frontend listener was
      // ready; do not refresh status recursively from inside this request.
      if (
        value.report &&
        dispatch_report &&
        !value.last_error &&
        !value.running
      )
        completed(value.report, false, value.report.published);
      return value;
    })
    .finally(() => {
      status_request = null;
    });
  return status_request;
}

export async function loadCloudSyncState(): Promise<void> {
  if (!desktop) {
    cloudSyncState.loaded = true;
    return;
  }
  cloudSyncState.loading = true;
  cloudSyncState.error = '';
  try {
    const [view, status] = await Promise.all([
      api('get_cloud_sync_config', {}),
      refreshCloudSyncStatus(),
    ]);
    cloudSyncState.view = view;
    cloudSyncState.status = status;
    cloudSyncState.report = status?.report ?? null;
    last_status_token = status?.report?.synced_at ?? '';
    cloudSyncState.loaded = true;
  } catch (cause) {
    cloudSyncState.error = errorText(cause);
    throw cause;
  } finally {
    cloudSyncState.loading = false;
  }
}

export async function saveCloudSyncConfiguration(
  config: CloudSyncConfig,
  secret: string | null,
): Promise<{
  view: View;
  report: SyncReport | null;
  sync_error: string | null;
}> {
  if (!desktop) throw new Error('浏览器预览不会保存真实云同步配置。');
  cloudSyncState.saving = true;
  cloudSyncState.error = '';
  try {
    const view = await api('save_cloud_sync_config', {
      config: cloneCloudSyncConfig(config),
      secret,
    });
    cloudSyncState.view = view;
    cloudSyncState.loaded = true;
    const status = await refreshCloudSyncStatus(false).catch(() => null);
    cloudSyncState.report = status?.report ?? null;
    last_status_token = status?.report?.synced_at ?? '';
    let report: SyncReport | null = null;
    let sync_error: string | null = null;
    if (view.config.enabled) {
      try {
        report = await syncCloudLibrary();
      } catch (cause) {
        sync_error = errorText(cause);
      }
    }
    return { view, report, sync_error };
  } catch (cause) {
    cloudSyncState.error = errorText(cause);
    throw cause;
  } finally {
    cloudSyncState.saving = false;
  }
}

export async function testCloudSyncConnection(): Promise<boolean> {
  if (!desktop) return false;
  cloudSyncState.testing = true;
  cloudSyncState.error = '';
  try {
    return await api('test_cloud_sync', {});
  } catch (cause) {
    cloudSyncState.error = errorText(cause);
    throw cause;
  } finally {
    cloudSyncState.testing = false;
  }
}

export async function syncCloudLibrary(): Promise<SyncReport> {
  if (!desktop) throw new Error('浏览器预览不会连接真实云端。');
  if (cloudSyncState.syncing)
    throw new Error('同步正在进行，请等待当前任务完成。');
  cloudSyncState.syncing = true;
  cloudSyncState.error = '';
  try {
    const report = await api('sync_library', {});
    completed(report, false, report.published);
    await refreshCloudSyncStatus(false).catch(() => null);
    return report;
  } catch (cause) {
    cloudSyncState.error = errorText(cause);
    throw cause;
  } finally {
    cloudSyncState.syncing = false;
  }
}

export async function disconnectCloudSync(): Promise<boolean> {
  if (!desktop) return false;
  cloudSyncState.disconnecting = true;
  cloudSyncState.error = '';
  try {
    const result = await api('disconnect_cloud_sync', {});
    try {
      cloudSyncState.view = await api('get_cloud_sync_config', {});
    } catch {
      if (cloudSyncState.view) {
        const fallback = cloneCloudSyncConfig(cloudSyncState.view.config);
        fallback.enabled = false;
        cloudSyncState.view = {
          ...cloudSyncState.view,
          config: fallback,
          has_secret: false,
        };
      }
    }
    await refreshCloudSyncStatus().catch(() => null);
    return result;
  } catch (cause) {
    cloudSyncState.error = errorText(cause);
    throw cause;
  } finally {
    cloudSyncState.disconnecting = false;
  }
}

export async function startCloudSyncMonitoring(
  onCompleted: (report: SyncReport) => void | Promise<void>,
): Promise<void> {
  completion_handler = onCompleted;
  if (!desktop) return;
  const generation = ++monitoring_generation;
  if (cloudSyncState.status?.report)
    completed(
      cloudSyncState.status.report,
      false,
      cloudSyncState.status.report.published,
    );
  if (!poll_timer) {
    void refreshCloudSyncStatus().catch(() => {});
    poll_timer = setInterval(() => {
      void refreshCloudSyncStatus().catch(() => {});
    }, POLL_INTERVAL);
  }
  if (unlisten_completed) return;
  try {
    const unlisten = await listen<unknown>(EVENT_NAME, (event) => {
      const report = eventReport(event.payload);
      if (report && generation === monitoring_generation)
        completed(report, true, report.published);
    });
    if (generation === monitoring_generation) unlisten_completed = unlisten;
    else unlisten();
  } catch {
    // Status polling still recovers the persisted report when event setup fails.
  }
}

export function stopCloudSyncMonitoring() {
  monitoring_generation++;
  completion_handler = undefined;
  last_handler_token = '';
  clearInterval(poll_timer);
  poll_timer = undefined;
  unlisten_completed?.();
  unlisten_completed = undefined;
}

export function emptyCloudSyncConfig(): CloudSyncConfig {
  return defaultCloudSyncConfig();
}
