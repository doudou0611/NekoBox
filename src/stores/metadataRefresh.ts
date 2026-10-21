import { reactive } from 'vue';
import { api, desktop, errorText, refreshLibrary } from './library';
import { createOperation, operations, updateOperation } from './operations';
import {
  loadMetadataSources,
  metadataConfig,
  metadataSources,
} from './metadataSources';
import type { MetadataRefreshStatus } from '../types/backup';
import type { MetadataConfig } from '../services/metadataPolicy';

export const metadataRefresh = reactive({
  state: null as MetadataRefreshStatus | null,
  plan: null as MetadataRefreshStatus | null,
  open: false,
  view: 'setup' as 'setup' | 'task',
  preparing: false,
  submitting: false,
  error: '',
});
export function refreshIsActive(state = metadataRefresh.state) {
  return !!state && ['running', 'cancelling'].includes(state.status);
}
let timer: ReturnType<typeof setTimeout> | undefined;
let polling: Promise<void> | undefined;
let revision = 0;
let pollFailed = false;
const taskOperations = new Map<string, string>();
const refreshedTasks = new Set<string>();
function schedule(delay = document.hidden ? 5000 : 1000) {
  clearTimeout(timer);
  timer = setTimeout(() => void pollMetadataRefresh(), delay);
}
async function acceptState(state: MetadataRefreshStatus) {
  metadataRefresh.state = state;
  if (refreshIsActive(state)) metadataRefresh.view = 'task';
  if (!state.task_id) return;
  let operationId = taskOperations.get(state.task_id);
  if (!operationId && refreshIsActive(state)) {
    const taskId = state.task_id;
    const operation = createOperation(
      '更新全库元数据',
      'scrape',
      state.total,
      () => {
        if (metadataRefresh.state?.task_id === taskId) {
          metadataRefresh.view = 'task';
          metadataRefresh.open = true;
          void pollMetadataRefresh();
        }
      },
    );
    operation.details_label = '打开更新总览';
    operation.cancel = () => void cancelMetadataRefresh();
    operationId = operation.id;
    taskOperations.set(taskId, operationId);
  }
  if (operationId) {
    const operation = operations.find((item) => item.id === operationId);
    if (operation && !refreshIsActive(state)) {
      operation.cancel = undefined;
      // The result belongs to this task; hide stale details after a new task starts.
      operation.open_details =
        metadataRefresh.state?.task_id === state.task_id
          ? () => {
              metadataRefresh.view = 'task';
              metadataRefresh.open = true;
            }
          : null;
    }
    updateOperation(operationId, {
      status: refreshIsActive(state)
        ? 'running'
        : state.status === 'cancelled'
          ? 'cancelled'
          : state.failed
            ? 'failed'
            : 'completed',
      progress: state.processed,
      total: state.total,
      message:
        state.status === 'cancelling'
          ? '正在停止，已完成的更新会保留'
          : (state.current ??
            `更新 ${state.succeeded} · 跳过 ${state.skipped} · 失败 ${state.failed}`),
    });
    if (!refreshIsActive(state) && !refreshedTasks.has(state.task_id)) {
      refreshedTasks.add(state.task_id);
      try {
        await refreshLibrary({ reloadDetails: true });
      } catch (error) {
        metadataRefresh.error = `任务已结束，游戏库刷新失败：${errorText(error)}`;
      }
    }
  }
}
export function pollMetadataRefresh(): Promise<void> {
  if (!desktop) return Promise.resolve();
  if (polling) return polling;
  const owner = revision;
  polling = (async () => {
    try {
      const state = await api('get_metadata_refresh', {});
      if (owner !== revision) return;
      if (pollFailed || refreshIsActive(state)) metadataRefresh.error = '';
      pollFailed = false;
      await acceptState(state);
      if (refreshIsActive(state)) schedule();
    } catch (e) {
      if (owner !== revision) return;
      metadataRefresh.error = errorText(e);
      pollFailed = true;
      if (refreshIsActive()) schedule(3000);
    }
  })().finally(() => {
    polling = undefined;
    if (owner !== revision) schedule(100);
  });
  return polling;
}
export async function prepareMetadataRefresh() {
  if (
    metadataRefresh.preparing ||
    refreshIsActive() ||
    metadataRefresh.submitting
  )
    return;
  metadataRefresh.open = true;
  metadataRefresh.view = 'setup';
  metadataRefresh.plan = null;
  metadataRefresh.preparing = true;
  metadataRefresh.error = '';
  try {
    if (!metadataSources.loaded) await loadMetadataSources();
    if (desktop)
      metadataRefresh.plan = await api('preview_metadata_refresh', {
        config: metadataConfig(),
      });
  } catch (e) {
    metadataRefresh.error = errorText(e);
  } finally {
    metadataRefresh.preparing = false;
  }
}
export async function openMetadataRefresh() {
  metadataRefresh.open = true;
  if (metadataRefresh.state?.task_id) {
    metadataRefresh.view = 'task';
    await pollMetadataRefresh();
  } else await prepareMetadataRefresh();
}
export async function startMetadataRefresh(
  config: MetadataConfig,
  gameIds: string[],
) {
  if (metadataRefresh.submitting || refreshIsActive()) return;
  metadataRefresh.submitting = true;
  metadataRefresh.error = '';
  revision++;
  clearTimeout(timer);
  try {
    const state = await api('start_metadata_refresh', {
      confirmed: true,
      config,
      game_ids: gameIds,
    });
    // Keep completed task summaries, but only the current task owns this workspace.
    for (const id of taskOperations.values()) {
      const operation = operations.find((item) => item.id === id);
      if (operation) operation.open_details = null;
    }
    await acceptState(state);
    metadataRefresh.view = 'task';
    schedule(100);
  } catch (e) {
    metadataRefresh.error = errorText(e);
    // Also reattach if the start response was lost after the backend accepted it.
    schedule(100);
  } finally {
    metadataRefresh.submitting = false;
  }
}
export async function cancelMetadataRefresh() {
  try {
    await api('cancel_metadata_refresh', {});
    await pollMetadataRefresh();
  } catch (e) {
    metadataRefresh.error = errorText(e);
  }
}
