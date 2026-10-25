<script setup lang="ts">
import { computed, ref } from 'vue';
import MetadataSourceOrder from './MetadataSourceOrder.vue';
import BackgroundArtField from './BackgroundArtField.vue';
import type { BackgroundArtPolicy } from '../services/metadataPolicy';
import {
  metadataFields,
  fieldProviders,
  providerLabels,
  type MetadataField,
} from '../services/metadataPolicy';
import type { MetadataProvider } from '../services/metadataScraper';
const props = defineProps<{
  orders: Partial<Record<MetadataField, MetadataProvider[]>>;
  fallback: MetadataProvider[];
  enabled?: MetadataProvider[];
  disabled?: boolean;
  selective?: boolean;
  backgroundPolicy?: BackgroundArtPolicy;
}>();
const emit = defineEmits<{
  change: [MetadataField, MetadataProvider[]];
  toggle: [MetadataField, boolean];
  'change-background': [BackgroundArtPolicy];
}>();
const group = ref('文字资料');
const expanded = ref<MetadataField | null>(null);
const visible = computed(() =>
  metadataFields.filter((f) => f.group === group.value),
);
function order(field: MetadataField) {
  return (
    props.orders[field] ??
    props.fallback.filter((p) => fieldProviders[field].includes(p))
  );
}
</script>
<template>
  <div class="field-plan">
    <div class="field-groups" aria-label="资料分类">
      <button
        v-for="name in ['文字资料', '作品信息', '更多资料']"
        :key="name"
        type="button"
        :class="{ active: group === name }"
        :aria-pressed="group === name"
        @click="group = name"
      >
        {{ name }}
      </button>
    </div>
    <div class="field-list">
      <template v-for="field in visible" :key="field.key">
        <article
          class="field-row"
          :class="{ expanded: expanded === field.key }"
        >
          <div class="field-heading">
            <input
              v-if="selective"
              type="checkbox"
              :aria-label="`刮削${field.label}`"
              :checked="order(field.key).length > 0"
              :disabled="disabled"
              @change="
                emit(
                  'toggle',
                  field.key,
                  ($event.target as HTMLInputElement).checked,
                )
              "
            />
            <button
              type="button"
              class="field-open"
              :aria-expanded="expanded === field.key"
              @click="expanded = expanded === field.key ? null : field.key"
            >
              <strong>{{ field.label }}</strong
              ><span class="field-summary">{{
                order(field.key).length
                  ? order(field.key)
                      .map((p) => providerLabels[p])
                      .join(' → ')
                  : selective
                    ? '保留现有资料'
                    : '保留现有资料'
              }}</span
              ><span class="field-chevron" aria-hidden="true">⌄</span>
            </button>
          </div>
          <div class="field-expand">
            <div>
              <div class="field-editor">
                <MetadataSourceOrder
                  v-if="!selective || order(field.key).length"
                  :order="order(field.key)"
                  :available="fieldProviders[field.key]"
                  :enabled="enabled"
                  :disabled="disabled"
                  :label="field.label"
                  :labels="providerLabels"
                  @change="
                    emit('change', field.key, $event as MetadataProvider[])
                  "
                />
                <p v-else class="field-empty">
                  {{
                    selective
                      ? '勾选后选择本次使用的来源。'
                      : '当前来源不提供此项资料，可添加支持此项的来源。'
                  }}
                </p>
                <p class="field-hint">
                  按顺序采用第一个有数据的来源；未提供或超时则尝试下一来源。
                </p>
              </div>
            </div>
          </div>
        </article>
        <BackgroundArtField
          v-if="field.key === 'cover' && backgroundPolicy"
          :policy="backgroundPolicy"
          :selective="selective"
          :disabled="disabled"
          @change="emit('change-background', $event)"
        />
      </template>
    </div>
  </div>
</template>
<style scoped>
.field-groups {
  display: flex;
  gap: 5px;
  padding: 4px;
  background: var(--surface-hover);
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  width: fit-content;
  margin-bottom: 16px;
}
.field-groups button {
  background: transparent;
  color: var(--muted);
  border: 0;
  border-radius: calc(var(--radius-control) - 4px);
  padding: 9px 16px;
  transition:
    background var(--feedback-duration) var(--ease-standard),
    color var(--feedback-duration) var(--ease-standard);
}
.field-groups button.active {
  background: var(--surface);
  color: var(--accent-ink, var(--accent));
  box-shadow: 0 2px 8px #00000008;
}
.field-list {
  display: grid;
  gap: 8px;
}
.field-row {
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--surface);
  overflow: hidden;
}
.field-heading {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 0 16px;
}
.field-heading input {
  accent-color: var(--accent);
  width: 17px;
  height: 17px;
  flex-shrink: 0;
}
.field-open {
  width: 100%;
  display: grid;
  grid-template-columns: 120px 1fr 20px;
  gap: 12px;
  align-items: center;
  border: 0;
  background: transparent;
  text-align: left;
  color: var(--text);
  padding: 16px 0;
}
.field-summary {
  color: var(--muted);
  font-size: var(--type-small);
  line-height: 1.5;
  overflow-wrap: anywhere;
}
.field-chevron {
  color: var(--muted);
  transition: transform 260ms var(--ease-standard);
}
.expanded .field-chevron {
  transform: rotate(180deg);
}
.field-expand {
  display: grid;
  grid-template-rows: 0fr;
  opacity: 0;
  transition:
    grid-template-rows 280ms var(--ease-standard),
    opacity 220ms var(--ease-standard);
}
.field-expand > div {
  min-height: 0;
  overflow: hidden;
  visibility: hidden;
}
.expanded .field-expand {
  grid-template-rows: 1fr;
  opacity: 1;
}
.expanded .field-expand > div {
  visibility: visible;
}
.field-editor {
  padding: 0 16px 16px;
}
.field-hint,
.field-empty {
  margin: 12px 0 0;
  color: var(--muted);
  font-size: var(--type-small);
  line-height: 1.6;
}
@media (max-width: 640px) {
  .field-open {
    grid-template-columns: 1fr 20px;
    gap: 6px;
  }
  .field-summary {
    grid-column: 1;
    grid-row: 2;
  }
  .field-chevron {
    grid-column: 2;
    grid-row: 1 / 3;
  }
  .field-groups {
    width: 100%;
  }
  .field-groups button {
    padding-inline: 10px;
    flex: 1;
  }
}
@media (prefers-reduced-motion: reduce) {
  .field-expand,
  .field-chevron,
  .field-groups button {
    transition: none;
  }
}
:root[data-motion='reduced'] .field-expand,
:root[data-motion='reduced'] .field-chevron,
:root[data-motion='reduced'] .field-groups button {
  transition: none;
}
</style>
