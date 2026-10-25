import { beforeEach, expect, it, vi } from 'vitest';
const state = vi.hoisted(() => ({ save: vi.fn() }));
vi.mock('./settings', () => ({
  appSettings: { value: { artwork_compositions: {} } },
  saveArtworkComposition: (...args: unknown[]) => state.save(...args),
}));
import {
  discardComposition,
  persistComposition,
  previewComposition,
  useArtworkComposition,
} from './artworkComposition';
beforeEach(() => {
  state.save.mockReset();
  discardComposition('a');
});
it('an earlier save cannot clear a newly opened preview for the same game', async () => {
  let finish!: () => void;
  state.save.mockReturnValue(
    new Promise<void>((resolve) => (finish = resolve)),
  );
  const before = { x: 10, y: 50, zoom: 1 };
  previewComposition('a', before);
  const saving = persistComposition('a', before);
  discardComposition('a');
  previewComposition('a', { x: 70, y: 50, zoom: 1.4 });
  finish();
  await saving;
  expect(useArtworkComposition(() => 'a').value.x).toBe(70);
});
it('clears its own submitted draft and preserves it when saving fails', async () => {
  const value = { x: 10, y: 50, zoom: 1 };
  previewComposition('a', value);
  state.save.mockRejectedValueOnce(Error('save'));
  await expect(persistComposition('a', value)).rejects.toThrow('save');
  expect(useArtworkComposition(() => 'a').value.x).toBe(10);
  state.save.mockResolvedValueOnce(undefined);
  await persistComposition('a', value);
  expect(useArtworkComposition(() => 'a').value.x).toBe(100);
});
