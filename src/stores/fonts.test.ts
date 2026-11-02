import { beforeEach, afterEach, expect, it, vi } from 'vitest';
import type { UserFont } from '../types/fonts';
const state = vi.hoisted(() => ({
  api: vi.fn(),
  load: vi.fn(),
  add: vi.fn(),
  remove: vi.fn(),
  settings: {
    value: {
      typography: {
        body_font_id: null as string | null,
        title_font_id: null as string | null,
        text_scale: 100,
        body_weight: 400,
        title_weight: 500,
      },
    },
  },
}));
vi.mock('./library', () => ({ desktop: true, api: state.api }));
vi.mock('./settings', () => ({ appSettings: state.settings }));
vi.mock('@tauri-apps/api/core', () => ({
  convertFileSrc: (name: string) => `http://userfont.localhost/${name}`,
}));
const font: UserFont = {
  id: 'a'.repeat(64),
  filename: `${'a'.repeat(64)}.ttf`,
  name: 'Demo',
  family: 'Demo',
  format: 'TTF',
  weight: 400,
  weight_range: null,
  size_bytes: 400,
  imported_at: '2026-10-12',
};
let store: typeof import('./fonts');
beforeEach(async () => {
  vi.resetModules();
  state.api.mockReset();
  state.load.mockReset();
  state.add.mockReset();
  state.remove.mockReset();
  state.load.mockResolvedValue(undefined);
  state.settings.value.typography = {
    body_font_id: null,
    title_font_id: null,
    text_scale: 100,
    body_weight: 400,
    title_weight: 500,
  };
  state.api.mockResolvedValue([font]);
  vi.stubGlobal('document', {
    createElement: () => ({}),
    fonts: { add: state.add, delete: state.remove },
  });
  vi.stubGlobal(
    'FontFace',
    class {
      family: string;
      constructor(family: string) {
        this.family = family;
      }
      async load() {
        await state.load();
        return this;
      }
    },
  );
  store = await import('./fonts');
});
afterEach(() => vi.unstubAllGlobals());
it('concurrent requests share one load and document registration', async () => {
  await Promise.all([store.ensureFont(font.id), store.ensureFont(font.id)]);
  expect(state.api).toHaveBeenCalledTimes(1);
  expect(state.load).toHaveBeenCalledTimes(1);
  expect(state.add).toHaveBeenCalledTimes(1);
  expect(store.fontLibrary.ready.has(font.id)).toBe(true);
});
it('failed font loading stays recoverable without registering a broken face', async () => {
  state.load.mockRejectedValueOnce(new Error('bad font'));
  await expect(store.ensureFont(font.id)).rejects.toThrow('加载失败');
  expect(state.add).not.toHaveBeenCalled();
  expect(store.fontLibrary.ready.has(font.id)).toBe(false);
  await store.ensureFont(font.id);
  expect(store.fontLibrary.ready.has(font.id)).toBe(true);
  expect(store.fontLibrary.failures[font.id]).toBeUndefined();
});
it('deleting a selected font removes its loaded face and keeps other typography choices', async () => {
  await store.ensureFont(font.id);
  state.settings.value.typography.body_font_id = font.id;
  state.api.mockResolvedValueOnce({
    fonts: [],
    typography: {
      body_font_id: null,
      title_font_id: null,
      text_scale: 130,
      body_weight: 600,
      title_weight: 700,
    },
  });
  await store.deleteFont(font.id);
  expect(store.fontLibrary.fonts).toEqual([]);
  expect(state.remove).toHaveBeenCalledTimes(1);
  expect(state.settings.value.typography.body_font_id).toBeNull();
  expect(state.settings.value.typography.text_scale).toBe(130);
  expect(state.settings.value.typography.body_weight).toBe(600);
});
it('a font deleted while loading cannot register itself afterward', async () => {
  let finish!: () => void;
  state.load.mockImplementationOnce(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );
  const loading = store.ensureFont(font.id);
  await vi.waitFor(() => expect(state.load).toHaveBeenCalledTimes(1));
  state.api.mockResolvedValueOnce({
    fonts: [],
    typography: state.settings.value.typography,
  });
  await store.deleteFont(font.id);
  finish();
  await loading;
  expect(state.add).not.toHaveBeenCalled();
  expect(store.fontLibrary.ready.has(font.id)).toBe(false);
});
it('importing a missing synced selection activates it without changing the selection', async () => {
  state.settings.value.typography.body_font_id = font.id;
  state.api.mockResolvedValueOnce([]);
  await expect(store.ensureFont(font.id)).rejects.toThrow('暂时不可用');
  await store.importFontPath('/fixture/original.ttf');
  expect(store.fontLibrary.ready.has(font.id)).toBe(true);
  expect(state.settings.value.typography.body_font_id).toBe(font.id);
  expect(state.add).toHaveBeenCalledTimes(1);
});
