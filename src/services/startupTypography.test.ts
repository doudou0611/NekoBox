import { afterEach, beforeEach, expect, it, vi } from 'vitest';
const state = vi.hoisted(() => ({
  load: vi.fn(),
  ensure: vi.fn(),
  apply: vi.fn(),
  settings: {
    value: {
      typography: {
        body_font_id: null as string | null,
        title_font_id: null as string | null,
      },
    },
  },
}));
vi.mock('../stores/settings', () => ({
  appSettings: state.settings,
  loadAppSettings: state.load,
}));
vi.mock('../stores/fonts', () => ({ ensureFont: state.ensure }));
vi.mock('../composables/useTypography', () => ({
  applyTypography: state.apply,
}));
import { prepareStartupTypography } from './startupTypography';
beforeEach(() => {
  vi.useFakeTimers();
  state.load.mockReset().mockResolvedValue(undefined);
  state.ensure.mockReset().mockResolvedValue(undefined);
  state.apply.mockReset();
  state.settings.value.typography = { body_font_id: null, title_font_id: null };
});
afterEach(() => vi.useRealTimers());
it('default typography starts without loading unrelated font files', async () => {
  expect(await prepareStartupTypography()).toBeNull();
  expect(state.ensure).not.toHaveBeenCalled();
  expect(state.apply).toHaveBeenCalledOnce();
  expect(vi.getTimerCount()).toBe(0);
});
it('waits for both selected faces and shares a face selected for both roles', async () => {
  state.settings.value.typography = {
    body_font_id: 'same',
    title_font_id: 'same',
  };
  let finish!: () => void;
  state.ensure.mockImplementation(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );
  const result = prepareStartupTypography();
  await vi.advanceTimersByTimeAsync(0);
  expect(state.ensure).toHaveBeenCalledExactlyOnceWith('same');
  expect(state.apply).not.toHaveBeenCalled();
  finish();
  expect(await result).toBeNull();
  expect(state.apply).toHaveBeenCalledOnce();
});
it('waits for the healthy role even if the other face fails', async () => {
  state.settings.value.typography = {
    body_font_id: 'broken',
    title_font_id: 'healthy',
  };
  let finish!: () => void;
  state.ensure.mockImplementation((id) =>
    id === 'broken'
      ? Promise.reject(new Error('bad file'))
      : new Promise<void>((resolve) => {
          finish = resolve;
        }),
  );
  const result = prepareStartupTypography();
  await vi.advanceTimersByTimeAsync(0);
  expect(state.apply).not.toHaveBeenCalled();
  finish();
  expect(await result).toContain('默认字体回退');
  expect(state.apply).toHaveBeenCalledOnce();
});
it('a stalled font cannot block startup indefinitely and late completion remains safe', async () => {
  state.settings.value.typography.body_font_id = 'slow';
  let finish!: () => void;
  state.ensure.mockImplementation(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );
  const result = prepareStartupTypography(3000);
  await vi.advanceTimersByTimeAsync(3000);
  expect(await result).toContain('先打开界面');
  finish();
  await vi.advanceTimersByTimeAsync(0);
  expect(state.apply).toHaveBeenCalledOnce();
  expect(vi.getTimerCount()).toBe(0);
});
it('settings failure still allows the app to open', async () => {
  state.load.mockRejectedValue(new Error('offline'));
  expect(await prepareStartupTypography()).toContain('默认字体');
  expect(state.ensure).not.toHaveBeenCalled();
});
