import { beforeEach, expect, it, vi } from 'vitest';
import {
  startup,
  beginStartup,
  setStartupPhase,
  failStartup,
  finishStartup,
  cancelStartup,
  setStartupRetry,
  retryStartup,
} from './startup';
beforeEach(() => cancelStartup());
it('keeps the cover on a failed first read and retries only on request', () => {
  const retry = vi.fn();
  beginStartup();
  setStartupPhase('library');
  setStartupRetry(retry);
  failStartup('database unavailable');
  finishStartup();
  expect(startup.active).toBe(true);
  expect(startup.error).toBe('database unavailable');
  expect(retry).not.toHaveBeenCalled();
  retryStartup();
  expect(startup.phase).toBe('library');
  expect(startup.error).toBe('');
  expect(retry).toHaveBeenCalledOnce();
  retryStartup();
  expect(retry).toHaveBeenCalledOnce();
  finishStartup();
  expect(startup.active).toBe(false);
  failStartup('background error');
  expect(startup.error).toBe('');
});
it('duplicate-instance cancellation removes startup and its retry callback', () => {
  const retry = vi.fn();
  beginStartup();
  setStartupRetry(retry);
  cancelStartup();
  retryStartup();
  expect(startup.active).toBe(false);
  expect(retry).not.toHaveBeenCalled();
});
