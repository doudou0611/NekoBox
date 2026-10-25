import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { effectScope, nextTick, ref } from 'vue';
import { PREVIEW_GAMES } from '../preview/data';

const state = vi.hoisted(() => ({ api: vi.fn() }));
vi.mock('../stores/library', async () => {
  const { reactive } = await import('vue');
  return {
    desktop: true,
    local: reactive({ metadata_revision: 0 }),
    preview: reactive({ missing_cover: false }),
    api: state.api,
    coverSource: (path: string) => path,
  };
});
vi.mock('./useCustomArtwork', () => ({
  useCustomArtwork: () => ({ value: undefined }),
}));
vi.mock('../services/remoteImages', () => ({
  remoteImage: async (url: string) => url,
}));
import { local, preview } from '../stores/library';
import { useDetailArtwork } from './useDetailArtwork';

let scope: ReturnType<typeof effectScope>;
let decodes: Map<string, Array<{ resolve: () => void; reject: () => void }>>;
const game = (id: string) => ({
  ...PREVIEW_GAMES[0]!,
  game_id: id,
  cover_url: `portrait:${id}`,
});
async function flush() {
  for (let i = 0; i < 12; i++) await Promise.resolve();
  await nextTick();
}
async function ready(source: string) {
  await flush();
  const request = decodes.get(source)?.shift();
  expect(request, `decode ${source}`).toBeDefined();
  request!.resolve();
  await flush();
}
beforeEach(() => {
  vi.useFakeTimers();
  scope = effectScope();
  decodes = new Map();
  local.metadata_revision = 0;
  preview.missing_cover = false;
  state.api.mockReset().mockImplementation(async (_, request) => ({
    image: { path: `wide:${request.game_id}:${local.metadata_revision}` },
  }));
  vi.stubGlobal(
    'Image',
    class {
      src = '';
      get naturalWidth() {
        return this.src.startsWith('portrait:') ? 600 : 1600;
      }
      get naturalHeight() {
        return this.src.startsWith('portrait:') ? 800 : 900;
      }
      decode() {
        return new Promise<void>((resolve, reject) => {
          const requests = decodes.get(this.src) ?? [];
          requests.push({ resolve, reject: () => reject(Error('decode')) });
          decodes.set(this.src, requests);
        });
      }
    },
  );
});
afterEach(async () => {
  scope.stop();
  await flush();
  vi.clearAllTimers();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it('does not reload artwork when periodic library polling replaces unchanged game objects', async () => {
  const current = ref(game('polling'));
  const art = scope.run(() => useDetailArtwork(() => current.value))!;
  await ready('portrait:polling');
  await ready('wide:polling:0');
  const frame = art.artwork.value;
  const timer = setInterval(() => {
    current.value = {
      ...current.value,
      duration_minutes: current.value.duration_minutes + 1,
    };
  }, 20_000);
  await vi.advanceTimersByTimeAsync(60_000);
  clearInterval(timer);
  expect(art.artwork.value).toBe(frame);
  expect(art.settled.value).toBe(true);
  expect(art.pending.value).toBe(false);
  expect(state.api).toHaveBeenCalledTimes(1);
  expect([...decodes.values()].flat()).toHaveLength(0);
});

it('retains the decoded frame during a real metadata reload and a failed retry', async () => {
  const current = ref(game('metadata'));
  const art = scope.run(() => useDetailArtwork(() => current.value))!;
  await ready('portrait:metadata');
  await ready('wide:metadata:0');
  const frame = art.artwork.value;
  local.metadata_revision++;
  await flush();
  expect(art.artwork.value).toBe(frame);
  expect(art.settled.value).toBe(true);
  expect(art.pending.value).toBe(true);
  await ready('portrait:metadata');
  expect(art.artwork.value).toBe(frame);
  await ready('wide:metadata:1');
  expect(art.artwork.value?.source).toBe('wide:metadata:1');
  state.api.mockRejectedValueOnce(Error('offline'));
  local.metadata_revision++;
  await ready('portrait:metadata');
  expect(art.artwork.value?.source).toBe('wide:metadata:1');
  expect(art.pending.value).toBe(false);
});

it('isolates delayed results across games and clears an intentionally missing image', async () => {
  const current = ref(game('old'));
  const art = scope.run(() => useDetailArtwork(() => current.value))!;
  await flush();
  current.value = game('new');
  expect(art.artwork.value).toBeUndefined();
  await ready('portrait:old');
  await ready('wide:old:0');
  expect(art.artwork.value).toBeUndefined();
  await ready('portrait:new');
  await ready('wide:new:0');
  expect(art.artwork.value?.game_id).toBe('new');
  preview.missing_cover = true;
  await flush();
  expect(art.artwork.value).toBeUndefined();
  expect(art.portrait.value).toBe('');
  expect(art.settled.value).toBe(true);
});

it('settles to a portrait when no background is available and ignores decoding after disposal', async () => {
  state.api.mockResolvedValue({ image: null });
  const current = ref(game('portrait-only'));
  const art = scope.run(() => useDetailArtwork(() => current.value))!;
  await ready('portrait:portrait-only');
  expect(art.artwork.value?.landscape).toBe(false);
  expect(art.settled.value).toBe(true);
  expect(art.pending.value).toBe(false);
  current.value = game('disposed');
  await flush();
  scope.stop();
  await ready('portrait:disposed');
  expect(art.artwork.value).toBeUndefined();
});
