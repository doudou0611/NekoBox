import { reactive } from 'vue';
import { listen } from '@tauri-apps/api/event';
import { api, desktop } from './library';

export const windowClose = reactive({ open: false });
export function requestWindowClose() {
  windowClose.open = true;
}
export async function subscribeWindowClose(signal: AbortSignal) {
  if (!desktop || signal.aborted) return;
  const unlisten = await listen('app:close-requested', () => {
    if (!signal.aborted) requestWindowClose();
  });
  if (signal.aborted) {
    unlisten();
    return;
  }
  signal.addEventListener('abort', unlisten, { once: true });
  // Recover a close pressed during startup, before event registration.
  if ((await api('get_window_close_request', {})) && !signal.aborted)
    requestWindowClose();
}
