<script setup lang="ts">
import {
  computed,
  nextTick,
  onBeforeUnmount,
  onMounted,
  ref,
  watch,
} from 'vue';
import { RouterLink } from 'vue-router';
import ShowroomSlide from '../components/ShowroomSlide.vue';
import GamePassage from '../components/GamePassage.vue';
import {
  gamePassage,
  type GamePassage as Passage,
} from '../services/gamePassage';
import type { GameDetail } from '../types/domain';
import PreviewCover from '../components/preview/PreviewCover.vue';
import PreviewIcon from '../components/preview/PreviewIcon.vue';
import HomeDialog from '../components/home/HomeDialog.vue';
import ArtworkCompositionEditor from '../components/ArtworkCompositionEditor.vue';
import { useCustomArtwork } from '../composables/useCustomArtwork';
import { useHomeDashboard } from '../composables/useHomeDashboard';
import { motion_mode } from '../composables/useMotionPolicy';
import {
  api,
  coverSource,
  desktop,
  launchGame,
  launchInstallation,
  local,
  openImport,
  preview,
} from '../stores/library';
import { showroom } from '../stores/showroom';
import { openShowroomGame } from '../composables/useSharedTransition';
import type { PreviewGame } from '../preview/data';
import { remoteImage } from '../services/remoteImages';
import { screenshotResource } from '../services/screenshotResource';
import { installationLaunchable } from '../services/steamImport';

const props = defineProps<{
  embedded?: boolean;
  dashboardState?: ReturnType<typeof useHomeDashboard>;
}>();
const emit = defineEmits<{
  passage: [value: Passage | null, pending: boolean];
}>();
const { games, recentlyPlayed, active, refresh } =
  props.dashboardState ?? useHomeDashboard();
const collections = [
  { id: 'recent', label: '最近游玩' },
  { id: 'playing', label: '正在游玩' },
  { id: 'favorite', label: '心中珍藏' },
  { id: 'all', label: '全部作品' },
] as const;
const entries = computed(() => {
  if (showroom.collection === 'recent') return recentlyPlayed.value;
  return [...games.value]
    .filter(
      (g) =>
        showroom.collection === 'all' ||
        (showroom.collection === 'favorite'
          ? g.favorite
          : g.status === 'playing' || active.value.includes(g.game_id)),
    )
    .sort(
      (a, b) =>
        b.last_played_order - a.last_played_order ||
        b.added_order - a.added_order,
    );
});
const selected = computed(
  () =>
    entries.value.find((g) => g.game_id === showroom.selected) ??
    entries.value[0],
);
const selectedIndex = computed(() =>
  entries.value.findIndex((g) => g.game_id === selected.value?.game_id),
);
const running = computed(
  () => !!displayed.value && active.value.includes(displayed.value.game_id),
);
const rail = ref<HTMLElement>();
const stage = ref<HTMLElement>();
const mount = ref<HTMLElement>();
const overlay = ref(false);
const overlayStyle = ref<Record<string, string>>({});
const modeButton = ref<HTMLButtonElement>();
const idle = ref(false);
const resizing = ref(false);
const launching = ref(false);
const installGame = ref<PreviewGame>();
const installs = computed(
  () =>
    local.records[installGame.value?.game_id ?? '']?.installations.filter(
      installationLaunchable,
    ) ?? [],
);
type Artwork = {
  id: string;
  game: PreviewGame;
  cover: string;
  scene: string;
  landscape: boolean;
  aspect: number;
  soft?: boolean;
  framed?: boolean;
};
const baseArtwork = ref<Artwork>();
const customArtwork = useCustomArtwork(() => baseArtwork.value?.id ?? '');
const artwork = computed<Artwork | undefined>(() => {
  const base = baseArtwork.value;
  const custom = customArtwork.value;
  return base && custom
    ? {
        ...base,
        scene: custom.source,
        aspect: custom.aspect,
        landscape: true,
        soft: false,
        framed: false,
      }
    : base;
});
// A presentation owns its game, background and actions together. Slow optional
// artwork upgrades must never hold the previous game on screen.
const displayed = computed(() =>
  artwork.value
    ? (games.value.find((game) => game.game_id === artwork.value!.id) ??
      artwork.value.game)
    : undefined,
);
const displayedIndex = computed(() =>
  entries.value.findIndex((game) => game.game_id === displayed.value?.game_id),
);
type PassageDetail = Pick<GameDetail, 'id' | 'description'> & {
  revision: number;
};
const passageDetails = ref<Record<string, PassageDetail>>({});
const passageRequests = new Map<string, Promise<void>>();
const passageLoading = ref('');
const localPassageDetail = computed(() => {
  const record = displayed.value && local.records[displayed.value.game_id];
  return record && 'description' in record ? record : undefined;
});
function readPassage(id: string) {
  const revision = local.metadata_revision;
  if (passageDetails.value[id]?.revision === revision) return Promise.resolve();
  const key = JSON.stringify([id, revision]);
  const existing = passageRequests.get(key);
  if (existing) return existing;
  const request = api('get_game', { game_id: id })
    .then((detail) => {
      if (alive && detail.id === id && revision === local.metadata_revision)
        passageDetails.value[id] = {
          id,
          description: detail.description,
          revision,
        };
    })
    .catch(() => {})
    .finally(() => passageRequests.delete(key));
  passageRequests.set(key, request);
  return request;
}
watch(
  [
    () => displayed.value?.game_id,
    localPassageDetail,
    () => local.metadata_revision,
  ],
  ([id, cached, revision], previous, cleanup) => {
    passageLoading.value = '';
    const refreshed = previous[2] !== undefined && previous[2] !== revision;
    if (
      !desktop ||
      !id ||
      (cached && !refreshed) ||
      passageDetails.value[id]?.revision === revision
    )
      return;
    let current = true;
    passageLoading.value = id;
    void readPassage(id).finally(() => {
      if (current) passageLoading.value = '';
    });
    cleanup(() => {
      current = false;
    });
  },
  { immediate: true },
);
const passagePending = computed(() => !!passageLoading.value);
const passage = computed(() => {
  const game = displayed.value;
  const cached = game && passageDetails.value[game.game_id];
  const detail =
    cached?.revision === local.metadata_revision
      ? cached
      : (localPassageDetail.value ?? cached);
  // A summary is not an empty introduction. Wait for the local detail before
  // publishing absence, and never keep a different game's words on screen.
  return desktop && !detail ? null : gamePassage(game, detail);
});
watch(
  [passage, passagePending],
  ([value, pending]) => emit('passage', value, pending),
  { immediate: true },
);
const artBusy = ref(false);
const artRevision = ref(0);
const screenshotCache = new Map<string, string[]>();
const artworkCache = new Map<string, Artwork>();
const localArtRequests = new Map<string, Promise<Artwork | undefined>>();
const onlineArtRequests = new Map<string, Promise<Artwork | undefined>>();
watch(
  () => local.metadata_revision,
  () => {
    artworkCache.clear();
    screenshotCache.clear();
  },
  { flush: 'sync' },
);
function artworkKey(game: PreviewGame) {
  return JSON.stringify([
    game.game_id,
    game.cover_url,
    preview.missing_cover,
    local.metadata_revision,
  ]);
}
function within<T>(promise: Promise<T>, ms: number): Promise<T | undefined> {
  return new Promise((resolve) => {
    const timer = setTimeout(() => resolve(undefined), ms);
    promise.then(
      (value) => {
        clearTimeout(timer);
        resolve(value);
      },
      () => {
        clearTimeout(timer);
        resolve(undefined);
      },
    );
  });
}
function coverArtwork(
  game: PreviewGame,
  source: string,
  wide = false,
  aspect = 16 / 9,
): Artwork {
  return {
    id: game.game_id,
    game,
    cover: source,
    scene: source,
    landscape: desktop || wide,
    aspect,
    soft: desktop && !wide,
    framed: !desktop && !wide,
  };
}
function readyCover(game: PreviewGame): Artwork {
  const tile = Array.from(
    rail.value?.querySelectorAll<HTMLElement>('[data-showroom-game]') ?? [],
  ).find((tile) => tile.dataset.showroomGame === game.game_id);
  const image = tile?.querySelector<HTMLImageElement>('img');
  const source =
    !preview.missing_cover && image?.complete && image.naturalWidth > 0
      ? image.currentSrc || image.src
      : '';
  return coverArtwork(
    game,
    source,
    !!image && image.naturalWidth / image.naturalHeight >= 1.35,
    image?.naturalHeight ? image.naturalWidth / image.naturalHeight : 16 / 9,
  );
}
async function cachedArtwork(game: PreviewGame): Promise<Artwork | undefined> {
  if (!desktop) return;
  const key = artworkKey(game);
  if (artworkCache.get(key)?.landscape && !artworkCache.get(key)?.soft)
    return artworkCache.get(key);
  const existing = localArtRequests.get(key);
  if (existing) return existing;
  const request = (async () => {
    const response = await api('get_showroom_art', {
      game_id: game.game_id,
      cache_only: true,
    });
    if (!response.image) return;
    const source = coverSource(response.image.path);
    const image = await decodedImage(source);
    const art = {
      id: game.game_id,
      game,
      cover: game.cover_url,
      scene: source,
      landscape: true,
      aspect: image.naturalWidth / image.naturalHeight,
    };
    if (alive && key === artworkKey(game)) artworkCache.set(key, art);
    return art;
  })()
    .catch(() => undefined)
    .finally(() => localArtRequests.delete(key));
  localArtRequests.set(key, request);
  return request;
}
function warmNearby() {
  if (!desktop || !alive) return;
  const index = selectedIndex.value;
  for (const offset of [-1, 1, -2, 2]) {
    const game = entries.value[index + offset];
    if (game) {
      void cachedArtwork(game);
      void readPassage(game.game_id);
    }
  }
}
let idleTimer: ReturnType<typeof setTimeout> | undefined;
let resizeTimer: ReturnType<typeof setTimeout> | undefined;
let alive = true;
let oldOverflow = '';
let modeRevision = 0;
let modeAnimation: Animation | undefined;
let shelfAnimation: Animation | undefined;
let modeOpener: HTMLElement | null = null;
let collectionInitialized = false;
function reducedMotion() {
  return (
    motion_mode.value === 'reduced' ||
    window.matchMedia('(prefers-reduced-motion: reduce)').matches
  );
}
function bounds(rect: DOMRect) {
  return {
    left: `${rect.left}px`,
    top: `${rect.top}px`,
    width: `${rect.width}px`,
    height: `${rect.height}px`,
  };
}
function toggleImmersive() {
  if (!showroom.immersive && document.activeElement instanceof HTMLElement)
    modeOpener = document.activeElement;
  showroom.immersive = !showroom.immersive;
}
defineExpose({ toggleImmersive });

// Preferences can arrive before or after this shared scene mounts. Consume the
// startup request only once its DOM is ready, without changing normal home visits.
watch(
  [() => showroom.startupImmersive, stage],
  ([requested, element]) => {
    if (!requested || !element) return;
    showroom.startupImmersive = false;
    modeOpener = document.querySelector('[data-home-immersive]');
    showroom.immersive = true;
  },
  { flush: 'post' },
);

watch(
  entries,
  (items) => {
    if (!items.some((g) => g.game_id === showroom.selected))
      showroom.selected =
        items.find((g) => active.value.includes(g.game_id))?.game_id ??
        items[0]?.game_id ??
        '';
  },
  { immediate: true },
);
watch(
  games,
  (items) => {
    if (!collectionInitialized && items.length) {
      collectionInitialized = true;
      if (showroom.collection === 'recent' && !recentlyPlayed.value.length)
        showroom.collection = 'all';
    }
  },
  { immediate: true },
);
onMounted(() => {
  // A new library with no play history still opens onto a useful collection.
  if (!entries.value.length && games.value.length) showroom.collection = 'all';
  window.addEventListener('keydown', keydown);
  window.addEventListener('blur', wake);
  window.addEventListener('resize', resizeMode);
});
watch(
  () => [
    selected.value?.game_id,
    selected.value?.cover_url,
    preview.missing_cover,
    local.metadata_revision,
  ],
  async () => {
    const owner = ++artRevision.value;
    const game = selected.value;
    const current = () => alive && owner === artRevision.value;
    artBusy.value = true;
    if (!game) {
      baseArtwork.value = undefined;
      artBusy.value = false;
      return;
    }
    const cacheKey = artworkKey(game);
    const cached = artworkCache.get(cacheKey);
    if (cached) {
      baseArtwork.value = cached;
      artBusy.value = false;
      return;
    }
    // Give a local cache hit a short head start. A cold or stalled request still
    // switches the selected game's own presentation within 120 ms, without a frame flash.
    const reveal = setTimeout(() => {
      if (current() && artwork.value?.id !== game.game_id)
        baseArtwork.value = readyCover(game);
    }, 120);
    try {
      await resolveArtwork(game, current, (art) => {
        if (current()) baseArtwork.value = art;
      });
    } finally {
      clearTimeout(reveal);
      if (current()) artBusy.value = false;
    }
  },
  { immediate: true },
);
watch(
  () => [selectedIndex.value, entries.value.map(artworkKey).join('|')],
  () => {
    void nextTick().then(warmNearby);
  },
  { flush: 'post', immediate: true },
);
async function resolveArtwork(
  game: PreviewGame,
  current: () => boolean,
  publish: (art: Artwork) => void,
) {
  const key = artworkKey(game);
  let rank = -1;
  let fallback: Artwork | undefined;
  const update = (art: Artwork, priority: number) => {
    if (!current() || key !== artworkKey(game) || priority < rank) return;
    rank = priority;
    if (priority === 0) fallback = art;
    publish(art);
    if (priority >= 2) artworkCache.set(key, art);
  };
  // Start the cover independently; it cannot block a cached/official landscape.
  const cover = (async () => {
    if (!game.cover_url || preview.missing_cover) return;
    const source = await remoteImage(game.cover_url);
    const image = await decodedImage(source);
    update(
      coverArtwork(
        game,
        source,
        image.naturalWidth / image.naturalHeight >= 1.35,
        image.naturalWidth / image.naturalHeight,
      ),
      0,
    );
  })();
  // Observe rejection even if a cache hit makes the rest unnecessary.
  void cover.catch(() => {});
  const localRequest = cachedArtwork(game);
  const local = await within(localRequest, 700);
  if (!current()) return;
  if (local) {
    update(local, 3);
    return;
  }
  // If a busy local DB or slow decode settles late, it still has priority over fallbacks.
  void localRequest.then((art) => {
    if (art) update(art, 3);
  });
  if (!desktop) {
    await within(cover, 1500);
    if (rank < 0 && current()) update(readyCover(game), 0);
    return;
  }
  await new Promise((resolve) => setTimeout(resolve, 180));
  if (!current()) return;
  let online = onlineArtRequests.get(key);
  if (!online) {
    online = (async () => {
      const result = await api('get_showroom_art', { game_id: game.game_id });
      if (!result.image) return;
      const source = coverSource(result.image.path);
      const image = await decodedImage(source);
      if (image.naturalWidth / image.naturalHeight < 1.35) return;
      const art = {
        id: game.game_id,
        game,
        cover: game.cover_url,
        scene: source,
        landscape: true,
        aspect: image.naturalWidth / image.naturalHeight,
      };
      if (alive && key === artworkKey(game)) artworkCache.set(key, art);
      return art;
    })()
      .catch(() => undefined)
      .finally(() => onlineArtRequests.delete(key));
    onlineArtRequests.set(key, online);
  }
  const official = online.then((art) => {
    if (art) update(art, 3);
  });
  const screenshots = (async () => {
    await new Promise((resolve) => setTimeout(resolve, 120));
    if (!current() || rank >= 2) return;
    let candidates = screenshotCache.get(game.game_id);
    if (!candidates) {
      const shots = await api('list_screenshots', {
        game_id: game.game_id,
        include_spoilers: false,
      });
      candidates = shots
        .filter((shot) => !shot.is_spoiler)
        .slice(0, 3)
        .map((shot) => screenshotResource(shot.image_url));
      if (!current() || key !== artworkKey(game)) return;
      screenshotCache.set(game.game_id, candidates);
    }
    for (const source of candidates) {
      if (!current() || rank >= 2) return;
      const image = await within(decodedImage(source), 1000);
      if (image && image.naturalWidth / image.naturalHeight >= 1.35) {
        update(
          {
            id: game.game_id,
            game,
            cover: game.cover_url,
            scene: source,
            landscape: true,
            aspect: image.naturalWidth / image.naturalHeight,
          },
          2,
        );
        return;
      }
    }
  })();
  await within(Promise.allSettled([cover, official, screenshots]), 12000);
  if (!current() || key !== artworkKey(game) || rank >= 2) return;
  if (rank < 0) update(readyCover(game), 0);
  // No frame during discovery. Its decoded image shares the exact scene owner,
  // and is retained for subsequent visits even when the network is unavailable.
  if (fallback?.scene && fallback.soft) {
    const framed = { ...fallback, framed: true };
    publish(framed);
    artworkCache.set(key, framed);
  }
}

async function decodedImage(source: string) {
  const image = new Image();
  image.src = source;
  await image.decode();
  return image;
}
function wake() {
  idle.value = false;
  clearTimeout(idleTimer);
  if (showroom.immersive && !installGame.value)
    idleTimer = setTimeout(() => {
      if (document.querySelector('dialog[open]')) return;
      const focused = document.activeElement;
      if (
        focused instanceof HTMLElement &&
        stage.value?.contains(focused) &&
        focused.matches('button,a,input,select')
      )
        return;
      idle.value = true;
    }, 4500);
}
async function animateMode(immersive: boolean) {
  const element = stage.value;
  const scene = element?.querySelector<HTMLElement>('.showroom-scene');
  if (!element || !scene || !mount.value) return;
  const revision = ++modeRevision;
  // Read the actual rendered frame before canceling: rapid reversal resumes
  // from this geometry, not from either endpoint.
  const from = scene.getBoundingClientRect();
  const radius = getComputedStyle(scene).borderRadius;
  const shelf = element.querySelector<HTMLElement>('.showroom-shelf');
  const shelfFrom = shelf?.getBoundingClientRect();
  modeAnimation?.cancel();
  shelfAnimation?.cancel();
  showroom.transitioning = true;
  idle.value = false;
  if (!overlay.value) oldOverflow = document.body.style.overflow;
  overlayStyle.value = {
    left: '0px',
    top: '0px',
    width: '100vw',
    height: '100svh',
  };
  overlay.value = true;
  document.body.style.overflow = 'hidden';
  await nextTick();
  if (!alive || revision !== modeRevision) return;
  // Resolve the normal destination from the placeholder; the full viewport
  // overlay stays transparent and the scene itself does all the expansion.
  const anchor = mount.value.getBoundingClientRect();
  const shelfSpace =
    parseFloat(
      getComputedStyle(element).getPropertyValue('--showcase-shelf-space'),
    ) || 236;
  const target = immersive
    ? new DOMRect(0, 0, innerWidth, innerHeight)
    : props.embedded
      ? new DOMRect(
          anchor.left,
          anchor.top,
          anchor.width,
          anchor.height - shelfSpace,
        )
      : new DOMRect(
          anchor.left + 36,
          anchor.top + 112,
          anchor.width - 72,
          anchor.height - 364,
        );
  const duration =
    resizing.value || reducedMotion()
      ? 0
      : motion_mode.value === 'light'
        ? 360
        : 800;
  const easing = 'cubic-bezier(0.22, 1, 0.36, 1)';
  modeAnimation = scene.animate(
    [
      { ...bounds(from), right: 'auto', bottom: 'auto', borderRadius: radius },
      {
        ...bounds(target),
        right: 'auto',
        bottom: 'auto',
        borderRadius: immersive ? '0px' : '22px',
      },
    ],
    { duration, easing, fill: 'both' },
  );
  if (shelf && shelfFrom) {
    const shelfTo = shelf.getBoundingClientRect();
    const dx = (immersive ? shelfFrom.left : anchor.left) - shelfTo.left;
    const dy =
      (immersive ? shelfFrom.top : anchor.bottom - 16 - shelfTo.height) -
      shelfTo.top;
    shelfAnimation = shelf.animate(
      immersive
        ? [
            { opacity: 1, transform: `translate(${dx}px, ${dy}px)` },
            {
              opacity: 0,
              offset: 0.22,
              transform: `translate(${dx}px, ${dy + 12}px)`,
            },
            { opacity: 0, offset: 0.48, transform: 'translateY(14px)' },
            { opacity: 1, transform: 'none' },
          ]
        : [
            { opacity: 1, transform: 'none' },
            { opacity: 0, offset: 0.24, transform: 'translateY(10px)' },
            {
              opacity: 0,
              offset: 0.64,
              transform: `translate(${dx}px, ${dy + 10}px)`,
            },
            { opacity: 1, transform: `translate(${dx}px, ${dy}px)` },
          ],
      { duration, easing, fill: 'both' },
    );
  }
  const animation = modeAnimation;
  const shelfMotion = shelfAnimation;
  wake();
  try {
    await animation.finished;
  } catch {
    return;
  }
  if (!alive || revision !== modeRevision) return;
  if (!immersive) {
    overlay.value = false;
    overlayStyle.value = {};
    document.body.style.overflow = oldOverflow;
  }
  await nextTick();
  animation.cancel();
  shelfMotion?.cancel();
  if (!alive || revision !== modeRevision) return;
  showroom.transitioning = false;
  await nextTick();
  if (!alive || revision !== modeRevision) return;
  if (!immersive) {
    const target = props.embedded ? modeOpener : modeButton.value;
    target?.focus({ preventScroll: true });
  }
}
watch(
  () => showroom.immersive,
  (immersive) => {
    void animateMode(immersive);
  },
);
function resizeMode() {
  resizing.value = true;
  clearTimeout(resizeTimer);
  resizeTimer = setTimeout(() => {
    resizing.value = false;
  }, 150);
  wake();
  // A dragged window must settle at its new geometry immediately, including
  // when it interrupts an expansion or return animation.
  if (showroom.transitioning) void animateMode(showroom.immersive);
}
function choose(game: PreviewGame, focus = false) {
  showroom.selected = game.game_id;
  wake();
  void nextTick(() => {
    const button = rail.value?.querySelector<HTMLButtonElement>(
      `[data-showroom-game="${CSS.escape(game.game_id)}"]`,
    );
    button?.scrollIntoView({
      behavior:
        motion_mode.value === 'reduced' ||
        window.matchMedia('(prefers-reduced-motion: reduce)').matches
          ? 'instant'
          : 'smooth',
      block: 'nearest',
      inline: 'center',
    });
    if (focus) button?.focus({ preventScroll: true });
  });
}
function pointerClick(event: MouseEvent) {
  // Mouse focus should not pin idle controls; keyboard focus always stays visible.
  if (
    event.detail > 0 &&
    !(event.target as HTMLElement)?.closest('.artwork-compose-button')
  )
    (event.target as HTMLElement)?.closest<HTMLElement>('button,a')?.blur();
}
function navigate(offset: number, focus = false) {
  const next =
    entries.value[
      (selectedIndex.value + offset + entries.value.length) %
        entries.value.length
    ];
  if (next) choose(next, focus);
}
function keydown(event: KeyboardEvent) {
  if (
    document.querySelector('dialog[open]') ||
    event.defaultPrevented ||
    event.altKey ||
    event.ctrlKey ||
    event.metaKey
  )
    return;
  if (
    (event.target as HTMLElement)?.closest(
      'input,textarea,select,[contenteditable="true"]',
    )
  )
    return;
  if (event.key === 'Escape' && showroom.immersive) {
    event.preventDefault();
    showroom.immersive = false;
  } else if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
    if (
      !overlay.value &&
      document.activeElement !== document.body &&
      !stage.value?.contains(event.target as Node)
    )
      return;
    if ((event.target as HTMLElement)?.closest('[data-showroom-filters]'))
      return;
    event.preventDefault();
    navigate(event.key === 'ArrowLeft' ? -1 : 1, true);
  }
  wake();
}
function details(game: PreviewGame) {
  if (stage.value) openShowroomGame(game.game_id, stage.value);
}
async function start(game: PreviewGame) {
  if (!game || launching.value || running.value) return;
  const versions = desktop
    ? local.records[game.game_id]?.installations.filter(installationLaunchable)
    : [];
  if (versions && versions.length > 1) {
    installGame.value = game;
    wake();
    return;
  }
  launching.value = true;
  try {
    await launchGame(game.game_id);
    await refresh();
  } finally {
    launching.value = false;
    wake();
  }
}
async function startVersion(id: string) {
  if (launching.value) return;
  launching.value = true;
  try {
    await launchInstallation(id);
    installGame.value = undefined;
    await refresh();
  } finally {
    launching.value = false;
    wake();
  }
}
onBeforeUnmount(() => {
  alive = false;
  modeRevision++;
  modeAnimation?.cancel();
  shelfAnimation?.cancel();
  showroom.transitioning = false;
  artRevision.value++;
  clearTimeout(idleTimer);
  clearTimeout(resizeTimer);
  document.body.style.overflow = oldOverflow;
  showroom.immersive = false;
  window.removeEventListener('keydown', keydown);
  window.removeEventListener('blur', wake);
  window.removeEventListener('resize', resizeMode);
});
</script>

<template>
  <div ref="mount" class="showroom-mount" :class="{ 'is-embedded': embedded }">
    <Teleport to="body" :disabled="!overlay">
      <div
        ref="stage"
        class="showroom-page"
        :class="{
          'is-immersive': showroom.immersive,
          'is-idle': idle && showroom.immersive,
          'is-embedded': embedded,
          'is-overlay': overlay,
          'is-morphing': showroom.transitioning,
          'is-resizing': resizing,
        }"
        :style="overlay ? overlayStyle : undefined"
        @pointermove="wake"
        @pointerdown="wake"
        @focusin="wake"
        @click="pointerClick"
      >
        <header
          class="showroom-header showroom-controls"
          :inert="embedded && !showroom.immersive"
        >
          <div class="showroom-heading">
            <RouterLink
              v-if="!embedded"
              :to="{ name: 'home' }"
              class="showroom-back icon-button"
              aria-label="返回首页"
              ><PreviewIcon name="back" :size="18"
            /></RouterLink>
            <div>
              <h1 class="sr-only" tabindex="-1" data-page-heading>作品展厅</h1>
              <GamePassage :passage="passage" :pending="passagePending" />
            </div>
          </div>
          <div class="showroom-header-actions">
            <ArtworkCompositionEditor
              v-if="showroom.immersive && artwork && displayed"
              :key="displayed.game_id"
              inline
              :game-id="displayed.game_id"
              :title="displayed.title"
              :source="artwork.scene"
              :aspect="artwork.aspect"
            />
            <button
              ref="modeButton"
              type="button"
              class="showroom-mode secondary-button"
              :aria-pressed="showroom.immersive"
              @click="
                toggleImmersive();
                ($event.currentTarget as HTMLButtonElement).blur();
              "
            >
              <PreviewIcon
                :name="showroom.immersive ? 'minimize' : 'expand'"
                :size="17"
              />{{ showroom.immersive ? '退出沉浸' : '沉浸模式'
              }}<kbd v-if="showroom.immersive">Esc</kbd>
            </button>
          </div>
        </header>

        <section
          class="showroom-scene"
          :class="{ 'has-landscape': artwork?.landscape }"
          :aria-busy="artBusy"
          :aria-label="displayed ? `${displayed.title} · 作品展示` : '作品展示'"
        >
          <Transition
            name="showroom-slide"
            @before-leave="
              (el: Element) => {
                el.setAttribute('inert', '');
                el.setAttribute('aria-hidden', 'true');
              }
            "
            @before-enter="
              (el: Element) => {
                el.removeAttribute('inert');
                el.removeAttribute('aria-hidden');
              }
            "
          >
            <ShowroomSlide
              v-if="artwork && displayed"
              :key="artwork.id"
              :game="displayed"
              :artwork="artwork"
              :index="displayedIndex"
              :count="entries.length"
              :running="running"
              :launching="launching"
              :desktop="desktop"
              :immersive="showroom.immersive"
              @start="start"
              @details="details"
            />
          </Transition>
          <div
            v-if="!selected"
            key="empty"
            class="showroom-empty showroom-controls"
          >
            <PreviewIcon name="spark" :size="32" />
            <p class="eyebrow">EVERY STORY HAS A BEGINNING</p>
            <h2>
              {{
                local.loading
                  ? '正在布置你的展厅…'
                  : games.length
                    ? '这里，还在等待一个故事。'
                    : '你的故事，值得被珍藏。'
              }}
            </h2>
            <p>
              {{
                games.length
                  ? '换一个分类，看看收藏里的其他风景。'
                  : '添加第一部作品，让展厅从这里开始。'
              }}
            </p>
            <button
              v-if="!local.loading"
              type="button"
              class="primary-button"
              @click="
                games.length ? (showroom.collection = 'all') : openImport()
              "
            >
              {{ games.length ? '浏览全部作品' : '添加游戏'
              }}<PreviewIcon name="arrow" :size="16" />
            </button>
          </div>
        </section>

        <section
          class="showroom-shelf showroom-controls"
          aria-label="选择展示作品"
        >
          <div class="showroom-shelf-heading">
            <div
              data-showroom-filters
              class="showroom-filters"
              role="group"
              aria-label="展厅分类"
            >
              <button
                v-for="collection in collections"
                :key="collection.id"
                type="button"
                :aria-pressed="showroom.collection === collection.id"
                @click="showroom.collection = collection.id"
              >
                {{ collection.label }}
              </button>
            </div>
            <div class="showroom-browse">
              <span>{{ entries.length }} 部作品</span
              ><button
                class="icon-button"
                type="button"
                aria-label="上一部作品"
                :disabled="entries.length < 2"
                @click="navigate(-1)"
              >
                <PreviewIcon name="back" :size="16" /></button
              ><button
                class="icon-button"
                type="button"
                aria-label="下一部作品"
                :disabled="entries.length < 2"
                @click="navigate(1)"
              >
                <PreviewIcon name="arrow" :size="16" />
              </button>
            </div>
          </div>
          <div
            ref="rail"
            class="showroom-rail"
            role="group"
            aria-label="作品封面"
          >
            <button
              v-for="(game, index) in entries"
              :key="game.game_id"
              type="button"
              class="showroom-tile"
              :class="{ 'is-selected': selected?.game_id === game.game_id }"
              :data-showroom-game="game.game_id"
              :data-preview-open="`showroom:${game.game_id}`"
              :aria-label="`展示 ${game.title}`"
              :aria-pressed="selected?.game_id === game.game_id"
              @click="choose(game)"
            >
              <span class="showroom-tile-cover"
                ><PreviewCover
                  :cover_url="game.cover_url"
                  :title="game.title" /><span class="showroom-tile-number">{{
                  String(index + 1).padStart(2, '0')
                }}</span
                ><span class="showroom-tile-selected"
                  ><PreviewIcon name="check" :size="13" /></span
              ></span>
              <span class="showroom-tile-title">{{ game.title }}</span>
            </button>
            <p v-if="!entries.length" class="showroom-shelf-empty">
              每一份喜欢，都会在这里拥有位置。
            </p>
          </div>
        </section>
        <footer class="showroom-footer showroom-controls">
          <span>YOUR COLLECTION, YOUR LITTLE UNIVERSE.</span
          ><span
            ><kbd>←</kbd><kbd>→</kbd> 切换作品<span class="showroom-footer-dot"
              >·</span
            >点击封面，重逢故事</span
          >
        </footer>
        <HomeDialog
          :open="!!installGame"
          title="选择要启动的版本"
          @close="
            installGame = undefined;
            wake();
          "
          ><div
            v-for="(install, index) in installs"
            :key="install.id"
            class="showroom-install"
          >
            <div>
              <strong>版本 {{ index + 1 }} · {{ install.source }}</strong>
              <p>{{ install.absolute_path.split(/[\\/]/).at(-1) }}</p>
            </div>
            <button
              type="button"
              class="primary-button"
              :disabled="launching"
              @click="startVersion(install.id)"
            >
              启动此版本
            </button>
          </div></HomeDialog
        >
      </div>
    </Teleport>
  </div>
</template>

<style src="../showroom.css"></style>
