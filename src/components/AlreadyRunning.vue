<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { invokeApi } from '../services/client';
import { usePreviewAppearance } from '../composables/usePreviewAppearance';
import { useMotionPolicy } from '../composables/useMotionPolicy';
import PreviewIcon from './preview/PreviewIcon.vue';

usePreviewAppearance();
useMotionPolicy();
const dialog = ref<HTMLDialogElement>();
const busy = ref(false);
const error = ref('');
onMounted(() => dialog.value?.showModal());

async function exit() {
  if (busy.value) return;
  busy.value = true;
  error.value = '';
  try {
    const response = await invokeApi('resolve_window_close', {
      action: 'exit',
    });
    if (!response.success) throw new Error(response.message);
  } catch {
    busy.value = false;
    error.value = '退出失败，请重试，或使用窗口关闭按钮。';
  }
}
</script>

<template>
  <main class="instance-scene">
    <div class="instance-silhouette" aria-hidden="true" inert>
      <aside>
        <img src="/brand/nekobox.png" alt="" width="40" height="40" />
        <strong>NekoBox</strong>
        <span
          v-for="name in ['home', 'games', 'activity', 'saves']"
          :key="name"
        >
          <PreviewIcon :name="name" :size="22" />
          <i />
        </span>
      </aside>
      <section>
        <div class="instance-placeholder-title" />
        <div class="instance-placeholder-hero" />
        <div class="instance-placeholder-grid">
          <div v-for="tile in 6" :key="tile" />
        </div>
      </section>
    </div>

    <dialog
      ref="dialog"
      class="instance-overlay"
      aria-labelledby="instance-title"
      aria-describedby="instance-description"
      @cancel.prevent
      @contextmenu.prevent
    >
      <div class="instance-glow" aria-hidden="true" />
      <div class="instance-card">
        <div class="instance-brand" aria-hidden="true">
          <div class="instance-orbit" />
          <img src="/brand/nekobox.png" alt="" width="88" height="88" />
          <span><PreviewIcon name="check" :size="16" /></span>
        </div>
        <p class="instance-eyebrow">YOUR LITTLE WORLD IS ALREADY HERE</p>
        <h1 id="instance-title">NekoBox 已经打开了</h1>
        <p id="instance-description" class="instance-description">
          你的游戏世界正在另一个窗口里等你。<br />
          可以从任务栏或系统托盘回到已打开的 NekoBox。
        </p>
        <div class="instance-status">
          <span aria-hidden="true" />已有软件正在运行
        </div>
        <button
          class="primary-button instance-exit"
          type="button"
          autofocus
          :disabled="busy"
          @click="exit"
        >
          <PreviewIcon name="power" :size="18" />
          {{ busy ? '正在退出…' : '退出当前窗口' }}
        </button>
        <p class="instance-footnote">已打开的窗口会继续运行</p>
        <p v-if="error" class="instance-error" role="alert">{{ error }}</p>
      </div>
    </dialog>
  </main>
</template>

<style scoped>
.instance-scene {
  min-height: 100dvh;
  background: var(--background);
}
.instance-silhouette {
  display: grid;
  grid-template-columns: 220px 1fr;
  height: 100dvh;
  overflow: hidden;
  opacity: 0.65;
}
.instance-silhouette aside {
  padding: 40px 28px;
  background: var(--navigation-glass);
  border-right: 1px solid var(--border);
}
.instance-silhouette strong {
  display: block;
  margin: 12px 0 48px;
  font: 24px var(--font-display);
}
.instance-silhouette aside > span {
  display: flex;
  align-items: center;
  gap: 18px;
  margin-bottom: 34px;
  color: var(--accent);
}
.instance-silhouette i,
.instance-placeholder-title {
  width: 88px;
  height: 12px;
  border-radius: var(--radius-pill);
  background: var(--border-strong);
}
.instance-silhouette section {
  padding: 52px 48px;
}
.instance-placeholder-title {
  width: 180px;
  height: 24px;
  margin-bottom: 32px;
}
.instance-placeholder-hero {
  height: 240px;
  border-radius: var(--radius-xl);
  background: linear-gradient(120deg, var(--accent-wash), var(--surface-hover));
}
.instance-placeholder-grid {
  display: grid;
  grid-template-columns: repeat(6, 1fr);
  gap: 20px;
  margin-top: 32px;
}
.instance-placeholder-grid > div {
  height: 230px;
  border-radius: var(--radius-lg);
  background: linear-gradient(160deg, var(--surface-hover), var(--accent-wash));
}
.instance-overlay {
  position: fixed;
  inset: 0;
  width: 100vw;
  max-width: none;
  height: 100dvh;
  max-height: none;
  margin: 0;
  padding: 40px 24px;
  border: 0;
  color: var(--text);
  background: color-mix(in srgb, var(--background) 72%, transparent);
  backdrop-filter: blur(24px) saturate(0.8);
  -webkit-backdrop-filter: blur(24px) saturate(0.8);
  overflow-x: hidden;
}
.instance-overlay[open] {
  display: grid;
  place-items: center;
  animation: instance-reveal 650ms var(--ease-standard) both;
}
.instance-overlay::backdrop {
  background: transparent;
}
.instance-glow {
  position: absolute;
  left: calc(50% - 280px);
  top: calc(50% - 320px);
  width: 560px;
  height: 560px;
  border-radius: 50%;
  background: radial-gradient(circle, var(--accent-wash), transparent 68%);
  pointer-events: none;
  animation: instance-breathe 7s ease-in-out infinite alternate;
}
.instance-card {
  position: relative;
  width: min(100%, 540px);
  padding: 52px 32px 34px;
  text-align: center;
  border: 1px solid var(--border-strong);
  border-radius: 32px;
  background: var(--surface-glass);
  box-shadow:
    inset 0 1px 0 var(--dialog-highlight),
    var(--shadow-floating);
  animation: instance-arrive 800ms var(--ease-standard) both;
}
.instance-brand {
  position: relative;
  width: 88px;
  margin: 0 auto 36px;
}
.instance-brand img {
  position: relative;
  display: block;
  border-radius: 26px;
  box-shadow: var(--shadow-floating);
}
.instance-orbit {
  position: absolute;
  inset: -14px;
  border: 1px solid var(--border-strong);
  border-radius: 36px;
  transform: rotate(-12deg);
}
.instance-brand > span {
  position: absolute;
  right: -7px;
  bottom: -7px;
  display: grid;
  place-items: center;
  width: 30px;
  height: 30px;
  border: 3px solid var(--surface);
  border-radius: 50%;
  background: var(--accent);
  color: var(--accent-text);
}
.instance-eyebrow {
  color: var(--subtle);
  font: 9px var(--font-mono);
  letter-spacing: 0.16em;
}
.instance-card h1 {
  margin: 14px 0 16px;
  font: 500 clamp(24px, 3vw, 32px) / 1.4 var(--font-display);
  letter-spacing: -0.025em;
}
.instance-description {
  color: var(--muted);
  font-size: 14px;
  line-height: 1.9;
  margin: 0;
}
.instance-status {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  padding: 7px 13px;
  margin: 24px 0 30px;
  border-radius: var(--radius-pill);
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
  font-size: 11px;
}
.instance-status > span {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: currentColor;
  box-shadow: 0 0 0 3px var(--accent-wash);
}
.instance-exit {
  display: flex;
  width: 100%;
  min-height: 48px;
  justify-content: center;
  gap: 10px;
  border-radius: 16px;
  transition:
    transform 220ms var(--ease-standard),
    box-shadow 220ms;
}
.instance-exit:hover:not(:disabled) {
  transform: translateY(-3px);
  box-shadow: 0 10px 28px var(--accent-wash);
}
.instance-exit:active:not(:disabled) {
  transform: translateY(0) scale(0.98);
}
.instance-footnote {
  margin: 16px 0 0;
  color: var(--subtle);
  font-size: 11px;
}
.instance-error {
  color: var(--danger);
  font-size: 13px;
  margin: 16px 0 0;
}
@keyframes instance-reveal {
  from {
    opacity: 0;
  }
  to {
    opacity: 1;
  }
}
@keyframes instance-arrive {
  from {
    opacity: 0;
    transform: translateY(20px) scale(0.96);
  }
  to {
    opacity: 1;
    transform: translateY(0) scale(1);
  }
}
@keyframes instance-breathe {
  from {
    opacity: 0.5;
    transform: scale(0.9);
  }
  to {
    opacity: 1;
    transform: scale(1.12);
  }
}
:global(:root[data-motion='reduced']) .instance-overlay,
:global(:root[data-motion='reduced']) .instance-card,
:global(:root[data-motion='reduced']) .instance-glow {
  animation: none;
}
:global(:root[data-motion='reduced']) .instance-exit {
  transition: none;
  transform: none;
}
:global(:root[data-decorations='paused']) .instance-glow {
  animation-play-state: paused;
}
@media (prefers-reduced-motion: reduce) {
  .instance-overlay[open],
  .instance-card,
  .instance-glow {
    animation: none;
  }
  .instance-exit {
    transition: none;
  }
  .instance-exit:hover:not(:disabled),
  .instance-exit:active:not(:disabled) {
    transform: none;
  }
}
@media (max-width: 600px) {
  .instance-silhouette {
    grid-template-columns: 80px 1fr;
  }
  .instance-silhouette aside {
    padding: 32px 20px;
  }
  .instance-silhouette strong,
  .instance-silhouette i {
    display: none;
  }
  .instance-card {
    padding: 40px 24px 28px;
  }
}
</style>
