import { afterEach, beforeEach, expect, it, vi } from 'vitest';
const mock = vi.hoisted(() => ({ api: vi.fn() }));
vi.mock('./library', () => ({
  api: mock.api,
  desktop: true,
  errorText: (e: Error) => e.message,
}));
import {
  nextmoeAccount,
  beginNextMoeLogin,
  cancelNextMoeLogin,
} from './nextmoeAccount';
beforeEach(() => {
  vi.useFakeTimers();
  mock.api.mockReset();
  nextmoeAccount.busy = false;
  nextmoeAccount.flow_id = '';
  nextmoeAccount.error = '';
  nextmoeAccount.account = { status: 'signed_out', profile: null, message: '' };
});
afterEach(async () => {
  await cancelNextMoeLogin();
  vi.useRealTimers();
});
it('shows a failed authorization only once and releases the login state', async () => {
  mock.api
    .mockResolvedValueOnce({
      flow_id: 'current',
      authorization_url: 'https://account.nextmoe.com/api/v1/oauth/authorize',
      expires_in_seconds: 180,
    })
    .mockResolvedValueOnce({
      flow_id: 'current',
      status: 'failed',
      account: null,
      message: 'NextMoenagi 账户接口不存在，请更新软件后重试。',
    });
  await beginNextMoeLogin();
  await vi.advanceTimersByTimeAsync(900);
  expect(nextmoeAccount.error).toContain('账户接口不存在');
  expect(nextmoeAccount.login_message).toBe('');
  expect(nextmoeAccount.busy).toBe(false);
  expect(nextmoeAccount.flow_id).toBe('');
});
it('polls an authorized account without storing browser tokens and stops after success', async () => {
  const account = {
    status: 'authenticated',
    profile: {
      id: '2',
      username: 'hikari',
      nickname: '测试',
      avatar_url: null,
    },
    message: 'ok',
  };
  mock.api
    .mockResolvedValueOnce({
      flow_id: 'current',
      authorization_url:
        'https://account.nextmoe.com/api/v1/oauth/authorize?state=current',
      expires_in_seconds: 180,
    })
    .mockResolvedValueOnce({
      flow_id: 'current',
      status: 'completed',
      message: 'ok',
      account,
    });
  await beginNextMoeLogin();
  expect(nextmoeAccount.busy).toBe(true);
  await vi.advanceTimersByTimeAsync(900);
  expect(nextmoeAccount.account).toEqual(account);
  expect(nextmoeAccount.flow_id).toBe('');
  expect(nextmoeAccount.busy).toBe(false);
  expect(mock.api).toHaveBeenCalledTimes(2);
});
it('cancels pending consent and ignores a late response from the abandoned flow', async () => {
  let resolve!: (v: unknown) => void;
  mock.api
    .mockResolvedValueOnce({
      flow_id: 'current',
      authorization_url: 'https://account.nextmoe.com/api/v1/oauth/authorize',
      expires_in_seconds: 180,
    })
    .mockImplementationOnce(
      () =>
        new Promise((r) => {
          resolve = r;
        }),
    )
    .mockResolvedValueOnce(true);
  await beginNextMoeLogin();
  await vi.advanceTimersByTimeAsync(900);
  await cancelNextMoeLogin();
  resolve({
    status: 'completed',
    account: { status: 'authenticated', profile: { id: 99 } },
  });
  await Promise.resolve();
  expect(nextmoeAccount.account.status).toBe('signed_out');
  expect(nextmoeAccount.busy).toBe(false);
  expect(mock.api).toHaveBeenCalledWith('cancel_nextmoe_login', {
    flow_id: 'current',
  });
});
it('rejects an unexpected authorization host and releases the backend flow', async () => {
  mock.api
    .mockResolvedValueOnce({
      flow_id: 'current',
      authorization_url: 'https://evil.invalid/oidc/auth',
      expires_in_seconds: 180,
    })
    .mockResolvedValueOnce(true);
  expect(await beginNextMoeLogin()).toBeNull();
  expect(nextmoeAccount.busy).toBe(false);
  expect(nextmoeAccount.error).toContain('地址无效');
  expect(mock.api).toHaveBeenCalledWith('cancel_nextmoe_login', {
    flow_id: 'current',
  });
});

it('cancels a late begin result after the account panel was closed', async () => {
  let resolve!: (v: unknown) => void;
  mock.api
    .mockImplementationOnce(
      () =>
        new Promise((r) => {
          resolve = r;
        }),
    )
    .mockResolvedValueOnce(true);
  const beginning = beginNextMoeLogin();
  await cancelNextMoeLogin();
  resolve({
    flow_id: 'abandoned',
    authorization_url: 'https://account.nextmoe.com/api/v1/oauth/authorize',
    expires_in_seconds: 180,
  });
  expect(await beginning).toBeNull();
  expect(mock.api).toHaveBeenCalledWith('cancel_nextmoe_login', {
    flow_id: 'abandoned',
  });
  expect(nextmoeAccount.busy).toBe(false);
  expect(nextmoeAccount.flow_id).toBe('');
});
