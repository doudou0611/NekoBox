import { computed, onMounted, onUnmounted, reactive, ref } from 'vue';
import {
  clamp,
  DEFAULT_SIDEBAR_WIDTH,
  sidebarWidthBounds,
} from '../preview/sidebarLayout';

export const sidebar_layout = reactive({
  width: DEFAULT_SIDEBAR_WIDTH,
});
export function resetSidebarLayout() {
  sidebar_layout.width = DEFAULT_SIDEBAR_WIDTH;
}
export function useSidebarLayout() {
  const viewport_width = ref(window.innerWidth);
  const bounds = computed(() => sidebarWidthBounds(viewport_width.value));
  const width = computed(() =>
    clamp(sidebar_layout.width, bounds.value.min, bounds.value.max),
  );
  const dragging = ref(false);
  let pointer_id = -1;
  let start_x = 0;
  let start_size = 0;
  const updateViewport = () => {
    viewport_width.value = window.innerWidth;
  };
  onMounted(() => {
    window.addEventListener('resize', updateViewport);
  });
  onUnmounted(() => {
    window.removeEventListener('resize', updateViewport);
  });
  function beginResize(event: PointerEvent) {
    if (event.button !== 0 || !event.isPrimary) return;
    event.preventDefault();
    dragging.value = true;
    pointer_id = event.pointerId;
    start_x = event.clientX;
    start_size = width.value;
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
  }
  function moveResize(event: PointerEvent) {
    if (event.pointerId !== pointer_id || !dragging.value) return;
    sidebar_layout.width = clamp(
      start_size + event.clientX - start_x,
      bounds.value.min,
      bounds.value.max,
    );
  }
  function endResize(event?: PointerEvent) {
    if (event && event.pointerId !== pointer_id) return;
    dragging.value = false;
    pointer_id = -1;
  }
  function onResizeKey(event: KeyboardEvent) {
    const decrement = 'ArrowLeft';
    const increment = 'ArrowRight';
    if (![decrement, increment, 'Home', 'End'].includes(event.key)) return;
    event.preventDefault();
    const { min, max } = bounds.value;
    const current = width.value;
    const value =
      event.key === 'Home'
        ? min
        : event.key === 'End'
          ? max
          : clamp(current + (event.key === decrement ? -12 : 12), min, max);
    sidebar_layout.width = value;
  }
  return {
    width,
    bounds,
    dragging,
    beginResize,
    moveResize,
    endResize,
    onResizeKey,
  };
}
