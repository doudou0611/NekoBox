import { reactive } from 'vue';
import { api, desktop, errorText, refreshLibrary } from './library';
import type {
  NekoBoxAction,
  NekoBoxAccountView,
} from '../types/nekoboxAccount';

export const nekoboxAccount = reactive({
  view: null as NekoBoxAccountView | null,
  busy: false,
  error: '',
  message: '',
});
let timer: ReturnType<typeof setInterval> | undefined;
let polling = false;
let lastSynced: string | null = null;

export async function refreshNekoBoxAccount() {
  if (!desktop || polling) return;
  polling = true;
  try {
    const result = (await api('nekobox_account_action', {
      action: 'status',
    })) as unknown as NekoBoxAccountView;
    nekoboxAccount.view = result;
    const applied = result.status.last_applied_at || result.status.last_sync_at;
    if (applied && applied !== lastSynced) {
      lastSynced = applied;
      await refreshLibrary({ reloadDetails: true });
    }
  } finally {
    polling = false;
  }
}

export async function nekoBoxAction(payload: NekoBoxAction) {
  if (nekoboxAccount.busy) throw new Error('已有账号操作正在进行。');
  nekoboxAccount.busy = true;
  nekoboxAccount.error = '';
  nekoboxAccount.message = '';
  try {
    const result = await api('nekobox_account_action', payload);
    await refreshNekoBoxAccount();
    return result;
  } catch (error) {
    nekoboxAccount.error = errorText(error);
    throw error;
  } finally {
    nekoboxAccount.busy = false;
  }
}

export function startNekoBoxMonitoring() {
  if (!desktop || timer) return;
  void refreshNekoBoxAccount().catch((e) => {
    nekoboxAccount.error = errorText(e);
  });
  timer = setInterval(() => {
    void refreshNekoBoxAccount().catch((e) => {
      nekoboxAccount.error = errorText(e);
    });
  }, 5000);
}

export function stopNekoBoxMonitoring() {
  clearInterval(timer);
  timer = undefined;
}
