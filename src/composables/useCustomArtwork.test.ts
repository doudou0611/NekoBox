import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { effectScope, nextTick, ref, type Ref } from 'vue';
import type { ArtworkComposition } from '../services/artworkComposition';
const state = vi.hoisted(() => ({ composition: () => ({}) as unknown }));
vi.mock('../stores/artworkComposition', () => ({
  useArtworkComposition: () => state.composition(),
}));
vi.mock('../stores/library', () => ({ coverSource: (path: string) => path }));
import { useCustomArtwork } from './useCustomArtwork';
let composition: Ref<ArtworkComposition>;
let pending: Map<string, { resolve: () => void; reject: () => void }>;
const scope = () => effectScope();
let currentScope: ReturnType<typeof scope>;
beforeEach(() => {
  composition = ref({ x: 100, y: 50, zoom: 1 });
  state.composition = () => composition;
  pending = new Map();
  currentScope = scope();
  vi.stubGlobal(
    'Image',
    class {
      src = '';
      naturalWidth = 1600;
      naturalHeight = 900;
      decode() {
        return new Promise<void>((resolve, reject) => {
          pending.set(this.src, {
            resolve,
            reject: () => reject(Error('decode')),
          });
        });
      }
    },
  );
});
afterEach(() => {
  currentScope.stop();
  vi.unstubAllGlobals();
});
function image(path: string) {
  composition.value = { ...composition.value, image: { path, aspect: 16 / 9 } };
}
async function ready(path: string) {
  pending.get(path)!.resolve();
  await Promise.resolve();
  await nextTick();
}
it('keeps the decoded image until its replacement is ready, without automatic-background flashes', async () => {
  image('first');
  const art = currentScope.run(() => useCustomArtwork(() => 'a'))!;
  await ready('first');
  image('second');
  await nextTick();
  expect(art.value?.source).toBe('first');
  await ready('second');
  expect(art.value?.source).toBe('second');
  composition.value.zoom = 1.5;
  await nextTick();
  expect(pending.size).toBe(2);
});
it('never publishes the previous game or a cancelled replacement', async () => {
  const owner = ref('a');
  image('first');
  const art = currentScope.run(() => useCustomArtwork(() => owner.value))!;
  await ready('first');
  image('stale');
  await nextTick();
  owner.value = 'b';
  image('next-game');
  expect(art.value).toBeUndefined();
  await nextTick();
  await ready('stale');
  expect(art.value).toBeUndefined();
  await ready('next-game');
  expect(art.value?.gameId).toBe('b');
  composition.value = { x: 100, y: 50, zoom: 1 };
  await nextTick();
  expect(art.value).toBeUndefined();
});
it('falls back if an imported file is missing and ignores completion after unmount', async () => {
  image('missing');
  const art = currentScope.run(() => useCustomArtwork(() => 'a'))!;
  pending.get('missing')!.reject();
  await Promise.resolve();
  await Promise.resolve();
  expect(art.value).toBeUndefined();
  image('late');
  await nextTick();
  currentScope.stop();
  await ready('late');
  expect(art.value).toBeUndefined();
});
