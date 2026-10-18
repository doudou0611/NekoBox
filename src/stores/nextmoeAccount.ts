import { localizeAvatar } from '../services/remoteImages';
import { reactive } from 'vue';
import { api, desktop, errorText } from './library';
import type { NextMoeAccount } from '../types/accounts';
export const nextmoeAccount = reactive({
  account: {
    status: 'signed_out',
    profile: null,
    message: '连接 NextMoe 账户，使用个人授权读取鲲 Galgame 资料。',
  } as NextMoeAccount,
  busy: false,
  error: '',
  avatar_failed: false,
  flow_id: '',
  login_message: '',
});
let timer: ReturnType<typeof setTimeout> | undefined;
let deadline = 0;
let loginGeneration = 0;
let startingLogin = false;
async function update(operation: () => Promise<NextMoeAccount>) {
  if (!desktop || nextmoeAccount.busy) return;
  nextmoeAccount.busy = true;
  nextmoeAccount.error = '';
  nextmoeAccount.login_message = '';
  try {
    nextmoeAccount.account = await localizeAvatar(await operation());
    nextmoeAccount.avatar_failed = false;
  } catch (cause) {
    nextmoeAccount.error = errorText(cause);
  } finally {
    nextmoeAccount.busy = false;
  }
}
export async function refreshNextMoeAccount() {
  await update(() => api('nextmoe_account', {}));
}
export async function logoutNextMoeAccount() {
  await cancelNextMoeLogin();
  await update(() => api('logout_nextmoe', {}));
}
async function poll(flow_id: string) {
  if (nextmoeAccount.flow_id !== flow_id) return;
  try {
    if (Date.now() > deadline) {
      await cancelNextMoeLogin();
      nextmoeAccount.error = '登录超时，请重新打开官方授权。';
      return;
    }
    const state = await api('poll_nextmoe_login', { flow_id });
    if (nextmoeAccount.flow_id !== flow_id) return;
    nextmoeAccount.login_message = state.message;
    if (state.status === 'pending') {
      timer = setTimeout(() => void poll(flow_id), 900);
      return;
    }
    if (state.status === 'completed' && state.account) {
      const account = await localizeAvatar(state.account);
      if (nextmoeAccount.flow_id !== flow_id) return;
      nextmoeAccount.account = account;
      nextmoeAccount.avatar_failed = false;
    } else if (state.status === 'failed') {
      nextmoeAccount.login_message = '';
      nextmoeAccount.error = state.message;
    }
    nextmoeAccount.flow_id = '';
    nextmoeAccount.busy = false;
  } catch (cause) {
    if (nextmoeAccount.flow_id === flow_id) {
      await cancelNextMoeLogin();
      nextmoeAccount.error = errorText(cause);
    }
  }
}
export async function beginNextMoeLogin(): Promise<string | null> {
  if (!desktop || nextmoeAccount.busy) return null;
  const generation = ++loginGeneration;
  startingLogin = true;
  nextmoeAccount.busy = true;
  nextmoeAccount.error = '';
  nextmoeAccount.login_message = '正在打开官方授权…';
  try {
    const result = await api('begin_nextmoe_login', {});
    if (generation !== loginGeneration) {
      await api('cancel_nextmoe_login', { flow_id: result.flow_id }).catch(
        () => {},
      );
      return null;
    }
    startingLogin = false;
    nextmoeAccount.flow_id = result.flow_id;
    const url = new URL(result.authorization_url);
    if (
      url.protocol !== 'https:' ||
      url.hostname !== 'account.nextmoe.com' ||
      url.pathname !== '/api/v1/oauth/authorize' ||
      url.username ||
      url.password
    )
      throw new Error('官方授权地址无效。');
    deadline = Date.now() + result.expires_in_seconds * 1000;
    timer = setTimeout(() => void poll(result.flow_id), 900);
    return result.authorization_url;
  } catch (cause) {
    if (generation !== loginGeneration) return null;
    await cancelNextMoeLogin();
    nextmoeAccount.busy = false;
    nextmoeAccount.error = errorText(cause);
    return null;
  }
}
export async function cancelNextMoeLogin() {
  if (!startingLogin && !nextmoeAccount.flow_id) return;
  loginGeneration++;
  startingLogin = false;
  if (timer) clearTimeout(timer);
  const flow_id = nextmoeAccount.flow_id;
  nextmoeAccount.flow_id = '';
  nextmoeAccount.busy = false;
  nextmoeAccount.login_message = '已取消登录。';
  if (flow_id) {
    await api('cancel_nextmoe_login', { flow_id }).catch(() => {});
  }
}
