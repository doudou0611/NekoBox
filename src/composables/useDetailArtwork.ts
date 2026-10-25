import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue';
import { useCustomArtwork } from './useCustomArtwork';
import { api, coverSource, desktop, local, preview } from '../stores/library';
import { remoteImage } from '../services/remoteImages';
import type { PreviewGame } from '../preview/data';
export interface DetailArtwork {
  game_id: string;
  source: string;
  aspect: number;
  landscape: boolean;
}
const images = new Map<string, Promise<DetailArtwork | undefined>>();
async function decode(game_id: string, source: string): Promise<DetailArtwork> {
  const image = new Image();
  image.src = source;
  await image.decode();
  const aspect = image.naturalWidth / image.naturalHeight;
  return { game_id, source, aspect, landscape: aspect >= 1.35 };
}
function background(game: PreviewGame) {
  const key = JSON.stringify([
    game.game_id,
    game.cover_url,
    local.metadata_revision,
  ]);
  let request = images.get(key);
  if (!request) {
    request = (async () => {
      for (const cache_only of [true, false]) {
        const result = await api('get_showroom_art', {
          game_id: game.game_id,
          cache_only,
        });
        if (result.image) {
          const art = await decode(
            game.game_id,
            coverSource(result.image.path),
          );
          if (art.landscape) return art;
        }
      }
    })()
      .catch(() => undefined)
      .finally(() => images.delete(key));
    images.set(key, request);
  }
  return request;
}
export function useDetailArtwork(game: () => PreviewGame | undefined) {
  const artwork = shallowRef<DetailArtwork>();
  const customArtwork = useCustomArtwork(() => game()?.game_id ?? '');
  const portrait = ref('');
  const pending = ref(false);
  const settled = ref(false);
  let revision = 0;
  watch(
    [
      () => game()?.game_id,
      () => game()?.cover_url,
      () => preview.missing_cover,
      () => local.metadata_revision,
    ],
    (_, __, cleanup) => {
      const owner = ++revision;
      let current = true;
      const owns = () => current && owner === revision;
      const entry = game();
      if (!entry || preview.missing_cover) {
        artwork.value = undefined;
        portrait.value = '';
        pending.value = false;
        settled.value = true;
        return;
      }
      // Routine library polling replaces game objects, not their artwork. Watch
      // scalar identities above and retain this game's decoded frame on refresh.
      if (artwork.value?.game_id !== entry.game_id) {
        artwork.value = undefined;
        portrait.value = '';
        settled.value = false;
      }
      pending.value = true;
      const cover = remoteImage(entry.cover_url)
        .then((source) => decode(entry.game_id, source))
        .then((art) => {
          if (!owns()) return;
          portrait.value = art.source;
          if (!artwork.value?.landscape || !desktop) artwork.value = art;
        })
        .catch(() => {});
      // Portrait decode and the shared local landscape cache are independent.
      const wide = desktop
        ? background(entry).then((art) => {
            if (owns() && art) artwork.value = art;
          })
        : cover;
      const timer = setTimeout(() => {
        if (owns()) {
          pending.value = false;
          settled.value = true;
        }
      }, 7000);
      void Promise.allSettled([cover, wide]).then(() => {
        if (owns()) {
          clearTimeout(timer);
          pending.value = false;
          settled.value = true;
        }
      });
      cleanup(() => {
        current = false;
        clearTimeout(timer);
      });
    },
    { immediate: true },
  );
  onScopeDispose(() => revision++);
  const displayed = computed(() => {
    const entry = game();
    const custom = customArtwork.value;
    return entry && custom
      ? {
          game_id: entry.game_id,
          source: custom.source,
          aspect: custom.aspect,
          landscape: true,
        }
      : artwork.value?.game_id === entry?.game_id
        ? artwork.value
        : undefined;
  });
  return { artwork: displayed, portrait, pending, settled };
}
