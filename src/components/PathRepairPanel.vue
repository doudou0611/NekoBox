<script setup lang="ts">
import { formatPath } from '../services/pathDisplay';
import PathInput from './PathInput.vue';
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { open } from '@tauri-apps/plugin-dialog';
import {
  api,
  desktop,
  errorText,
  notify,
  refreshLibrary,
} from '../stores/library';
import type { RelocationRequest, RelocationPreview } from '../types/relocation';
import PreviewIcon from './preview/PreviewIcon.vue';
const props = defineProps<{ installId: string; sourcePath?: string }>();
const emit = defineEmits<{ saved: [] }>();
const expanded = ref(false),
  source = ref(props.sourcePath ?? ''),
  target = ref('');
const busy = ref(false),
  error = ref(''),
  preview = ref<RelocationPreview | null>(null);
const ready = computed(
  () => preview.value?.items.filter((i) => i.ready).length ?? 0,
);
let generation = 0,
  disposed = false;
function request(): RelocationRequest {
  return {
    install_id: props.installId,
    expected_path: source.value.trim(),
    directory: target.value.trim(),
  };
}
watch([source, target], () => {
  generation++;
  preview.value = null;
  error.value = '';
});
watch(
  () => [props.installId, props.sourcePath],
  () => {
    generation++;
    source.value = props.sourcePath ?? '';
    target.value = '';
    preview.value = null;
    error.value = '';
  },
);
onBeforeUnmount(() => {
  disposed = true;
  generation++;
});
async function choose() {
  if (busy.value) return;
  busy.value = true;
  error.value = '';
  const owner = ++generation;
  try {
    const selected = await open({
      directory: true,
      multiple: false,
      title: '选择游戏现在所在的文件夹',
    });
    if (!disposed && owner === generation && typeof selected === 'string')
      target.value = selected;
  } catch (cause) {
    if (!disposed && owner === generation) error.value = errorText(cause);
  } finally {
    busy.value = false;
  }
}
async function inspect() {
  if (busy.value || !desktop || !source.value.trim() || !target.value.trim())
    return;
  busy.value = true;
  error.value = '';
  preview.value = null;
  const owner = ++generation;
  try {
    const result = await api('preview_relocation', request());
    if (!disposed && owner === generation) preview.value = result;
  } catch (cause) {
    if (!disposed && owner === generation) error.value = errorText(cause);
  } finally {
    busy.value = false;
  }
}
async function save() {
  if (!preview.value || !ready.value || busy.value) return;
  const owner = ++generation;
  busy.value = true;
  error.value = '';
  try {
    const changed = await api('confirm_relocation', {
      request: request(),
      fingerprint: preview.value.fingerprint,
      confirmed: true,
    });
    if (!disposed && owner === generation) {
      preview.value = null;
      expanded.value = false;
      emit('saved');
      notify(`已修复 ${changed} 个安装版本的路径。`);
    }
    try {
      await refreshLibrary();
    } catch {
      notify('路径已保存，游戏库刷新失败，请重试刷新。');
    }
  } catch (cause) {
    if (!disposed && owner === generation) {
      error.value = errorText(cause);
      preview.value = null;
    }
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <section class="path-repair" aria-label="重新定位游戏版本">
    <header class="path-repair-heading">
      <div class="path-repair-title">
        <span class="path-repair-icon"
          ><PreviewIcon name="folder" :size="19"
        /></span>
        <div>
          <h3>游戏搬家了？</h3>
          <p>找到现在的位置，继续原来的故事。</p>
        </div>
      </div>
      <button
        type="button"
        class="secondary-button"
        :disabled="busy || !desktop"
        :aria-expanded="expanded"
        @click="expanded = !expanded"
      >
        {{ expanded ? '收起' : '重新定位此版本'
        }}<PreviewIcon name="chevron-down" :size="15" />
      </button>
    </header>
    <Transition name="path-expand"
      ><div v-if="expanded" class="path-repair-body">
        <p class="path-repair-hint">
          选择已移动游戏的实际目录。这里只更新路径记录，原安装版本、资料、游玩历史与存档快照继续保留。
        </p>
        <form @submit.prevent="inspect">
          <label
            >原安装目录<PathInput
              v-model="source"
              aria-label="原游戏目录"
              readonly
              :disabled="busy"
              placeholder="填写原来的完整目录路径"
              required
          /></label>
          <label
            >现在的游戏目录<span class="path-repair-input"
              ><PathInput
                v-model="target"
                aria-label="新游戏目录"
                :disabled="busy"
                placeholder="选择移动后的目录"
                required
              /><button
                type="button"
                class="secondary-button"
                :disabled="busy"
                @click="choose"
              >
                <PreviewIcon name="folder" :size="15" />选择目录
              </button></span
            ></label
          >
          <div class="path-repair-actions">
            <button
              class="secondary-button"
              :disabled="busy || !source.trim() || !target.trim()"
            >
              {{ busy ? '正在处理…' : '预览路径修改' }}
            </button>
          </div>
        </form>
        <div v-if="preview" class="path-repair-results" aria-live="polite">
          <p v-if="!preview.items.length" class="path-repair-hint">
            没有找到该原目录下的安装版本，请核对路径。
          </p>
          <template v-else
            ><p class="path-repair-summary">
              可修复 {{ ready }} 项 · 跳过 {{ preview.items.length - ready }} 项
            </p>
            <ul>
              <li
                v-for="item in preview.items"
                :key="item.install_id"
                :class="{ 'is-blocked': !item.ready }"
              >
                <header>
                  <strong>{{ item.title }}</strong
                  ><span>{{ item.ready ? '可以修复' : '暂不修改' }}</span>
                </header>
                <p>{{ formatPath(item.old_path) }}</p>
                <p class="path-repair-destination">
                  <PreviewIcon name="arrow" :size="13" />{{
                    formatPath(item.new_path)
                  }}
                </p>
                <small>{{ item.message }}</small>
              </li>
            </ul>
            <button
              class="primary-button"
              :disabled="busy || !ready"
              @click="save"
            >
              {{ busy ? '正在保存…' : `确认修复 ${ready} 项` }}
            </button></template
          >
        </div>
        <p v-if="error" role="alert" class="path-repair-error">{{ error }}</p>
      </div></Transition
    >
  </section>
</template>
<style scoped>
.path-repair {
  padding: 24px;
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  background: var(--content-card-surface, var(--surface));
  margin: 20px 0;
}
.path-repair-heading,
.path-repair-title,
.path-repair-input,
.path-repair-results li header {
  display: flex;
  align-items: center;
  gap: 14px;
}
.path-repair-heading,
.path-repair-results li header {
  justify-content: space-between;
}
.path-repair-title {
  min-width: 0;
}
.path-repair-icon {
  width: 42px;
  height: 42px;
  display: grid;
  place-items: center;
  flex-shrink: 0;
  border-radius: var(--radius-control);
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
}
.path-repair h3 {
  margin: 0 0 5px;
  font-size: var(--type-body);
}
.path-repair-heading p,
.path-repair-hint {
  margin: 0;
  color: var(--muted);
  font-size: var(--type-small);
  line-height: 1.8;
}
.path-repair-body {
  margin-top: 20px;
  padding-top: 20px;
  border-top: 1px solid var(--border);
}
.path-repair form {
  display: grid;
  gap: 18px;
  margin: 20px 0;
}
.path-repair label {
  display: grid;
  gap: 9px;
  font-size: var(--type-small);
  min-width: 0;
}
.path-repair input {
  width: 100%;
  min-width: 0;
  box-sizing: border-box;
  padding: 11px 12px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  background: var(--surface);
  color: var(--text);
  font: inherit;
}
.path-repair input:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
}
.path-repair-input > input {
  flex: 1;
}
.path-repair-input > button {
  flex-shrink: 0;
}
.path-repair-results ul {
  list-style: none;
  padding: 0;
  margin: 16px 0;
  display: grid;
  gap: 12px;
  max-height: 380px;
  overflow: auto;
}
.path-repair-results li {
  padding: 16px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  background: var(--surface-hover);
  font-size: var(--type-small);
}
.path-repair-results li p {
  margin: 8px 0;
  overflow-wrap: anywhere;
  color: var(--muted);
  line-height: 1.6;
}
.path-repair-results li span,
.path-repair-summary {
  color: var(--accent-ink, var(--accent));
}
.path-repair-results li small {
  color: var(--muted);
  line-height: 1.7;
}
.path-repair-destination {
  display: flex;
  align-items: center;
  gap: 8px;
}
.path-repair-results .is-blocked span,
.path-repair-error {
  color: var(--danger);
}
.path-expand-enter-active,
.path-expand-leave-active {
  transition:
    opacity var(--feedback-duration) var(--ease-standard),
    transform var(--feedback-duration) var(--ease-standard);
}
.path-expand-enter-from,
.path-expand-leave-to {
  opacity: 0;
  transform: translateY(-8px);
}
@media (max-width: 600px) {
  .path-repair {
    padding: 18px;
  }
  .path-repair-heading {
    align-items: stretch;
    flex-direction: column;
  }
  .path-repair-input {
    align-items: stretch;
    flex-direction: column;
  }
  .path-repair-results li header {
    align-items: flex-start;
  }
}
:global(:root[data-motion='reduced'] .path-expand-enter-active),
:global(:root[data-motion='reduced'] .path-expand-leave-active) {
  transition: none;
}
@media (prefers-reduced-motion: reduce) {
  .path-expand-enter-active,
  .path-expand-leave-active {
    transition: none;
  }
}
</style>
