import 'vue';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
const mock = vi.hoisted(() => ({ api: vi.fn(), refreshLibrary: vi.fn() }));
vi.mock('./library', () => ({
  api: mock.api,
  desktop: true,
  refreshLibrary: mock.refreshLibrary,
  errorText: (error: Error) => error.message,
}));
vi.mock('./metadataSources', () => ({
  metadataConfig: () => ({}),
  metadataSources: { loaded: true },
}));
let store: typeof import('./metadataRefresh');
let operations: typeof import('./operations');
const config = {
  sources: [{ provider: 'vndb' as const, enabled: true }],
  scraper: 'vndb' as const,
  source_timeouts: {},
  field_orders: {},
};
function state(status = 'running') {
  return {
    task_id: 'job-1',
    config,
    items: [],
    status,
    total: 3,
    processed: 0,
    succeeded: 0,
    skipped: 0,
    failed: 0,
    current: '作品 A',
    messages: [],
  };
}
beforeEach(async () => {
  vi.resetModules();
  vi.useFakeTimers();
  vi.stubGlobal('document', { hidden: false });
  mock.api.mockReset();
  mock.refreshLibrary.mockReset();
  mock.refreshLibrary.mockResolvedValue(undefined);
  store = await import('./metadataRefresh');
  operations = await import('./operations');
});
afterEach(() => {
  vi.clearAllTimers();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});
it('minimizing keeps polling and task center reopens the same job', async () => {
  mock.api.mockResolvedValue(state());
  await store.startMetadataRefresh(config, ['a', 'b', 'c']);
  expect(mock.api).toHaveBeenCalledWith('start_metadata_refresh', {
    confirmed: true,
    config,
    game_ids: ['a', 'b', 'c'],
  });
  store.metadataRefresh.open = false;
  await vi.advanceTimersByTimeAsync(1100);
  expect(mock.api).toHaveBeenCalledWith('get_metadata_refresh', {});
  expect(operations.operations).toHaveLength(1);
  operations.operations[0]!.open_details!();
  expect(store.metadataRefresh.open).toBe(true);
  expect(store.metadataRefresh.view).toBe('task');
});
it('a transient polling failure retries and final library refresh happens once', async () => {
  mock.api
    .mockResolvedValueOnce(state())
    .mockRejectedValueOnce(new Error('暂时断开'));
  await store.startMetadataRefresh(config, ['a']);
  await vi.advanceTimersByTimeAsync(100);
  expect(store.metadataRefresh.error).toBe('暂时断开');
  mock.api.mockResolvedValue({
    ...state('completed'),
    processed: 3,
    succeeded: 2,
    failed: 1,
    current: null,
  });
  await vi.advanceTimersByTimeAsync(3000);
  expect(operations.operations[0]!.status).toBe('failed');
  expect(mock.refreshLibrary).toHaveBeenCalledTimes(1);
  await store.pollMetadataRefresh();
  expect(mock.refreshLibrary).toHaveBeenCalledTimes(1);
});
it('a late old poll cannot replace a newly started task', async () => {
  let resolve!: (value: ReturnType<typeof state>) => void;
  mock.api.mockImplementation((command) =>
    command === 'get_metadata_refresh'
      ? new Promise((done) => {
          resolve = done;
        })
      : Promise.resolve({ ...state(), task_id: 'job-2' }),
  );
  const old = store.pollMetadataRefresh();
  await store.startMetadataRefresh(config, ['b']);
  resolve(state('completed'));
  await old;
  expect(store.metadataRefresh.state?.task_id).toBe('job-2');
  expect(operations.operations).toHaveLength(1);
});
it('cancel requests keep cancelling work attached until backend completion', async () => {
  mock.api
    .mockResolvedValueOnce(state())
    .mockResolvedValueOnce(true)
    .mockResolvedValueOnce(state('cancelling'));
  await store.startMetadataRefresh(config, ['a']);
  await store.cancelMetadataRefresh();
  expect(store.refreshIsActive()).toBe(true);
  expect(operations.operations[0]!.status).toBe('running');
  expect(operations.operations[0]!.message).toContain('正在停止');
  mock.api.mockResolvedValue(state('cancelled'));
  await vi.advanceTimersByTimeAsync(1000);
  expect(operations.operations[0]!.status).toBe('cancelled');
  expect(operations.operations[0]!.cancel).toBeUndefined();
});
