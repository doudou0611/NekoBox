import { nextTick, onMounted, onUnmounted, reactive, ref, watch } from 'vue';
import type { Router } from 'vue-router';
import { preview } from '../stores/library';
import { showroom } from '../stores/showroom';
import { motionDuration } from './motionPolicy';
import { motion_mode } from './useMotionPolicy';
import {
  TransitionMachine,
  sharedTransform,
  type TransitionRect,
} from './transitionMachine';
interface SourceSnapshot {
  game_id: string;
  from_route: string;
  scroll_top: number;
  focus_key: string;
  showroom?: boolean;
  immersive?: boolean;
}
interface OverlayCapture {
  game_id: string;
  cover_url: string;
  title: string;
  accent: string;
  cover_rect: TransitionRect;
  title_rect: TransitionRect;
  title_style: Record<string, string>;
  title_opacity: number;
  border_radius: string;
}
const machine = new TransitionMachine();
export const transition_debug = reactive({
  phase: 'idle',
  token: 0,
  overlay_count: 0,
});
export const shared_overlay = ref<OverlayCapture | null>(null);
export const overlay_cover = ref<HTMLElement | null>(null);
export const overlay_title = ref<HTMLElement | null>(null);
let router: Router;
let source: SourceSnapshot | null = null;
let animations: Animation[] = [];
let sceneOverlay: HTMLElement | null = null;
let sceneTimeout: ReturnType<typeof setTimeout> | undefined;
let sceneInert: { element: HTMLElement; value: boolean } | null = null;
let hidden: Array<{ element: HTMLElement; visibility: string }> = [];
function syncDebug() {
  transition_debug.phase = machine.phase;
  transition_debug.token = machine.token;
  transition_debug.overlay_count = shared_overlay.value || sceneOverlay ? 1 : 0;
  document.documentElement.dataset.sharedTransition =
    shared_overlay.value || sceneOverlay ? 'active' : 'idle';
}
function rect(element: Element): TransitionRect {
  const value = element.getBoundingClientRect();
  return {
    left: value.left,
    top: value.top,
    width: value.width,
    height: value.height,
  };
}
function find(
  role: string,
  game_id: string,
  area?: Element,
): HTMLElement | null {
  return (area ?? document).querySelector<HTMLElement>(
    `[data-shared-${role}="${CSS.escape(game_id)}"]`,
  );
}
function hide(element: HTMLElement | null) {
  if (!element || hidden.some((item) => item.element === element)) return;
  hidden.push({ element, visibility: element.style.visibility });
  element.style.visibility = 'hidden';
}
function clearVisual() {
  clearTimeout(sceneTimeout);
  sceneOverlay?.remove();
  sceneOverlay = null;
  if (sceneInert) sceneInert.element.inert = sceneInert.value;
  sceneInert = null;
  for (const animation of animations) animation.cancel();
  animations = [];
  for (const item of hidden) item.element.style.visibility = item.visibility;
  hidden = [];
  shared_overlay.value = null;
  syncDebug();
}
function capture(game_id: string, area?: Element): OverlayCapture | null {
  const game = preview.games.find((item) => item.game_id === game_id);
  if (!game) return null;
  const cover = find('cover', game_id, area);
  const title = find('title', game_id, area);
  if (!game || !cover || !title) return null;
  const cover_rect = rect(cover);
  const title_rect = rect(title);
  const title_style = getComputedStyle(title);
  if (
    cover_rect.width <= 0 ||
    cover_rect.top >= window.innerHeight ||
    cover_rect.top + cover_rect.height <= 0
  )
    return null;
  return {
    game_id,
    cover_url: game.cover_url,
    title: game.title,
    accent: game.accent,
    cover_rect,
    title_rect,
    // Preserve the actual source typography and truncation; the overlay must
    // never reflow a clamped grid title into extra lines.
    title_style: {
      fontFamily: title_style.fontFamily,
      fontSize: title_style.fontSize,
      fontWeight: title_style.fontWeight,
      lineHeight: title_style.lineHeight,
      letterSpacing: title_style.letterSpacing,
      color: title_style.color,
      display: title_style.display,
      '-webkit-line-clamp': title_style.webkitLineClamp,
      '-webkit-box-orient': title_style.webkitBoxOrient,
      overflow: title_style.overflow,
      overflowWrap: title_style.overflowWrap,
      wordBreak: title_style.wordBreak,
      whiteSpace: title_style.whiteSpace,
      textOverflow: title_style.textOverflow,
    },
    title_opacity: parseFloat(title_style.opacity),
    border_radius: getComputedStyle(cover).borderRadius,
  };
}
function currentCapture(game_id: string): OverlayCapture | null {
  if (
    shared_overlay.value?.game_id === game_id &&
    overlay_cover.value &&
    overlay_title.value
  ) {
    // On a quick reversal, capture the detail title in its own layout rather
    // than resurrecting the departing grid title at its old position.
    const value =
      capture(
        game_id,
        document.querySelector('[data-detail-stage]') ?? undefined,
      ) ?? shared_overlay.value;
    return {
      ...value,
      cover_rect: rect(overlay_cover.value),
    };
  }
  return capture(
    game_id,
    document.querySelector('[data-detail-stage]') ?? undefined,
  );
}
function focusDestination(in_detail: boolean, force = false) {
  const active = document.activeElement;
  if (
    !force &&
    active instanceof HTMLElement &&
    active !== document.body &&
    active.isConnected
  )
    return;
  const target = in_detail
    ? document.querySelector<HTMLElement>('[data-detail-heading]')
    : ((source
        ? document.querySelector<HTMLElement>(
            `[data-preview-open="${CSS.escape(source.focus_key)}"]`,
          )
        : null) ?? document.querySelector<HTMLElement>('[data-page-heading]'));
  target?.focus({ preventScroll: true });
}
function settle() {
  const in_detail = router.currentRoute.value.name === 'game-detail';
  machine.settle(in_detail);
  if (in_detail)
    machine.game_id = String(router.currentRoute.value.params.game_id);
  clearVisual();
  focusDestination(in_detail);
}
async function animateToDestination(token: number, closing: boolean) {
  await nextTick();
  if (!machine.owns(token)) return;
  const game_id = machine.game_id;
  const area = closing
    ? source && source.game_id === game_id
      ? document.querySelector(
          `[data-preview-card-key="${CSS.escape(source.focus_key)}"]`,
        )
      : null
    : document.querySelector('[data-detail-stage]');
  const target_cover = game_id && area ? find('cover', game_id, area) : null;
  const target_title = game_id && area ? find('title', game_id, area) : null;
  // Hide the incoming elements before their first painted frame, including
  // the frame used to commit restored scroll and destination layout.
  hide(target_cover);
  hide(target_title);
  await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
  if (!machine.owns(token)) return;
  const duration = motionDuration(
    motion_mode.value,
    closing ? 'close' : 'open',
  );
  const capture_value = shared_overlay.value;
  if (
    !capture_value ||
    !target_cover ||
    !target_title ||
    !overlay_cover.value ||
    !overlay_title.value ||
    !duration ||
    !overlay_cover.value.animate
  ) {
    machine.finish(token);
    clearVisual();
    focusDestination(!closing);
    return;
  }
  const destination = rect(target_cover);
  const transform = sharedTransform(capture_value.cover_rect, destination);
  if (
    !transform ||
    destination.top >= window.innerHeight ||
    destination.top + destination.height <= 0 ||
    Math.abs(
      capture_value.cover_rect.width / capture_value.cover_rect.height -
        destination.width / destination.height,
    ) > 0.02
  ) {
    machine.finish(token);
    clearVisual();
    focusDestination(!closing);
    return;
  }
  const source_radius = parseFloat(capture_value.border_radius);
  const target_radius = parseFloat(getComputedStyle(target_cover).borderRadius);
  // Counter the transform scale so equal grid/detail radii stay visually equal
  // throughout the flight and meet the real cover without a rounding jump.
  const cover_frames = Array.from({ length: 33 }, (_, index) => {
    const progress = index / 32;
    const scale = 1 + (transform.scale - 1) * progress;
    const radius = source_radius + (target_radius - source_radius) * progress;
    return {
      offset: progress,
      transform: `translate(${transform.x * progress}px, ${transform.y * progress}px) scale(${scale})`,
      borderRadius: `${radius / scale}px`,
    };
  });
  const options: KeyframeAnimationOptions = {
    duration,
    easing: 'cubic-bezier(0.22, 1, 0.36, 1)',
    fill: 'forwards',
  };
  animations = [
    overlay_cover.value.animate(cover_frames, options),
    overlay_title.value.animate(
      [
        { opacity: capture_value.title_opacity, transform: 'translateY(0)' },
        { opacity: 0, transform: 'translateY(-8px)' },
      ],
      { ...options, duration: duration * 0.32 },
    ),
    target_title.animate(
      [
        { opacity: 0, transform: 'translateY(12px)' },
        { opacity: 1, transform: 'translateY(0)' },
      ],
      {
        ...options,
        delay: duration * 0.16,
        duration: duration * 0.72,
        fill: 'both',
      },
    ),
  ];
  // The backwards fill keeps this invisible during the delay. Cleanup restores
  // the original inline visibility and cancels both title animations together.
  target_title.style.visibility = 'visible';
  try {
    await Promise.all(animations.map((animation) => animation.finished));
  } catch {
    /* Cancellation is intentional and never a business error. */
  }
  if (!machine.owns(token)) return;
  machine.finish(token);
  clearVisual();
  focusDestination(!closing);
}
export function openPreviewGame(game_id: string, event?: Event) {
  if (!router) return;
  const token = machine.beginOpen(game_id);
  if (token === null) return;
  const area =
    event?.currentTarget instanceof Element
      ? (event.currentTarget.closest('[data-preview-card]') ?? undefined)
      : undefined;
  const captured = capture(game_id, area);
  clearVisual();
  source = {
    game_id,
    from_route:
      router.currentRoute.value.name === 'game-detail' && area && source
        ? source.from_route
        : router.currentRoute.value.fullPath,
    scroll_top:
      router.currentRoute.value.name === 'game-detail' && area && source
        ? source.scroll_top
        : window.scrollY,
    focus_key:
      event?.currentTarget instanceof HTMLElement
        ? (event.currentTarget.dataset.previewOpen ?? game_id)
        : game_id,
  };
  if (motion_mode.value !== 'reduced' && captured) {
    shared_overlay.value = captured;
    hide(find('cover', game_id, area));
    hide(find('title', game_id, area));
  }
  syncDebug();
  void router
    .push({ name: 'game-detail', params: { game_id } })
    .then((failure) => {
      if (failure && machine.owns(token)) settle();
    })
    .catch(() => {
      if (machine.owns(token)) settle();
    });
}
/** Keep a static, inert scene above routing so a teleported immersion is never
 * torn down halfway through its exit. Landscape and portrait retain their own shapes. */
export function openShowroomGame(game_id: string, stage: HTMLElement) {
  if (!router) return;
  const token = machine.beginOpen(game_id);
  if (token === null) return;
  clearVisual();
  source = {
    game_id,
    from_route: router.currentRoute.value.fullPath,
    scroll_top: window.scrollY,
    focus_key: `showroom:${game_id}`,
    showroom: true,
    immersive: showroom.immersive,
  };
  if (
    motion_mode.value !== 'reduced' &&
    !matchMedia('(prefers-reduced-motion: reduce)').matches
  ) {
    const snapshot = stage.cloneNode(true) as HTMLElement;
    // Keep scoped CSS attributes, but no duplicate IDs, interactive nodes or
    // shared-element selectors may participate in the destination page.
    snapshot
      .querySelectorAll(
        '.showroom-slide-leave-active, .showroom-art-leave-active, .game-passage-leave-active',
      )
      .forEach((el) => el.remove());
    for (const element of [
      snapshot,
      ...snapshot.querySelectorAll<HTMLElement>('*'),
    ]) {
      element.removeAttribute('id');
      for (const attribute of [...element.attributes])
        if (
          attribute.name.startsWith('data-') &&
          !attribute.name.startsWith('data-v-')
        )
          element.removeAttribute(attribute.name);
      for (const name of [...element.classList])
        if (/-enter-|-leave-/.test(name)) element.classList.remove(name);
    }
    snapshot.inert = true;
    snapshot.setAttribute('aria-hidden', 'true');
    snapshot.dataset.showroomDetailSnapshot = game_id;
    const bounds = stage.getBoundingClientRect();
    Object.assign(snapshot.style, {
      position: 'fixed',
      left: `${bounds.left}px`,
      top: `${bounds.top}px`,
      width: `${bounds.width}px`,
      height: `${bounds.height}px`,
      margin: '0',
      pointerEvents: 'none',
      zIndex: 'var(--z-transition)',
      transition: 'none',
      transformOrigin: '50% 40%',
      overflow: 'hidden',
    });
    // WAAPI geometry is not copied by cloneNode. Freeze the actual visible
    // cover, including a mode change interrupted by a click into details.
    const originalScene = stage.querySelector<HTMLElement>('.showroom-scene');
    const snapshotScene =
      snapshot.querySelector<HTMLElement>('.showroom-scene');
    if (originalScene && snapshotScene) {
      const frame = originalScene.getBoundingClientRect();
      Object.assign(snapshotScene.style, {
        left: `${frame.left - bounds.left}px`,
        top: `${frame.top - bounds.top}px`,
        width: `${frame.width}px`,
        height: `${frame.height}px`,
        right: 'auto',
        bottom: 'auto',
        borderRadius: getComputedStyle(originalScene).borderRadius,
        transition: 'none',
      });
    }
    document.body.append(snapshot);
    sceneOverlay = snapshot;
    sceneTimeout = setTimeout(() => {
      if (machine.owns(token)) settle();
    }, 5000);
  }
  syncDebug();
  void router
    .push({ name: 'game-detail', params: { game_id } })
    .then((failure) => {
      if (failure && machine.owns(token)) settle();
    })
    .catch(() => {
      if (machine.owns(token)) settle();
    });
}
async function animateShowroomDestination(token: number) {
  await nextTick();
  const snapshot = sceneOverlay;
  const target = document.querySelector<HTMLElement>('[data-detail-stage]');
  if (!snapshot || !target || !machine.owns(token)) {
    if (machine.owns(token)) {
      machine.finish(token);
      clearVisual();
      focusDestination(true);
    }
    return;
  }
  sceneInert = { element: target, value: target.inert };
  target.inert = true;
  await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
  if (!machine.owns(token)) return;
  const duration = motion_mode.value === 'light' ? 360 : 720;
  const options: KeyframeAnimationOptions = {
    duration,
    easing: 'cubic-bezier(0.22, 1, 0.36, 1)',
    fill: 'both',
  };
  const animate = (
    element: HTMLElement | null,
    frames: Keyframe[],
    timing: KeyframeAnimationOptions,
  ) => {
    if (element?.animate) animations.push(element.animate(frames, timing));
  };
  const cover = snapshot.querySelector<HTMLElement>('.showroom-scene');
  const destination = target.querySelector<HTMLElement>('.detail-hero');
  if (cover && destination) {
    const origin = snapshot.getBoundingClientRect();
    const frame = cover.getBoundingClientRect();
    const endpoint = destination.getBoundingClientRect();
    animate(
      cover,
      [
        {
          left: `${frame.left - origin.left}px`,
          top: `${frame.top - origin.top}px`,
          width: `${frame.width}px`,
          height: `${frame.height}px`,
          borderRadius: getComputedStyle(cover).borderRadius,
        },
        {
          left: `${endpoint.left - origin.left}px`,
          top: `${endpoint.top - origin.top}px`,
          width: `${endpoint.width}px`,
          height: `${endpoint.height}px`,
          borderRadius: '22px',
        },
      ],
      options,
    );
  }
  animate(
    snapshot,
    [{ opacity: 1 }, { opacity: 1, offset: 0.28 }, { opacity: 0 }],
    options,
  );
  animate(
    snapshot.querySelector('.showroom-shelf'),
    [
      { opacity: 1, transform: 'translateY(0)' },
      { opacity: 0, transform: 'translateY(20px)' },
    ],
    { ...options, duration: duration * 0.42 },
  );
  animate(
    snapshot.querySelector('.showroom-header'),
    [{ opacity: 1 }, { opacity: 0 }],
    { ...options, duration: duration * 0.3 },
  );
  animate(
    snapshot.querySelector('.showroom-copy'),
    [
      { opacity: 1, transform: 'translateY(0)' },
      { opacity: 0, transform: 'translateY(-10px)' },
    ],
    { ...options, duration: duration * 0.45 },
  );
  animate(
    target.querySelector('.detail-cover-frame'),
    [
      { opacity: 0, transform: 'translateY(24px) scale(.97)' },
      { opacity: 1, transform: 'none' },
    ],
    { ...options, delay: duration * 0.18, duration: duration * 0.82 },
  );
  animate(
    target.querySelector('.detail-copy'),
    [
      { opacity: 0, transform: 'translateY(18px)' },
      { opacity: 1, transform: 'none' },
    ],
    { ...options, delay: duration * 0.25, duration: duration * 0.75 },
  );
  animate(
    target.querySelector('.detail-navigation'),
    [{ opacity: 0 }, { opacity: 1 }],
    { ...options, delay: duration * 0.4, duration: duration * 0.6 },
  );
  try {
    await Promise.all(animations.map((animation) => animation.finished));
  } catch {
    /* superseded navigation */
  }
  if (!machine.owns(token)) return;
  machine.finish(token);
  clearVisual();
  focusDestination(true, true);
}
export function returnFromPreviewDetail() {
  const destination = source?.from_route ?? '/games';
  const token = machine.token;
  void router
    .replace(destination)
    .then((failure) => {
      if (failure && machine.owns(token)) settle();
    })
    .catch(() => {
      if (machine.owns(token)) settle();
    });
}
export function useSharedTransitionHost(app_router: Router) {
  router = app_router;
  const remove_before = router.beforeEach((to, from) => {
    if (from.name === 'game-detail' && to.name !== 'game-detail') {
      const game_id = String(from.params.game_id);
      const returningToShowroom =
        source?.showroom && to.fullPath === source.from_route;
      if (returningToShowroom && source?.immersive)
        showroom.startupImmersive = true;
      const captured = source?.showroom ? null : currentCapture(game_id);
      machine.game_id = game_id;
      if (machine.phase === 'idle') machine.phase = 'detail';
      const token = machine.beginClose();
      clearVisual();
      if (token !== null && captured && motion_mode.value !== 'reduced') {
        shared_overlay.value = captured;
        const detail_area =
          document.querySelector('[data-detail-stage]') ?? undefined;
        hide(find('cover', game_id, detail_area));
        hide(find('title', game_id, detail_area));
      }
      syncDebug();
    } else if (to.name !== 'game-detail' && from.name !== 'game-detail') {
      machine.settle(false);
      clearVisual();
    }
  });
  const remove_after = router.afterEach(async (to, from, failure) => {
    // A superseded router navigation must not settle a newer animation intent.
    if (failure) return;
    if (
      to.name === 'game-detail' &&
      machine.phase === 'opening' &&
      machine.game_id === String(to.params.game_id)
    ) {
      const token = machine.token;
      window.scrollTo({ top: 0 });
      await nextTick();
      if (
        !machine.owns(token) ||
        router.currentRoute.value.fullPath !== to.fullPath
      )
        return;
      focusDestination(true, true);
      if (sceneOverlay) void animateShowroomDestination(token);
      else void animateToDestination(token, false);
    } else if (from.name === 'game-detail' && to.name !== 'game-detail') {
      const token = machine.token;
      await nextTick();
      if (
        !machine.owns(token) ||
        router.currentRoute.value.fullPath !== to.fullPath
      )
        return;
      window.scrollTo({
        top:
          source && to.fullPath === source.from_route ? source.scroll_top : 0,
      });
      focusDestination(false, true);
      if (source && to.fullPath !== source.from_route) {
        machine.finish(token);
        clearVisual();
        focusDestination(false);
      } else void animateToDestination(token, true);
    } else {
      machine.settle(to.name === 'game-detail');
      if (to.name === 'game-detail') {
        machine.game_id = String(to.params.game_id);
        if (source?.game_id !== machine.game_id) source = null;
      }
      const token = machine.token;
      clearVisual();
      await nextTick();
      if (
        !machine.owns(token) ||
        router.currentRoute.value.fullPath !== to.fullPath
      )
        return;
      window.scrollTo({ top: 0 });
      focusDestination(to.name === 'game-detail', true);
    }
  });
  const onResize = () => {
    if (shared_overlay.value || sceneOverlay) settle();
  };
  const onWheel = () => {
    if (shared_overlay.value || sceneOverlay) settle();
  };
  const onEscape = (event: KeyboardEvent) => {
    if (
      event.key !== 'Escape' ||
      event.defaultPrevented ||
      preview.dialog ||
      document.querySelector(
        'dialog[open], [data-sidebar-overlay][data-state="open"], [data-detail-overlay][data-state="open"]',
      )
    )
      return;
    if (
      router.currentRoute.value.name === 'game-detail' ||
      machine.phase === 'opening'
    ) {
      event.preventDefault();
      returnFromPreviewDetail();
    }
  };
  const stop_motion_watch = watch(motion_mode, (mode) => {
    if (mode === 'reduced' && (shared_overlay.value || sceneOverlay)) settle();
  });
  const reducedMedia = window.matchMedia('(prefers-reduced-motion: reduce)');
  const onReducedMotion = () => {
    if (reducedMedia.matches && (shared_overlay.value || sceneOverlay))
      settle();
  };
  onMounted(() => {
    reducedMedia.addEventListener('change', onReducedMotion);
    window.addEventListener('resize', onResize);
    window.addEventListener('wheel', onWheel, { passive: true });
    window.addEventListener('keydown', onEscape);
  });
  onUnmounted(() => {
    remove_before();
    remove_after();
    reducedMedia.removeEventListener('change', onReducedMotion);
    stop_motion_watch();
    window.removeEventListener('resize', onResize);
    window.removeEventListener('wheel', onWheel);
    window.removeEventListener('keydown', onEscape);
    machine.settle(false);
    clearVisual();
    source = null;
  });
}
