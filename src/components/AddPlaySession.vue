<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import {
  api,
  desktop,
  errorText,
  notify,
  refreshLibrary,
} from '../stores/library';
import PreviewIcon from './preview/PreviewIcon.vue';
import { durationText } from '../services/playtime';
const props = defineProps<{ gameId: string; running?: boolean }>();
const emit = defineEmits<{ saved: [] }>();
const expanded = ref(false),
  saving = ref(false),
  error = ref('');
function initialStart() {
  const date = new Date(Date.now() - 3600000);
  return new Date(date.getTime() - date.getTimezoneOffset() * 60000)
    .toISOString()
    .slice(0, 16);
}
const start = ref(initialStart()),
  minutes = ref(60);
let entryId = crypto.randomUUID(),
  disposed = false;
const startDate = computed(() => new Date(start.value));
const valid = computed(
  () =>
    Number.isInteger(minutes.value) &&
    minutes.value > 0 &&
    minutes.value <= 5256000 &&
    Number.isFinite(startDate.value.getTime()) &&
    startDate.value.getFullYear() >= 1970 &&
    startDate.value.getTime() + minutes.value * 60000 <= Date.now(),
);
const endText = computed(() =>
  valid.value
    ? new Date(
        startDate.value.getTime() + minutes.value * 60000,
      ).toLocaleString('zh-CN', { hour12: false })
    : '填写开始时间与分钟数后预览',
);
watch([start, minutes], () => {
  entryId = crypto.randomUUID();
  error.value = '';
});
watch(
  () => props.gameId,
  () => {
    expanded.value = false;
    start.value = initialStart();
    minutes.value = 60;
    error.value = '';
    entryId = crypto.randomUUID();
  },
);
onBeforeUnmount(() => {
  disposed = true;
});
async function save() {
  if (!valid.value || saving.value || props.running || !desktop) return;
  const gameId = props.gameId;
  saving.value = true;
  error.value = '';
  try {
    await api('add_play_session', {
      entry_id: entryId,
      game_id: gameId,
      started_at: startDate.value.toISOString(),
      duration_minutes: minutes.value,
    });
    if (!disposed && gameId === props.gameId) {
      entryId = crypto.randomUUID();
      expanded.value = false;
      emit('saved');
      notify('游玩记录已补录。');
    }
    try {
      await refreshLibrary();
    } catch {
      notify('记录已保存，游戏库刷新失败，请重试刷新。');
    }
  } catch (cause) {
    if (!disposed && gameId === props.gameId) error.value = errorText(cause);
  } finally {
    saving.value = false;
  }
}
</script>
<template>
  <section v-if="desktop" class="record-tool" aria-label="补录游玩记录">
    <header class="record-tool-heading">
      <div class="record-tool-title">
        <span class="record-tool-icon"
          ><PreviewIcon name="clock" :size="19"
        /></span>
        <div>
          <h3>补录游玩记录</h3>
          <p>把遗漏的时光，留回这段故事。</p>
        </div>
      </div>
      <button
        type="button"
        class="secondary-button"
        :aria-expanded="expanded"
        :disabled="saving || running"
        @click="expanded = !expanded"
      >
        <PreviewIcon :name="expanded ? 'chevron-down' : 'plus'" :size="16" />{{
          expanded ? '收起' : '新增游玩记录'
        }}
      </button>
    </header>
    <p v-if="running" class="record-tool-hint">
      游戏正在计时，结束后即可补录。
    </p>
    <Transition name="record-expand">
      <form v-if="expanded" class="record-tool-form" @submit.prevent="save">
        <div class="record-tool-fields">
          <label
            >开始时间<input
              v-model="start"
              aria-label="补录开始时间"
              type="datetime-local"
              min="1970-01-01T00:00"
              required
              :disabled="saving"
          /></label>
          <label
            >游玩分钟数
            <div class="record-tool-number">
              <input
                v-model.number="minutes"
                aria-label="补录游玩分钟数"
                type="number"
                min="1"
                max="5256000"
                step="1"
                required
                :disabled="saving"
              /><span>分钟</span>
            </div></label
          >
        </div>
        <div class="record-tool-preview" aria-live="polite">
          <PreviewIcon name="clock" :size="15" /><span
            >结束于 {{ endText
            }}<small v-if="valid">
              · {{ durationText(minutes * 60) }}</small
            ></span
          >
        </div>
        <p class="record-tool-hint">
          开始时间使用本机时区。保存后计入游玩时长、活动日历与排行；结束时间不能晚于现在，也不能与这部作品已有的记录重叠。
        </p>
        <p v-if="error" class="record-tool-error" role="alert">{{ error }}</p>
        <div class="record-tool-actions">
          <button
            class="primary-button"
            :disabled="!valid || saving || running"
          >
            {{ saving ? '正在保存…' : '保存游玩记录' }}</button
          ><button
            class="quiet-button"
            type="button"
            :disabled="saving"
            @click="expanded = false"
          >
            取消
          </button>
        </div>
      </form>
    </Transition>
  </section>
</template>
<style scoped>
.record-tool {
  margin-top: 28px;
  padding: 24px;
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  background: var(--content-card-surface, var(--surface));
}
.record-tool-heading,
.record-tool-title,
.record-tool-actions {
  display: flex;
  align-items: center;
  gap: 14px;
}
.record-tool-heading {
  justify-content: space-between;
  gap: 20px;
}
.record-tool-title {
  min-width: 0;
}
.record-tool-icon {
  display: grid;
  place-items: center;
  width: 42px;
  height: 42px;
  flex-shrink: 0;
  border-radius: var(--radius-control);
  color: var(--accent-ink, var(--accent));
  background: var(--accent-wash);
}
.record-tool h3 {
  margin: 0 0 5px;
  font-size: var(--type-body);
}
.record-tool-heading p,
.record-tool-hint {
  margin: 0;
  color: var(--muted);
  font-size: var(--type-small);
  line-height: 1.8;
}
.record-tool-form {
  padding-top: 24px;
  margin-top: 20px;
  border-top: 1px solid var(--border);
}
.record-tool-fields {
  display: grid;
  grid-template-columns: minmax(0, 1.4fr) minmax(0, 1fr);
  gap: 18px;
}
.record-tool-fields label {
  display: grid;
  gap: 9px;
  font-size: var(--type-small);
  min-width: 0;
}
.record-tool input {
  width: 100%;
  min-width: 0;
  box-sizing: border-box;
  padding: 11px 12px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  background: var(--surface);
  color: var(--text);
  font: inherit;
  color-scheme: light dark;
}
.record-tool input:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
}
.record-tool-number {
  display: flex;
  align-items: center;
  gap: 10px;
  color: var(--muted);
}
.record-tool-number input {
  flex: 1;
}
.record-tool-preview {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 13px 15px;
  margin: 18px 0 10px;
  border-radius: var(--radius-control);
  background: var(--accent-wash);
  color: var(--accent-ink, var(--text));
  font-size: var(--type-small);
  line-height: 1.7;
}
.record-tool-actions {
  margin-top: 18px;
}
.record-tool-error {
  color: var(--danger);
  font-size: var(--type-small);
  line-height: 1.7;
}
.record-expand-enter-active,
.record-expand-leave-active {
  transition:
    opacity var(--feedback-duration) var(--ease-standard),
    transform var(--feedback-duration) var(--ease-standard);
}
.record-expand-enter-from,
.record-expand-leave-to {
  opacity: 0;
  transform: translateY(-8px);
}
@media (max-width: 600px) {
  .record-tool {
    padding: 18px;
  }
  .record-tool-heading {
    align-items: flex-start;
    flex-direction: column;
  }
  .record-tool-fields {
    grid-template-columns: 1fr;
  }
  .record-tool-heading > button {
    width: 100%;
    justify-content: center;
  }
}
:global(:root[data-motion='reduced'] .record-expand-enter-active),
:global(:root[data-motion='reduced'] .record-expand-leave-active) {
  transition: none;
}
@media (prefers-reduced-motion: reduce) {
  .record-expand-enter-active,
  .record-expand-leave-active {
    transition: none;
  }
}
</style>
