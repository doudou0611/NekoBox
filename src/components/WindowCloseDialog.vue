<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { api, desktop, errorText, notify } from '../stores/library';
import {
  appSettings,
  loadAppSettings,
  saveAppSettings,
} from '../stores/settings';
import { windowClose, subscribeWindowClose } from '../stores/windowClose';
import SettingsSwitch from './settings/SettingsSwitch.vue';
import PreviewIcon from './preview/PreviewIcon.vue';
const dialog = ref<HTMLDialogElement>();
const selected = ref<'tray' | 'exit'>('tray');
const remember = ref(true);
const busy = ref(false);
const error = ref('');
const controller = new AbortController();
let opener: HTMLElement | null = null;
let animation: Animation | undefined;
watch(
  () => windowClose.open,
  async (open) => {
    if (!open) {
      dialog.value?.close();
      return;
    }
    selected.value = 'tray';
    remember.value = true;
    error.value = '';
    opener =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : null;
    await nextTick();
    if (!windowClose.open || !dialog.value?.isConnected) return;
    if (!dialog.value.open) dialog.value.showModal();
    dialog.value
      .querySelector<HTMLInputElement>('input[value="tray"]')
      ?.focus();
  },
);
async function animateClose() {
  const reduced =
    document.documentElement.dataset.motion === 'reduced' ||
    matchMedia('(prefers-reduced-motion: reduce)').matches;
  animation = dialog.value?.animate(
    [
      { opacity: 1, transform: 'translateY(0)' },
      { opacity: 0, transform: 'translateY(8px) scale(.985)' },
    ],
    { duration: reduced ? 0 : 160, easing: 'ease-in', fill: 'forwards' },
  );
  await animation?.finished.catch(() => {});
  windowClose.open = false;
  dialog.value?.close();
  animation?.cancel();
  if (opener?.isConnected) opener.focus({ preventScroll: true });
}
async function choose(action: 'cancel' | 'tray' | 'exit') {
  if (busy.value) return;
  busy.value = true;
  error.value = '';
  try {
    if (action !== 'cancel' && remember.value) {
      await loadAppSettings();
      await saveAppSettings({ ...appSettings.value, close_behavior: action }, [
        'close_behavior',
      ]);
    }
    await animateClose();
    if (desktop) await api('resolve_window_close', { action });
    else if (action !== 'cancel')
      notify(
        action === 'tray'
          ? '预览：窗口将最小化到托盘。'
          : '预览：将退出 NekoBox。',
      );
  } catch (cause) {
    windowClose.open = true;
    await nextTick();
    error.value = errorText(cause);
  } finally {
    busy.value = false;
  }
}
onMounted(
  () =>
    void subscribeWindowClose(controller.signal).catch(() =>
      notify('关闭窗口服务连接失败，请重新打开软件。'),
    ),
);
onBeforeUnmount(() => {
  controller.abort();
  animation?.cancel();
  dialog.value?.close();
});
</script>
<template>
  <Teleport to="body">
    <dialog
      ref="dialog"
      class="ui-dialog window-close-dialog"
      aria-labelledby="window-close-title"
      aria-describedby="window-close-description"
      :aria-busy="busy"
      @cancel.prevent="choose('cancel')"
    >
      <header class="close-heading">
        <div class="close-brand"><img src="/brand/nekobox.png" alt="" /></div>
        <button
          class="icon-button"
          aria-label="取消关闭"
          :disabled="busy"
          @click="choose('cancel')"
        >
          <PreviewIcon name="close" />
        </button>
      </header>
      <p class="eyebrow">UNTIL NEXT TIME</p>
      <h2 id="window-close-title">让 NekoBox 留在身边？</h2>
      <p id="window-close-description" class="close-description">
        选择关闭窗口后的行为，随时可以在设置中调整。
      </p>
      <fieldset class="close-options" :disabled="busy">
        <legend class="sr-only">关闭窗口时</legend>
        <label
          v-for="option in [
            {
              value: 'tray',
              title: '最小化到托盘',
              text: '收起窗口，下载与游戏计时继续。',
              icon: 'tray',
            },
            {
              value: 'exit',
              title: '退出软件',
              text: '结束 NekoBox，下次打开再见。',
              icon: 'power',
            },
          ]"
          :key="option.value"
          class="close-option"
          :class="{ selected: selected === option.value }"
        >
          <input
            v-model="selected"
            type="radio"
            name="window-close-action"
            :value="option.value"
            :aria-label="option.title"
          />
          <span class="close-option-icon"
            ><PreviewIcon :name="option.icon" :size="24"
          /></span>
          <span class="close-option-copy"
            ><strong>{{ option.title }}</strong
            ><small>{{ option.text }}</small></span
          >
          <span class="close-selection" aria-hidden="true"
            ><PreviewIcon
              v-if="selected === option.value"
              name="check"
              :size="15"
          /></span>
        </label>
      </fieldset>
      <div class="close-remember">
        <SettingsSwitch
          v-model="remember"
          label="记住我的选择"
          description="下次关闭时直接执行，可在设置中修改。"
          :disabled="busy"
        />
      </div>
      <p v-if="error" class="preference-error" role="alert">{{ error }}</p>
      <footer class="close-actions">
        <button class="quiet-button" :disabled="busy" @click="choose('cancel')">
          暂不关闭</button
        ><button
          class="primary-button"
          :disabled="busy"
          @click="choose(selected)"
        >
          <PreviewIcon
            :name="selected === 'tray' ? 'tray' : 'power'"
            :size="18"
          />{{
            busy
              ? '正在处理…'
              : selected === 'tray'
                ? '收起到托盘'
                : '退出 NekoBox'
          }}
        </button>
      </footer>
    </dialog>
  </Teleport>
</template>
<style scoped>
.window-close-dialog {
  width: min(540px, calc(100vw - 40px));
  padding: 30px;
  overflow: auto;
  background: var(--surface);
  color: var(--text);
}
.close-heading {
  display: flex;
  justify-content: space-between;
  align-items: flex-start;
  margin-bottom: 18px;
}
.close-brand {
  width: 68px;
  height: 68px;
  display: grid;
  place-items: center;
  border-radius: 22px;
  background: linear-gradient(145deg, var(--accent-wash), var(--surface));
  border: 1px solid var(--border);
}
.close-brand img {
  width: 54px;
  height: 54px;
  object-fit: contain;
}
.window-close-dialog h2 {
  margin: 8px 0 10px;
  font-size: calc(28px * var(--font-scale, 1));
  letter-spacing: -0.03em;
}
.close-description {
  color: var(--muted);
  font-size: var(--type-label);
  line-height: 1.8;
}
.close-options {
  border: 0;
  padding: 0;
  margin: 24px 0 18px;
  display: grid;
  gap: 12px;
}
.close-option {
  display: flex;
  align-items: center;
  gap: 15px;
  position: relative;
  padding: 18px;
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  cursor: pointer;
  background: var(--surface);
  transition:
    background 200ms var(--ease-standard),
    border-color 200ms,
    transform 200ms var(--ease-standard);
}
.close-option:hover {
  transform: translateY(-2px);
  border-color: var(--accent);
}
.close-option.selected {
  background: var(--accent-wash);
  border-color: var(--accent);
}
.close-option:focus-within {
  outline: 2px solid var(--accent);
  outline-offset: 3px;
}
.close-option input {
  position: absolute;
  width: 1px;
  height: 1px;
  opacity: 0;
}
.close-option-icon {
  color: var(--accent-ink, var(--accent));
  display: grid;
  place-items: center;
  width: 42px;
  height: 42px;
  border-radius: 14px;
  background: var(--surface);
  flex-shrink: 0;
}
.close-option-copy {
  flex: 1;
  display: grid;
  gap: 6px;
}
.close-option-copy strong {
  font-size: var(--type-body);
  font-weight: clamp(100, calc(600 + var(--body-font-weight, 400) - 400), 900);
}
.close-option-copy small {
  color: var(--muted);
  font-size: var(--type-small);
  line-height: 1.6;
}
.close-selection {
  display: grid;
  place-items: center;
  width: 21px;
  height: 21px;
  border: 1px solid var(--border-strong);
  border-radius: 50%;
  flex-shrink: 0;
}
.selected .close-selection {
  background: var(--accent);
  color: var(--accent-text);
  border-color: var(--accent);
}
.close-remember {
  padding: 0 4px;
}
.close-actions {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding-top: 22px;
  margin-top: 18px;
  border-top: 1px solid var(--border);
}
.close-actions .primary-button {
  display: flex;
  align-items: center;
  gap: 8px;
}
:root[data-motion="reduced"] .close-option {
  transition: none;
  transform: none;
}
@media (prefers-reduced-motion: reduce) {
  .close-option {
    transition: none;
    transform: none;
  }
}
@media (max-width: 480px) {
  .window-close-dialog {
    padding: 22px;
  }
  .window-close-dialog h2 {
    font-size: calc(24px * var(--font-scale, 1));
  }
  .close-option {
    padding: 14px;
    gap: 11px;
  }
}
</style>
