<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue';
import { startup, retryStartup } from '../stores/startup';
import { usePreviewAppearance } from '../composables/usePreviewAppearance';
import { useMotionPolicy } from '../composables/useMotionPolicy';
usePreviewAppearance();
useMotionPolicy();
const emit = defineEmits<{ released: [] }>();
const overlay = ref<HTMLElement>();
const retryButton = ref<HTMLButtonElement>();
const message = computed(
  () =>
    ({
      database: '正在连接本地数据库',
      appearance: '正在准备字体与外观',
      library: '正在读取你的游戏库',
      error: '游戏库暂时未能打开',
    })[startup.phase],
);
onMounted(() => overlay.value?.focus({ preventScroll: true }));
watch(
  () => startup.phase,
  async (phase) => {
    await nextTick();
    if (phase === 'error') retryButton.value?.focus({ preventScroll: true });
    else overlay.value?.focus({ preventScroll: true });
  },
);
function keepFocus(event: KeyboardEvent) {
  if (event.key === 'Escape') event.preventDefault();
  if (event.key === 'Tab') {
    event.preventDefault();
    (retryButton.value || overlay.value)?.focus({ preventScroll: true });
  }
  if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k')
    event.preventDefault();
}
</script>
<template>
  <Transition name="startup-reveal" @after-leave="emit('released')">
    <section
      v-if="startup.active"
      ref="overlay"
      class="startup-loading"
      :class="{ 'startup-loading--error': startup.phase === 'error' }"
      role="dialog"
      aria-modal="true"
      aria-labelledby="startup-loading-title"
      tabindex="-1"
      @keydown.stop="keepFocus"
    >
      <div class="startup-halo" aria-hidden="true"></div>
      <div class="startup-content">
        <div class="startup-emblem" aria-hidden="true">
          <span class="startup-orbit"></span
          ><img src="/brand/nekobox.png" alt="" width="56" height="56" />
        </div>
        <p class="startup-eyebrow">NEKOBOX · YOUR STORIES</p>
        <h1 id="startup-loading-title">
          {{
            startup.phase === 'error' ? '稍等一下，故事还在门外' : '正在加载'
          }}
        </h1>
        <p
          class="startup-stage"
          role="status"
          aria-live="polite"
          aria-atomic="true"
        >
          {{ message }}
        </p>
        <div
          v-if="startup.phase !== 'error'"
          class="startup-breath"
          aria-hidden="true"
        >
          <i></i><i></i><i></i>
        </div>
        <template v-else
          ><p class="startup-error" role="alert">{{ startup.error }}</p>
          <button
            ref="retryButton"
            class="primary-button startup-retry"
            type="button"
            @click="retryStartup"
          >
            重新读取游戏库
          </button></template
        >
      </div>
      <p class="startup-caption">让每一段故事，慢慢清晰。</p>
    </section>
  </Transition>
</template>
<style scoped>
.startup-loading {
  --startup-backdrop: blur(24px) saturate(0.85);
  position: fixed;
  inset: 0;
  z-index: 100000;
  display: grid;
  place-items: center;
  overflow: hidden;
  isolation: isolate;
  color: var(--text);
  background: color-mix(in srgb, var(--surface) 60%, transparent);
  -webkit-backdrop-filter: var(--startup-backdrop);
  backdrop-filter: var(--startup-backdrop);
  outline: none;
}
/* Native desktop material blurs the desktop, not the app beneath this scrim.
   Keep this temporary startup layer blurred even under blanket material rules. */
:global(#startup-loading-host .startup-loading) {
  -webkit-backdrop-filter: var(--startup-backdrop) !important;
  backdrop-filter: var(--startup-backdrop) !important;
}
.startup-halo {
  position: absolute;
  z-index: -1;
  width: min(700px, 110vw);
  aspect-ratio: 1;
  border-radius: 50%;
  background: radial-gradient(circle, var(--accent-wash), transparent 68%);
  opacity: 0.8;
  pointer-events: none;
}
.startup-content {
  display: flex;
  flex-direction: column;
  align-items: center;
  width: min(460px, calc(100vw - 48px));
  text-align: center;
}
.startup-emblem {
  position: relative;
  display: grid;
  place-items: center;
  width: 104px;
  height: 104px;
  margin-bottom: 30px;
}
.startup-emblem img {
  border-radius: 17px;
  box-shadow: 0 12px 40px color-mix(in srgb, var(--accent) 14%, transparent);
}
.startup-orbit {
  position: absolute;
  inset: 0;
  border: 1px solid color-mix(in srgb, var(--accent) 18%, transparent);
  border-top-color: var(--accent-ink, var(--accent));
  border-right-color: color-mix(in srgb, var(--accent) 45%, transparent);
  border-radius: 50%;
  animation: startup-orbit 3.8s linear infinite;
}
.startup-eyebrow {
  margin: 0 0 14px;
  font-size: 9px;
  letter-spacing: 0.24em;
  color: var(--subtle);
}
.startup-content h1 {
  margin: 0;
  color: var(--text);
  font-family: var(--font-display);
  font-size: clamp(26px, 3vw, 34px);
  font-weight: 500;
  letter-spacing: 0.06em;
  line-height: 1.5;
}
.startup-stage {
  min-height: 24px;
  margin: 18px 0 0;
  color: var(--muted);
  font-size: var(--type-label);
  line-height: 1.8;
}
.startup-breath {
  display: flex;
  gap: 8px;
  height: 8px;
  margin-top: 24px;
}
.startup-breath i {
  width: 4px;
  height: 4px;
  border-radius: 50%;
  background: var(--accent-ink, var(--accent));
  animation: startup-breathe 1.8s ease-in-out infinite;
}
.startup-breath i:nth-child(2) {
  animation-delay: 0.16s;
}
.startup-breath i:nth-child(3) {
  animation-delay: 0.32s;
}
.startup-caption {
  position: absolute;
  bottom: clamp(24px, 6vh, 56px);
  padding: 0 24px;
  color: var(--subtle);
  font-size: var(--type-caption);
  letter-spacing: 0.12em;
  text-align: center;
}
.startup-error {
  margin: 18px 0 22px;
  max-width: 100%;
  color: var(--muted);
  font-size: var(--type-label);
  line-height: 1.9;
  overflow-wrap: anywhere;
}
.startup-retry {
  min-height: 42px;
  padding: 10px 20px;
  border-radius: 12px;
}
.startup-loading--error .startup-orbit {
  animation: none;
  border-color: var(--border-strong);
}
.startup-reveal-leave-active {
  transition:
    opacity 760ms cubic-bezier(0.22, 1, 0.36, 1),
    backdrop-filter 900ms cubic-bezier(0.22, 1, 0.36, 1),
    background-color 760ms ease;
}
.startup-reveal-leave-active .startup-content {
  transition:
    opacity 480ms ease,
    transform 600ms cubic-bezier(0.22, 1, 0.36, 1);
}
.startup-reveal-leave-to {
  --startup-backdrop: blur(0) saturate(1);
  opacity: 0;
  -webkit-backdrop-filter: blur(0) saturate(1);
  backdrop-filter: blur(0) saturate(1);
  background: transparent;
}
.startup-reveal-leave-to .startup-content {
  opacity: 0;
  transform: translateY(-8px);
}
@keyframes startup-orbit {
  to {
    transform: rotate(360deg);
  }
}
@keyframes startup-breathe {
  0%,
  100% {
    opacity: 0.25;
    transform: translateY(0);
  }
  50% {
    opacity: 0.85;
    transform: translateY(-3px);
  }
}
:root[data-motion='light'] .startup-orbit,
:root[data-motion='light'] .startup-breath i {
  animation: none;
}
:root[data-motion='light'] .startup-reveal-leave-active {
  transition:
    opacity 220ms ease,
    backdrop-filter 220ms ease;
}
:root[data-motion='light'] .startup-reveal-leave-to .startup-content {
  transform: none;
}
:root[data-motion='reduced'] .startup-loading,
:root[data-motion='reduced'] .startup-loading * {
  animation: none !important;
  transition: none !important;
  transform: none !important;
}
@media (prefers-reduced-motion: reduce) {
  .startup-loading,
  .startup-loading * {
    animation: none !important;
    transition: none !important;
    transform: none !important;
  }
}
</style>
