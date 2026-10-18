<script setup lang="ts">
import { formatPath } from '../services/pathDisplay';
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue';
import { useRouter } from 'vue-router';
import {
  api,
  errorText,
  loadDetail,
  local,
  notify,
  preview,
  refreshLibrary,
} from '../stores/library';
import { installationOptions } from '../services/installationVersions';
import PreviewIcon from './preview/PreviewIcon.vue';

const props = defineProps<{
  gameId: string;
  mode: 'version' | 'library';
  installId?: string;
}>();
const open = defineModel<boolean>({ required: true });
const emit = defineEmits<{ busy: [value: boolean] }>();
const router = useRouter();
const dialog = ref<HTMLDialogElement>();
const cancelButton = ref<HTMLButtonElement>();
const selected = ref('');
const busy = ref(false);
const error = ref('');
const closing = ref(false);
const record = computed(() => local.records[props.gameId]);
const options = computed(() =>
  installationOptions(record.value?.installations ?? []),
);
const current = computed(() =>
  options.value.find((option) => option.value === selected.value),
);
const title = computed(() => record.value?.title ?? '此作品');
let opener: HTMLElement | null = null;
let animation: Animation | undefined;

watch(open, async (value) => {
  if (value) {
    error.value = '';
    selected.value =
      props.installId ??
      record.value?.preferred_installation_id ??
      options.value[0]?.value ??
      '';
    opener =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : null;
    await nextTick();
    if (!open.value || !dialog.value?.isConnected) return;
    if (!dialog.value.open) dialog.value.showModal();
    cancelButton.value?.focus();
  } else if (dialog.value?.open) dialog.value.close();
});
watch(
  () => props.gameId,
  () => {
    open.value = false;
  },
);
async function close() {
  if (busy.value || closing.value) return;
  closing.value = true;
  const reduced =
    document.documentElement.dataset.motion === 'reduced' ||
    matchMedia('(prefers-reduced-motion: reduce)').matches;
  animation = dialog.value?.animate(
    [
      { opacity: 1, transform: 'translateY(0)' },
      { opacity: 0, transform: 'translateY(6px)' },
    ],
    { duration: reduced ? 0 : 160, easing: 'ease-in', fill: 'forwards' },
  );
  await animation?.finished.catch(() => {});
  open.value = false;
  animation?.cancel();
  closing.value = false;
  if (opener?.isConnected) opener.focus({ preventScroll: true });
}
function closed() {
  if (!dialog.value?.open) open.value = false;
}
async function confirm() {
  if (
    busy.value ||
    closing.value ||
    (props.mode === 'version' && !current.value)
  )
    return;
  const gameId = props.gameId;
  const mode = props.mode;
  const label = current.value?.label;
  busy.value = true;
  emit('busy', true);
  error.value = '';
  try {
    if (mode === 'version') {
      const detail = await api('remove_installation', {
        install_id: selected.value,
        confirmed: true,
      });
      local.records[gameId] = detail;
      await loadDetail(gameId);
      await refreshLibrary();
      busy.value = false;
      await close();
      notify(`已移除 ${label} 版本，游戏资料、存档和游玩记录已保留。`);
    } else {
      if (!(await api('remove_game', { id: gameId, confirmed: true })))
        throw new Error('作品已不存在，请刷新游戏库。');
      busy.value = false;
      await close();
      delete local.records[gameId];
      preview.games = preview.games.filter((game) => game.game_id !== gameId);
      await refreshLibrary();
      notify('已移出游戏库，磁盘上的游戏与存档文件保留。');
    }
    if (mode === 'library' && props.gameId === gameId)
      await router.replace('/games');
  } catch (cause) {
    if (props.gameId === gameId) error.value = errorText(cause);
  } finally {
    busy.value = false;
    emit('busy', false);
  }
}
onBeforeUnmount(() => {
  animation?.cancel();
  dialog.value?.close();
});
</script>

<template>
  <Teleport to="body">
    <dialog
      ref="dialog"
      class="ui-dialog game-removal-dialog"
      :aria-label="mode === 'version' ? '确认移除游戏版本' : '确认移出游戏库'"
      @cancel.prevent="close"
      @close="closed"
    >
      <header class="removal-heading">
        <span class="removal-emblem"
          ><PreviewIcon
            :name="mode === 'version' ? 'folder' : 'trash'"
            :size="23"
        /></span>
        <div>
          <p class="eyebrow">
            {{ mode === 'version' ? 'KEEP YOUR STORY' : 'LIBRARY RECORD' }}
          </p>
          <h2>{{ mode === 'version' ? '移除游戏版本？' : '移出游戏库？' }}</h2>
        </div>
      </header>
      <p class="removal-work">{{ title }}</p>
      <template v-if="mode === 'version'">
        <p class="removal-description">
          只移除所选版本的启动入口。作品仍在游戏库中，游玩时长、记录、存档关联与截图都会保留；磁盘文件不受影响。
        </p>
        <fieldset
          class="removal-versions"
          :disabled="busy"
          aria-label="选择要移除的版本"
        >
          <label
            v-for="option in options"
            :key="option.value"
            class="removal-version"
            :class="{ selected: selected === option.value }"
          >
            <input
              v-model="selected"
              type="radio"
              name="removal-version"
              :value="option.value"
            />
            <span class="removal-radio" aria-hidden="true"
              ><PreviewIcon
                v-if="selected === option.value"
                name="check"
                :size="14"
            /></span>
            <span class="removal-version-copy"
              ><strong>{{ option.label }}</strong
              ><small>{{ formatPath(option.path) }}</small></span
            >
          </label>
        </fieldset>
        <p v-if="options.length === 1" class="removal-retained">
          <PreviewIcon
            name="clock"
            :size="16"
          />这是最后一个版本。移除后可重新导入，继续已有的游玩记录。
        </p>
        <p v-if="!options.length" class="removal-description">
          已经没有可移除的版本。
        </p>
      </template>
      <template v-else>
        <p class="removal-description">
          将删除此作品在软件中的资料、游玩记录、分组关联、存档配置及截图索引。重新导入不会自动恢复这些记录。
        </p>
        <p class="removal-retained">
          <PreviewIcon
            name="folder"
            :size="16"
          />磁盘上的游戏、存档、备份与截图文件不会被删除。
        </p>
      </template>
      <p v-if="error" class="removal-error" role="alert">{{ error }}</p>
      <footer class="removal-actions">
        <button
          ref="cancelButton"
          class="secondary-button"
          :disabled="busy || closing"
          @click="close"
        >
          {{ mode === 'version' ? '保留版本' : '留在游戏库' }}
        </button>
        <button
          class="primary-button removal-confirm"
          :disabled="busy || closing || (mode === 'version' && !current)"
          @click="confirm"
        >
          <PreviewIcon name="trash" :size="16" />{{
            busy
              ? '正在移除…'
              : mode === 'version'
                ? '确认移除版本'
                : '确认移出游戏库'
          }}
        </button>
      </footer>
    </dialog>
  </Teleport>
</template>

<style scoped>
.game-removal-dialog {
  width: min(560px, calc(100vw - 32px));
}
.removal-heading {
  display: flex;
  align-items: center;
  gap: 16px;
}
.removal-heading h2,
.removal-heading p {
  margin: 0;
}
.removal-heading .eyebrow {
  margin-bottom: 6px;
}
.removal-emblem {
  display: grid;
  place-items: center;
  flex: 0 0 52px;
  height: 52px;
  border: 1px solid var(--border);
  border-radius: 16px;
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
}
.removal-work {
  font-weight: clamp(100, calc(600 + var(--body-font-weight, 400) - 400), 900);
  margin: 24px 0 10px;
  overflow-wrap: anywhere;
}
.removal-description {
  color: var(--muted);
  line-height: 1.8;
  font-size: calc(14px * var(--font-scale, 1));
}
.removal-versions {
  display: grid;
  gap: 8px;
  min-width: 0;
  border: 0;
  padding: 0;
  margin: 20px 0;
  max-height: 240px;
  overflow: auto;
}
.removal-version {
  position: relative;
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 14px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  cursor: pointer;
  transition:
    background var(--feedback-duration) var(--ease-standard),
    border-color var(--feedback-duration) var(--ease-standard);
}
.removal-version.selected {
  border-color: var(--accent-ink, var(--accent));
  background: var(--accent-wash);
}
.removal-version:has(input:focus-visible) {
  outline: 2px solid var(--accent-ink, var(--accent));
  outline-offset: -3px;
}
.removal-version input {
  position: absolute;
  width: 1px;
  height: 1px;
  opacity: 0;
}
.removal-radio {
  width: 20px;
  height: 20px;
  flex: 0 0 20px;
  display: grid;
  place-items: center;
  border: 1px solid var(--border-strong);
  border-radius: 6px;
}
.selected .removal-radio {
  background: var(--accent);
  color: var(--accent-text);
  border-color: transparent;
}
.removal-version-copy {
  min-width: 0;
  display: grid;
  gap: 5px;
}
.removal-version-copy small {
  color: var(--muted);
  overflow-wrap: anywhere;
  line-height: 1.5;
}
.removal-retained {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  color: var(--muted);
  background: var(--surface-hover);
  border-radius: var(--radius-control);
  padding: 14px;
  font-size: calc(13px * var(--font-scale, 1));
  line-height: 1.7;
}
.removal-retained svg {
  flex: 0 0 16px;
  margin-top: 3px;
}
.removal-error {
  color: var(--danger);
  line-height: 1.6;
}
.removal-actions {
  display: flex;
  justify-content: flex-end;
  gap: 12px;
  margin-top: 24px;
}
.removal-confirm {
  background: color-mix(in srgb, var(--danger) 18%, var(--surface));
  border-color: color-mix(in srgb, var(--danger) 45%, transparent);
  color: var(--danger);
}
@media (max-width: 560px) {
  .removal-actions button {
    flex: 1;
    padding-inline: 12px;
  }
}
@media (prefers-reduced-motion: reduce) {
  .removal-version {
    transition: none;
  }
}
:root[data-motion='reduced'] .removal-version {
  transition: none;
}
</style>
