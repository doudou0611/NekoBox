<script setup lang="ts">
import { computed, ref } from 'vue';
import SettingsSwitch from './settings/SettingsSwitch.vue';
import MetadataSourceOrder from './MetadataSourceOrder.vue';
import {
  normalizeBackgroundArt,
  backgroundSourceLabels,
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
const sourceLabels = backgroundSourceLabels;
const sourceList = Object.keys(backgroundSourceLabels);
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
          <p>用于首页、沉浸模式与封面详情页，与上方游戏库封面分别保存。</p>
          <div class="background-source-choice">
            <span>横版封面来源</span>
            <MetadataSourceOrder
              :order="policy.sources"
              :available="sourceList"
              :disabled="disabled"
              label="横版封面"
              :labels="sourceLabels"
              @change="
                change({ sources: $event as BackgroundArtPolicy['sources'] })
              "
            />
          </div>
          <SettingsSwitch
            v-if="!selective"
            :model-value="policy.cache_on_scrape"
            label="刮削时缓存横版封面"
            :disabled="disabled"
            @update:model-value="change({ cache_on_scrape: $event })"
          />
          <p>
            PotatoVN 使用 Catalog 关联的 VNDB
            编号获取专用横幅，无图时按顺序尝试下一来源。开启缓存后，刮削时提前下载，展示时优先读取本地图片；下载失败保留已有背景。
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
  color: var(--muted);
  font-size: var(--type-small);
  margin-bottom: 12px;
}
.background-field-heading:focus-visible,
.background-source-choice :deep(button:focus-visible) {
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
