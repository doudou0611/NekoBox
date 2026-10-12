<script setup lang="ts">
import {
  SelectRoot,
  SelectTrigger,
  SelectPortal,
  SelectContent,
  SelectViewport,
  SelectItem,
  SelectItemText,
  SelectItemIndicator,
} from 'reka-ui';
import { computed } from 'vue';
import { fontLibrary } from '../../stores/fonts';
import PreviewIcon from '../preview/PreviewIcon.vue';
const props = defineProps<{
  label: string;
  modelValue: string | null;
  disabled?: boolean;
}>();
const emit = defineEmits<{ 'update:modelValue': [value: string | null] }>();
const selected = computed(() =>
  fontLibrary.fonts.find((f) => f.id === props.modelValue),
);
function change(value: unknown) {
  if (typeof value === 'string')
    emit('update:modelValue', value === 'default' ? null : value);
}
</script>
<template>
  <SelectRoot
    :model-value="modelValue ?? 'default'"
    :disabled="disabled"
    @update:model-value="change"
  >
    <SelectTrigger class="font-choice-trigger" :aria-label="label"
      ><span>{{
        selected?.name ?? (modelValue ? '字体暂不可用' : '软件默认字体')
      }}</span
      ><PreviewIcon name="chevron-down" :size="17"
    /></SelectTrigger>
    <SelectPortal
      ><SelectContent
        class="font-choice-menu"
        position="popper"
        :side-offset="7"
        :collision-padding="14"
        :aria-label="`选择${label}`"
        ><SelectViewport>
          <SelectItem
            class="font-choice-option"
            value="default"
            text-value="软件默认字体"
            ><SelectItemText>软件默认字体</SelectItemText><small>默认</small
            ><SelectItemIndicator
              ><PreviewIcon name="check" :size="16" /></SelectItemIndicator
          ></SelectItem>
          <SelectItem
            v-for="font in fontLibrary.fonts"
            :key="font.id"
            class="font-choice-option"
            :value="font.id"
            :text-value="font.name"
            ><SelectItemText>{{ font.name }}</SelectItemText
            ><small>{{ font.weight_range ? '可变' : font.format }}</small
            ><SelectItemIndicator
              ><PreviewIcon name="check" :size="16" /></SelectItemIndicator
          ></SelectItem> </SelectViewport></SelectContent
    ></SelectPortal>
  </SelectRoot>
</template>
<style>
.font-choice-trigger {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  width: 100%;
  min-height: 46px;
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  padding: 10px 13px;
  background: var(--surface);
  color: var(--text);
  text-align: left;
  font-size: calc(13px * var(--font-scale, 1));
}
.font-choice-trigger > span {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.font-choice-trigger svg {
  flex-shrink: 0;
  transition: transform var(--feedback-duration) var(--ease-standard);
}
.font-choice-trigger[data-state='open'] svg {
  transform: rotate(180deg);
}
.font-choice-trigger[data-state='open'] {
  border-color: var(--accent);
  background: var(--accent-wash);
}
.font-choice-menu {
  z-index: var(--z-modal);
  width: max(240px, var(--reka-select-trigger-width));
  max-width: calc(100vw - 28px);
  max-height: min(360px, var(--reka-select-content-available-height));
  overflow: auto;
  padding: 6px;
  background: var(--surface);
  border: 1px solid var(--border-strong);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-floating);
  color: var(--text);
  transform-origin: var(--reka-select-content-transform-origin);
  animation: font-menu-enter var(--feedback-duration) var(--ease-standard);
}
.font-choice-option {
  display: flex;
  align-items: center;
  gap: 10px;
  min-height: 44px;
  padding: 10px 12px;
  border-radius: var(--radius-control);
  font-size: calc(13px * var(--font-scale, 1));
  cursor: pointer;
  outline: none;
}
.font-choice-option > span:first-child {
  flex: 1;
  min-width: 0;
  overflow-wrap: anywhere;
}
.font-choice-option small {
  color: var(--muted);
  font-size: calc(10px * var(--font-scale, 1));
}
.font-choice-option[data-highlighted] {
  background: var(--accent-wash);
}
.font-choice-option[data-state='checked'] {
  color: var(--accent-ink, var(--accent));
}
@keyframes font-menu-enter {
  from {
    opacity: 0;
    transform: translateY(-5px) scale(0.985);
  }
  to {
    opacity: 1;
    transform: none;
  }
}
:root[data-motion='reduced'] .font-choice-menu {
  animation: none;
}
@media (prefers-reduced-motion: reduce) {
  .font-choice-menu {
    animation: none;
  }
}
</style>
