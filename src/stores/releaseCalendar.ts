import { reactive } from 'vue';
import { api, desktop } from './library';
import type { ReleaseCalendar } from '../types/home';
export const releaseCalendar = reactive<ReleaseCalendar>({
  items: [],
  fetched_at: null,
  stale: true,
});
let request: Promise<void> | undefined;
let day = '';
let attempted = 0;
export function loadReleaseCalendar(start_date: string): Promise<void> {
  if (!desktop) return Promise.resolve();
  if (request)
    return day === start_date
      ? request
      : request.then(() => loadReleaseCalendar(start_date));
  if (day === start_date && Date.now() - attempted < 6 * 60 * 60 * 1000)
    return Promise.resolve();
  day = start_date;
  attempted = Date.now();
  request = (async () => {
    try {
      const cached = await api('get_release_calendar', {
        start_date,
        cache_only: true,
      });
      Object.assign(releaseCalendar, cached);
      if (cached.stale)
        Object.assign(
          releaseCalendar,
          await api('get_release_calendar', { start_date }),
        );
    } catch {
      // Keep any offline snapshot and existing library anniversaries. A failed
      // public feed is never a homepage error and is retried on a later visit.
      attempted = Date.now() - 6 * 60 * 60 * 1000 + 5 * 60 * 1000;
    } finally {
      request = undefined;
    }
  })();
  return request;
}
