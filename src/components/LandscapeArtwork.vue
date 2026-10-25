<script setup lang="ts">
import { computed } from 'vue';
import { useArtworkComposition } from '../stores/artworkComposition';
import {
  normalizeComposition,
  type ArtworkComposition,
} from '../services/artworkComposition';
const props = defineProps<{
  gameId: string;
  source: string;
  aspect: number;
  composition?: ArtworkComposition;
}>();
const saved = useArtworkComposition(() => props.gameId);
const composition = computed(() =>
  normalizeComposition(props.composition ?? saved.value),
);
const style = computed(() => {
  const value = composition.value;
  return {
    '--art-aspect':
      Number.isFinite(props.aspect) && props.aspect > 0 ? props.aspect : 16 / 9,
    '--art-x': value.x / 100,
    '--art-y': value.y / 100,
    '--art-zoom': value.zoom,
  };
});
</script>
<template>
  <div
    class="landscape-artwork"
    :style="style"
    :data-composition-game="gameId"
    :data-artwork-fit="composition.fit"
    aria-hidden="true"
  >
    <img class="landscape-ambient" :src="source" alt="" />
    <img class="landscape-sharp" :src="source" alt="" />
  </div>
</template>
<style scoped>
.landscape-artwork {
  position: absolute;
  inset: 0;
  overflow: hidden;
  container-type: size;
  pointer-events: none;
}
.landscape-ambient {
  position: absolute;
  inset: -48px;
  width: calc(100% + 96px);
  height: calc(100% + 96px);
  max-width: none;
  object-fit: cover;
  object-position: calc(var(--art-x) * 100%) calc(var(--art-y) * 100%);
  filter: blur(42px) saturate(0.65);
  opacity: 0.55;
}
.landscape-sharp {
  --art-base-width: calc(100cqh * var(--art-aspect));
  --art-base-height: 100cqh;
  position: absolute;
  width: calc(var(--art-base-width) * var(--art-zoom));
  height: calc(var(--art-base-height) * var(--art-zoom));
  left: calc((100cqw - var(--art-base-width) * var(--art-zoom)) * var(--art-x));
  top: calc((100cqh - var(--art-base-height) * var(--art-zoom)) * var(--art-y));
  max-width: none;
  object-fit: fill;
  object-position: right center;
  /* Only the join into the left fill fades; the subject and top/right edges stay sharp. */
  mask-image: linear-gradient(90deg, transparent, #000 min(60px, 5%));
}
[data-artwork-fit='width'] .landscape-sharp {
  --art-base-width: 100cqw;
  --art-base-height: calc(100cqw / var(--art-aspect));
}
[data-artwork-fit='contain'] .landscape-sharp {
  --art-base-width: min(100cqw, calc(100cqh * var(--art-aspect)));
  --art-base-height: min(100cqh, calc(100cqw / var(--art-aspect)));
}
[data-artwork-fit='cover'] .landscape-sharp {
  --art-base-width: max(100cqw, calc(100cqh * var(--art-aspect)));
  --art-base-height: max(100cqh, calc(100cqw / var(--art-aspect)));
}
[data-artwork-fit='stretch'] .landscape-sharp {
  --art-base-width: 100cqw;
  --art-base-height: 100cqh;
}
</style>
