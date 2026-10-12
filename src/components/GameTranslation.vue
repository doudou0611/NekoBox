<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { RouterLink } from 'vue-router';
import {
  api,
  applyGameDetail,
  desktop,
  errorText,
  notify,
} from '../stores/library';
import type { TranslationField } from '../types/translation';
import PreviewIcon from './preview/PreviewIcon.vue';

const props = defineProps<{
  gameId: string;
  locked?: boolean;
  blocked?: boolean;
  dirty?: boolean;
}>();
const emit = defineEmits<{ busy: [value: boolean] }>();
const fields = ref<TranslationField[]>(['description']);
const options: {
  value: TranslationField;
  label: string;
  description: string;
}[] = [
  { value: 'title', label: '名称', description: '展廊与详情标题' },
  { value: 'description', label: '简介', description: '故事与作品介绍' },
  { value: 'source_tags', label: '标签', description: '来源提供的标签' },
];
const busy = ref(false);
const error = ref('');
const message = ref('');
const disabled = computed(
  () => !desktop || props.locked || props.blocked || busy.value,
);
watch(
  () => props.gameId,
  () => {
    fields.value = ['description'];
    error.value = '';
    message.value = '';
  },
);
async function translate() {
  if (disabled.value || !fields.value.length) return;
  const id = props.gameId;
  const selected = [...fields.value];
  busy.value = true;
  emit('busy', true);
  error.value = '';
  message.value = '';
  try {
    const result = await api('translate_game_metadata', {
      game_id: id,
      fields: selected,
    });
    applyGameDetail(result.game);
    if (props.gameId !== id) return;
    const labels = options
      .filter((option) => result.translated_fields.includes(option.value))
      .map((option) => option.label);
    message.value = labels.length
      ? `${labels.join('、')}已翻译为简体中文。原文与来源已保留。`
      : result.message;
    notify(message.value);
  } catch (e) {
    if (props.gameId === id) error.value = errorText(e);
  } finally {
    busy.value = false;
    emit('busy', false);
  }
}
</script>

<template>
  <section
    class="workspace-card game-translation"
    data-info-section="translation"
    aria-labelledby="game-translation-title"
    :aria-busy="busy"
  >
    <header class="workspace-card-heading">
      <span class="translation-emblem"
        ><PreviewIcon name="spark" :size="21"
      /></span>
      <div>
        <h3 id="game-translation-title">单独翻译资料</h3>
        <p>为当前作品选择本次翻译内容，译为简体中文。</p>
      </div>
      <span class="translation-badge">仅本次</span>
    </header>
    <fieldset class="translation-choices" :disabled="disabled">
      <legend class="sr-only">本次翻译内容</legend>
      <label
        v-for="option in options"
        :key="option.value"
        class="translation-choice"
        :class="{ selected: fields.includes(option.value) }"
      >
        <input
          v-model="fields"
          type="checkbox"
          :value="option.value"
          :aria-label="`本次翻译${option.label}`"
        />
        <span class="translation-check" aria-hidden="true"
          ><PreviewIcon
            v-if="fields.includes(option.value)"
            name="check"
            :size="14"
        /></span>
        <span
          ><strong>{{ option.label }}</strong
          ><small>{{ option.description }}</small></span
        >
      </label>
    </fieldset>
    <p class="translation-note">
      独立于自动翻译开关、语言条件和范围，使用设置中保存的翻译服务。已有中文与手工内容保留。
    </p>
    <p v-if="error" class="workspace-error" role="alert">{{ error }}</p>
    <p v-else-if="message" class="translation-result" role="status">
      <PreviewIcon name="check" :size="16" />{{ message }}
    </p>
    <p v-else-if="locked" class="translation-note">
      元数据已锁定，请先解锁后翻译。
    </p>
    <p v-else-if="dirty" class="translation-note">
      请先保存或重新载入未保存的修改，再翻译。
    </p>
    <p v-else-if="!desktop" class="translation-note">
      请在桌面软件中翻译作品资料。
    </p>
    <footer class="translation-actions">
      <RouterLink to="/settings" class="translation-settings"
        >配置翻译服务<PreviewIcon name="arrow" :size="14"
      /></RouterLink>
      <button
        type="button"
        class="primary-button"
        :disabled="disabled || !fields.length"
        @click="translate"
      >
        <PreviewIcon :name="busy ? 'clock' : 'spark'" :size="17" />{{
          busy ? '正在翻译…' : '翻译所选内容'
        }}
      </button>
    </footer>
  </section>
</template>

<style scoped>
.game-translation {
  border-color: color-mix(in srgb, var(--accent) 22%, var(--border));
}
.translation-emblem {
  display: grid;
  place-items: center;
  width: 38px;
  height: 38px;
  flex-shrink: 0;
  border-radius: 12px;
  color: var(--accent);
  background: color-mix(in srgb, var(--accent) 11%, transparent);
}
.translation-badge {
  margin-left: auto;
  flex-shrink: 0;
  font-size: calc(11px * var(--font-scale, 1));
  color: var(--accent);
  padding: 5px 9px;
  border-radius: 99px;
  background: color-mix(in srgb, var(--accent) 9%, transparent);
}
.translation-choices {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 10px;
  border: 0;
  margin: 0;
  padding: 0;
  min-width: 0;
}
.translation-choice {
  display: flex;
  align-items: center;
  gap: 12px;
  position: relative;
  padding: 15px;
  border: 1px solid var(--border);
  border-radius: 13px;
  cursor: pointer;
  transition:
    background 180ms ease,
    border-color 180ms ease;
}
.translation-choice.selected {
  border-color: color-mix(in srgb, var(--accent) 48%, var(--border));
  background: color-mix(in srgb, var(--accent) 7%, transparent);
}
.translation-choice input {
  position: absolute;
  opacity: 0;
  width: 1px;
  height: 1px;
}
.translation-choice:has(input:focus-visible) {
  outline: 2px solid var(--accent);
  outline-offset: 3px;
}
.translation-check {
  display: grid;
  place-items: center;
  width: 20px;
  height: 20px;
  flex-shrink: 0;
  border: 1px solid var(--border);
  border-radius: 6px;
}
.selected .translation-check {
  background: var(--accent);
  border-color: var(--accent);
  color: white;
}
.translation-choice strong {
  display: block;
  font-size: calc(13px * var(--font-scale, 1));
}
.translation-choice small {
  display: block;
  margin-top: 3px;
  font-size: calc(11px * var(--font-scale, 1));
  color: var(--muted);
}
.translation-choices:disabled {
  opacity: 0.6;
}
.translation-choices:disabled .translation-choice {
  cursor: default;
}
.translation-note {
  font-size: calc(12px * var(--font-scale, 1));
  line-height: 1.7;
  color: var(--muted);
  margin: 0;
}
.translation-result {
  display: flex;
  align-items: center;
  gap: 7px;
  font-size: calc(12px * var(--font-scale, 1));
  color: var(--accent);
  margin: 0;
}
.translation-actions {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}
.translation-settings {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: calc(12px * var(--font-scale, 1));
  color: var(--muted);
  text-decoration: none;
}
.translation-settings:hover {
  color: var(--accent);
}
.translation-actions .primary-button {
  min-height: 44px;
}
@media (max-width: 600px) {
  .translation-choices {
    grid-template-columns: 1fr;
  }
  .translation-choice {
    padding: 12px 14px;
  }
  .translation-actions {
    flex-wrap: wrap;
  }
}
@media (prefers-reduced-motion: reduce) {
  .translation-choice {
    transition: none;
  }
}
</style>
