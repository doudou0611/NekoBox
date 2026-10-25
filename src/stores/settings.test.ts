import { beforeEach, expect, it, vi } from 'vitest';
import { DEFAULT_SETTINGS } from '../types/settings';
const state = vi.hoisted(() => ({ desktop: true, api: vi.fn() }));
vi.mock('./library', () => ({
  get desktop() {
    return state.desktop;
  },
  api: state.api,
}));
let store: typeof import('./settings');
beforeEach(async () => {
  vi.resetModules();
  state.desktop = true;
  state.api.mockReset();
  store = await import('./settings');
});
it('loads legacy preferences with an empty sidebar order', async () => {
  state.api.mockResolvedValue({ theme: 'dark' });
  await store.loadAppSettings();
  expect(store.appSettings.value.sidebar_game_order).toEqual({});
  expect(store.appSettings.value.theme).toBe('dark');
  expect(store.appSettings.value.gallery_columns).toBe(5);
  expect(store.appSettings.value.close_behavior).toBe('ask');
  expect(store.appSettings.value.detail_layout).toBe('poster');
  expect(store.appSettings.value.typography.text_scale).toBe(100);
  expect(store.appSettings.value.typography.body_font_id).toBeNull();
  expect(store.appSettings.value.primary_title_language).toBe('japanese');
  expect(store.appSettings.value.secondary_title_language).toBe('chinese');
});
it('queued order and theme writes retain each other and survive reloading settings', async () => {
  let saved = structuredClone(DEFAULT_SETTINGS);
  state.api.mockImplementation(async (command, value) => {
    if (command === 'save_app_settings')
      saved = JSON.parse(JSON.stringify(value));
    return structuredClone(saved);
  });
  await store.loadAppSettings();
  const before = { ...store.appSettings.value };
  await Promise.all([
    store.saveAppSettings(
      { ...before, sidebar_game_order: { favorites: ['b', 'a'] } },
      ['sidebar_game_order'],
    ),
    store.saveAppSettings({ ...before, theme: 'dark' }, ['theme']),
    store.saveAppSettings({ ...before, gallery_columns: 9 }, [
      'gallery_columns',
    ]),
    store.saveAppSettings({ ...before, close_behavior: 'tray' }, [
      'close_behavior',
    ]),
    store.saveAppSettings(
      { ...before, typography: { ...before.typography, text_scale: 130 } },
      ['typography'],
    ),
  ]);
  expect(saved.theme).toBe('dark');
  expect(saved.close_behavior).toBe('tray');
  expect(saved.typography.text_scale).toBe(130);
  expect(saved.gallery_columns).toBe(9);
  expect(saved.sidebar_game_order.favorites).toEqual(['b', 'a']);
  store.appSettings.loaded = false;
  await store.loadAppSettings();
  expect(store.appSettings.value.gallery_columns).toBe(9);
  expect(store.appSettings.value.sidebar_game_order.favorites).toEqual([
    'b',
    'a',
  ]);
});
it('preview saves can copy nested reactive order maps while changing another preference', async () => {
  state.desktop = false;
  await store.saveAppSettings(
    {
      ...store.appSettings.value,
      sidebar_game_order: { favorites: ['b', 'a'] },
    },
    ['sidebar_game_order'],
  );
  await store.saveAppSettings({ ...store.appSettings.value, theme: 'dark' }, [
    'theme',
  ]);
  expect(store.appSettings.value.sidebar_game_order.favorites).toEqual([
    'b',
    'a',
  ]);
  expect(state.api).not.toHaveBeenCalled();
});

it('detail layout survives queued unrelated saves and a subsequent settings load', async () => {
  let saved = structuredClone(DEFAULT_SETTINGS);
  state.api.mockImplementation(async (command, value) => {
    if (command === 'save_app_settings')
      saved = JSON.parse(JSON.stringify(value));
    return structuredClone(saved);
  });
  await store.loadAppSettings();
  const before = { ...store.appSettings.value };
  await Promise.all([
    store.saveAppSettings({ ...before, detail_layout: 'cover' }, [
      'detail_layout',
    ]),
    store.saveAppSettings({ ...before, theme: 'dark' }, ['theme']),
  ]);
  store.appSettings.loaded = false;
  await store.loadAppSettings();
  expect(store.appSettings.value.detail_layout).toBe('cover');
  expect(store.appSettings.value.theme).toBe('dark');
  expect(store.appSettings.value.startup_page).toBe('home');
});
it('an unsupported stored layout falls back to the existing poster page', async () => {
  state.api.mockResolvedValue({ detail_layout: 'unknown' });
  await store.loadAppSettings();
  expect(store.appSettings.value.detail_layout).toBe('poster');
});

it('per-game compositions merge with queued unrelated settings and survive reload/reset', async () => {
  let saved = structuredClone(DEFAULT_SETTINGS);
  state.api.mockImplementation(async (command, value) => {
    if (command === 'save_app_settings')
      saved = JSON.parse(JSON.stringify(value));
    return structuredClone(saved);
  });
  await store.loadAppSettings();
  await Promise.all([
    store.saveArtworkComposition('a', { x: 0, y: 75, zoom: 1.4, fit: 'cover' }),
    store.saveArtworkComposition('b', {
      x: 50,
      y: 20,
      zoom: 1.2,
      fit: 'contain',
    }),
    store.saveAppSettings({ ...store.appSettings.value, theme: 'dark' }, [
      'theme',
    ]),
  ]);
  store.appSettings.loaded = false;
  await store.loadAppSettings();
  expect(store.appSettings.value.artwork_compositions).toEqual({
    a: { x: 0, y: 75, zoom: 1.4, fit: 'cover' },
    b: { x: 50, y: 20, zoom: 1.2, fit: 'contain' },
  });
  expect(saved.theme).toBe('dark');
  await store.saveArtworkComposition('a');
  expect(saved.artwork_compositions.a).toBeUndefined();
  expect(saved.artwork_compositions.b.zoom).toBe(1.2);
});

it('custom image receipts survive settings reload and unrelated preferences', async () => {
  let saved = structuredClone(DEFAULT_SETTINGS);
  state.api.mockImplementation(async (command, value) => {
    if (command === 'save_app_settings')
      saved = JSON.parse(JSON.stringify(value));
    return structuredClone(saved);
  });
  await store.loadAppSettings();
  const image = { path: `covers/${'a'.repeat(64)}.png`, aspect: 16 / 9 };
  await Promise.all([
    store.saveArtworkComposition('a', { x: 100, y: 50, zoom: 1, image }),
    store.saveAppSettings({ ...store.appSettings.value, theme: 'dark' }, [
      'theme',
    ]),
  ]);
  store.appSettings.loaded = false;
  await store.loadAppSettings();
  expect(store.appSettings.value.artwork_compositions.a.image).toEqual(image);
  expect(store.appSettings.value.theme).toBe('dark');
});
