<script setup lang="ts">
import { computed, ref } from 'vue';
import SettingsSwitch from './settings/SettingsSwitch.vue';
import {
  normalizeBackgroundArt,
  type BackgroundArtPolicy,
} from '../services/metadataPolicy';
const props = defineProps<{
  policy: BackgroundArtPolicy;
  disabled?: boolean;
  selective?: boolean;
}>();
const emit = defineEmits<{ change: [BackgroundArtPolicy] }>();
const open = ref(false);
const policy = computed(() => normalizeBackgroundArt(props.policy));
const sourceLabels = { steam: 'Steam', kun: '鲲 Galgame' };
const summary = computed(() =>
  policy.value.sources.length
    ? policy.value.sources.map((source) => sourceLabels[source]).join(' → ')
    : '保留现有横版封面',
);
function change(value: Partial<BackgroundArtPolicy>) {
  emit('change', { ...policy.value, ...value });
}
</script>
<template>
  <article
    class="background-art-field"
    :class="{ expanded: open }"
    data-background-policy
  >
    <div class="background-field-heading-wrap">
      <input
        v-if="selective"
        type="checkbox"
        aria-label="刮削横版封面"
        :checked="policy.cache_on_scrape"
        :disabled="disabled"
        @change="
          change({
            cache_on_scrape: ($event.target as HTMLInputElement).checked,
          })
        "
      />
      <button
        type="button"
        class="background-field-heading"
        :aria-expanded="open"
        @click="open = !open"
      >
        <strong>横版封面</strong><span>{{ summary }}</span
        ><span class="background-field-chevron" aria-hidden="true">⌄</span>
      </button>
    </div>
    <div class="background-field-expand" :inert="!open">
      <div>
        <div class="background-field-editor">
          <p>用于首页与沉浸模式，与上方游戏库封面分别保存。</p>
          <label class="background-source-choice"
            >横版封面来源<select
              aria-label="横版封面来源"
              :value="policy.sources.join(',')"
              :disabled="disabled"
              @change="
                change({
                  sources: ($event.target as HTMLSelectElement).value
                    .split(',')
                    .filter(Boolean) as BackgroundArtPolicy['sources'],
                })
              "
            >
              <option value="steam,kun">Steam → 鲲 Galgame</option>
              <option value="kun,steam">鲲 Galgame → Steam</option>
              <option value="steam">仅 Steam</option>
              <option value="kun">仅鲲 Galgame</option>
              <option value="">保留现有横版封面，不联网获取</option>
            </select></label
          >
          <SettingsSwitch
            v-if="!selective"
            :model-value="policy.cache_on_scrape"
            label="刮削时缓存横版封面"
            :disabled="disabled"
            @update:model-value="change({ cache_on_scrape: $event })"
          />
          <p>
            开启后在刮削时提前下载；展示时优先使用本地图片，下载失败保留已有横版封面。
          </p>
        </div>
      </div>
    </div>
  </article>
</template>
<style scoped>
.background-art-field {
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--surface);
  overflow: hidden;
}
.background-field-heading-wrap {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 0 16px;
}
.background-field-heading-wrap > input {
  accent-color: var(--accent);
  width: 17px;
  height: 17px;
  flex-shrink: 0;
}
.background-field-heading {
  display: grid;
  grid-template-columns: 120px minmax(0, 1fr) 20px;
  align-items: center;
  gap: 12px;
  width: 100%;
  padding: 16px 0;
  color: var(--text);
  border: 0;
  background: transparent;
  text-align: left;
  cursor: pointer;
}
.background-field-heading > span {
  color: var(--muted);
  font-size: var(--type-small);
  line-height: 1.5;
  overflow-wrap: anywhere;
}
.background-field-chevron {
  transition: transform 260ms var(--ease-standard);
}
.expanded .background-field-chevron {
  transform: rotate(180deg);
}
.background-field-expand {
  display: grid;
  grid-template-rows: 0fr;
  opacity: 0;
  transition:
    grid-template-rows 280ms var(--ease-standard),
    opacity 220ms var(--ease-standard);
}
.background-field-expand > div {
  min-height: 0;
  overflow: hidden;
  visibility: hidden;
}
.expanded .background-field-expand {
  grid-template-rows: 1fr;
  opacity: 1;
}
.expanded .background-field-expand > div {
  visibility: visible;
}
.background-field-editor {
  padding: 0 16px 16px;
}
.background-field-editor p {
  color: var(--muted);
  font-size: var(--type-small);
  line-height: 1.7;
  margin: 0 0 12px;
}
.background-field-editor p:last-child {
  margin: 12px 0 0;
}
.background-source-choice {
  display: grid;
  gap: 9px;
  max-width: 420px;
  color: var(--muted);
  font-size: var(--type-small);
  margin-bottom: 12px;
}
.background-source-choice select {
  font: inherit;
  color: var(--text);
  border: 1px solid var(--border-strong);
  border-radius: var(--radius-control);
  background: var(--surface-hover);
  padding: 11px 12px;
  width: 100%;
  min-width: 0;
}
.background-field-heading:focus-visible,
.background-source-choice select:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: -3px;
}
@media (max-width: 640px) {
  .background-field-heading {
    grid-template-columns: minmax(0, 1fr) 20px;
    gap: 6px;
  }
  .background-field-heading > span:nth-child(2) {
    grid-column: 1;
    grid-row: 2;
  }
  .background-field-chevron {
    grid-column: 2;
    grid-row: 1 / 3;
  }
}
@media (prefers-reduced-motion: reduce) {
  .background-field-expand,
  .background-field-chevron {
    transition: none;
  }
}
:global([data-motion='reduced']) .background-field-expand,
:global([data-motion='reduced']) .background-field-chevron {
  transition: none;
}
</style>
