<script setup lang="ts">
import { computed } from 'vue';

const props = defineProps<{ value?: number; label: string }>();
const percent = computed(() =>
  props.value === undefined
    ? undefined
    : Math.max(0, Math.min(100, props.value)),
);
</script>

<template>
  <div
    class="update-progress"
    :class="{ 'is-indeterminate': percent === undefined }"
    role="progressbar"
    :aria-label="label"
    aria-valuemin="0"
    aria-valuemax="100"
    :aria-valuenow="percent"
  >
    <span
      class="update-progress-fill"
      :style="{ width: percent === undefined ? undefined : `${percent}%` }"
    ></span>
  </div>
</template>

<style scoped>
.update-progress {
  height: 16px;
  padding: 3px;
  overflow: hidden;
  border: 1px solid color-mix(in srgb, var(--accent) 20%, var(--border));
  border-radius: var(--radius-pill);
  background: color-mix(in srgb, var(--accent) 9%, var(--surface));
  box-shadow: inset 0 1px 3px color-mix(in srgb, var(--text) 5%, transparent);
}
.update-progress-fill {
  position: relative;
  display: block;
  height: 100%;
  overflow: hidden;
  border-radius: inherit;
  background: linear-gradient(
    100deg,
    var(--accent),
    color-mix(in srgb, var(--accent) 72%, var(--text))
  );
  box-shadow: inset 0 1px 0 rgb(255 255 255 / 25%);
  transition: width 650ms var(--ease-standard);
}
.update-progress-fill::after {
  content: '';
  position: absolute;
  inset: 0;
  background: linear-gradient(
    100deg,
    transparent 15%,
    rgb(255 255 255 / 30%) 50%,
    transparent 85%
  );
  transform: translateX(-100%);
  animation: update-progress-shimmer 3.2s ease-in-out infinite;
}
.is-indeterminate .update-progress-fill {
  width: 35%;
  animation: update-progress-drift 2.4s ease-in-out infinite alternate;
}
@keyframes update-progress-shimmer {
  0%,
  15% {
    transform: translateX(-100%);
  }
  85%,
  100% {
    transform: translateX(100%);
  }
}
@keyframes update-progress-drift {
  from {
    transform: translateX(0);
  }
  to {
    transform: translateX(185%);
  }
}
:global(:root[data-motion='reduced'] .update-progress-fill),
:global(:root[data-motion='reduced'] .update-progress-fill::after) {
  animation: none;
  transition: none;
}
@media (prefers-reduced-motion: reduce) {
  .update-progress-fill,
  .update-progress-fill::after {
    animation: none;
    transition: none;
  }
}
</style>
