import { beforeEach, expect, it, vi } from 'vitest';
import { createPreviewGames } from '../preview/data';
import { DEFAULT_SETTINGS } from '../types/settings';
const state = vi.hoisted(() => ({
  settings: { value: {} as typeof DEFAULT_SETTINGS },
  save: vi.fn(),
  load: vi.fn(),
}));
vi.mock('../stores/library', () => ({ query: (value: object) => value }));
vi.mock('../stores/settings', () => ({
  appSettings: state.settings,
  loadAppSettings: state.load,
  saveAppSettings: state.save,
}));
import { orderGallery, saveGalleryOrder, galleryMode } from './galleryOrder';
beforeEach(() => {
  vi.resetAllMocks();
  state.settings.value = structuredClone(DEFAULT_SETTINGS);
  state.save.mockImplementation(async (value) => {
    state.settings.value = value;
  });
});
it('keeps scopes independent, preserves preceding writes and appends new members', async () => {
  const games = createPreviewGames();
  const ids = games.map((game) => game.game_id).reverse();
  await Promise.all([
    saveGalleryOrder('group:a', 'manual', ids),
    saveGalleryOrder('group:b', 'title'),
  ]);
  expect(orderGallery(games, 'group:a').map((game) => game.game_id)).toEqual(
    ids,
  );
  expect(galleryMode('group:b')).toBe('title');
  expect(
    orderGallery(games, 'system:all').map((game) => game.game_id),
  ).not.toEqual(ids);
  const next = {
    ...games[0]!,
    game_id: 'new',
    added_order: Number.MAX_SAFE_INTEGER,
  };
  expect(
    orderGallery([...games.slice(1), next], 'group:a').at(-1)?.game_id,
  ).toBe('new');
  expect(state.settings.value.theme).toBe(DEFAULT_SETTINGS.theme);
});
it('survives persistence failure without changing the displayed sort', async () => {
  state.save.mockRejectedValueOnce(new Error('disk failed'));
  await expect(saveGalleryOrder('group:a', 'title')).rejects.toThrow(
    'disk failed',
  );
  expect(galleryMode('group:a')).toBe('recent');
  await saveGalleryOrder('group:a', 'oldest');
  const games = orderGallery(createPreviewGames(), 'group:a');
  expect(games[0]!.added_order).toBe(
    Math.min(...games.map((game) => game.added_order)),
  );
});
