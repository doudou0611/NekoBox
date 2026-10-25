import { computed, shallowRef, watch } from 'vue';
import { useArtworkComposition } from '../stores/artworkComposition';
import { coverSource } from '../stores/library';

/** Decode before revealing a custom image; stale games and cancelled previews cannot publish. */
export function useCustomArtwork(gameId: () => string) {
  const composition = useArtworkComposition(gameId);
  const ready = shallowRef<{
    gameId: string;
    source: string;
    aspect: number;
  }>();
  watch(
    [gameId, () => composition.value.image?.path],
    (_, __, cleanup) => {
      let current = true;
      const owner = gameId();
      // Keep the same game's decoded image while a replacement is loading.
      // Clearing it here briefly exposes the automatic background between imports.
      if (ready.value?.gameId !== owner) ready.value = undefined;
      const image = composition.value.image;
      if (image) {
        const source = coverSource(image.path);
        const decoded = new Image();
        decoded.src = source;
        void decoded
          .decode()
          .then(() => {
            if (current)
              ready.value = {
                gameId: owner,
                source,
                aspect: decoded.naturalWidth / decoded.naturalHeight,
              };
          })
          .catch(() => {
            if (current) ready.value = undefined;
          });
      } else ready.value = undefined;
      cleanup(() => {
        current = false;
      });
    },
    { immediate: true },
  );
  return computed(() =>
    ready.value?.gameId === gameId() ? ready.value : undefined,
  );
}
