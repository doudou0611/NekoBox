import { reactive } from 'vue';

/** Navigation state only; games and launch state remain owned by the library. */
export const showroom = reactive({
  immersive: false,
  startupImmersive: false,
  transitioning: false,
  selected: '',
  collection: 'recent' as 'recent' | 'playing' | 'favorite' | 'all',
});
