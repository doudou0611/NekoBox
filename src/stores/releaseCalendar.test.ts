import 'vue';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
const mock = vi.hoisted(() => ({ api: vi.fn() }));
vi.mock('./library', () => ({ api: mock.api, desktop: true }));
let store: typeof import('./releaseCalendar');
const snapshot = (stale = false) => ({
  items: [
    {
      remote_id: 'v17',
      title: '新作',
      date: '2026-10-21',
      cover_url: '',
      source_url: 'https://vndb.org/v17',
    },
  ],
  fetched_at: '2026-10-20T01:00:00Z',
  stale,
});
beforeEach(async () => {
  vi.resetModules();
  vi.useFakeTimers();
  mock.api.mockReset();
  store = await import('./releaseCalendar');
});
afterEach(() => vi.useRealTimers());
it('coalesces requests and uses a fresh offline cache without network refresh', async () => {
  mock.api.mockResolvedValue(snapshot());
  const first = store.loadReleaseCalendar('2026-10-20');
  expect(store.loadReleaseCalendar('2026-10-20')).toBe(first);
  await first;
  await store.loadReleaseCalendar('2026-10-20');
  expect(mock.api).toHaveBeenCalledTimes(1);
  expect(mock.api).toHaveBeenCalledWith('get_release_calendar', {
    start_date: '2026-10-20',
    cache_only: true,
  });
  expect(store.releaseCalendar.items[0]?.title).toBe('新作');
});
it('keeps stale releases on connection failure and retries after five minutes', async () => {
  mock.api
    .mockResolvedValueOnce(snapshot(true))
    .mockRejectedValueOnce(new Error('offline'));
  await store.loadReleaseCalendar('2026-10-20');
  expect(store.releaseCalendar.stale).toBe(true);
  expect(store.releaseCalendar.items).toHaveLength(1);
  await store.loadReleaseCalendar('2026-10-20');
  expect(mock.api).toHaveBeenCalledTimes(2);
  await vi.advanceTimersByTimeAsync(5 * 60 * 1000 + 1);
  mock.api.mockResolvedValue(snapshot());
  await store.loadReleaseCalendar('2026-10-20');
  expect(mock.api).toHaveBeenCalledTimes(3);
  expect(store.releaseCalendar.stale).toBe(false);
});
