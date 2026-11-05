import { beforeEach, expect, it, vi } from 'vitest';

const library = vi.hoisted(() => ({ api: vi.fn(), refreshLibrary: vi.fn() }));
vi.mock('./library', () => ({
  desktop: true,
  ...library,
  errorText: String,
}));

beforeEach(() => {
  vi.resetModules();
  vi.clearAllMocks();
});

it('shows restored metadata while pictures are still pending without reporting full success', async () => {
  library.api.mockResolvedValue({
    user: { id: 'fixture' },
    status: {
      phase: 'media_pending',
      running: false,
      last_sync_at: null,
      last_applied_at: '2026-11-05T01:00:00Z',
      pending_uploads: 0,
    },
  });
  const { refreshNekoBoxAccount, nekoboxAccount } =
    await import('./nekoboxAccount');
  await refreshNekoBoxAccount();
  expect(library.refreshLibrary).toHaveBeenCalledOnce();
  expect(nekoboxAccount.view?.status.last_sync_at).toBeNull();
  expect(nekoboxAccount.view?.status.phase).toBe('media_pending');
  await refreshNekoBoxAccount();
  expect(library.refreshLibrary).toHaveBeenCalledOnce();
});
