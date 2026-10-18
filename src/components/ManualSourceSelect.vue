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
import PreviewIcon from './preview/PreviewIcon.vue';

defineProps<{
  options: { value: string; label: string; icon: string }[];
  disabled?: boolean;
  label?: string;
  portalTarget?: HTMLElement;
}>();
const model = defineModel<string>({ required: true });
</script>

<template>
  <SelectRoot v-model="model" :disabled="disabled">
    <SelectTrigger
      class="source-select-trigger"
      :aria-label="label ?? '选择刮削源'"
    >
      <PreviewIcon
        :name="
          options.find((option) => option.value === model)?.icon ?? 'search'
        "
        :size="16"
      />
      <span class="source-select-label">
        {{
          options.find((option) => option.value === model)?.label ??
          '选择刮削源'
        }}
      </span>
      <PreviewIcon
        name="chevron-down"
        :size="15"
        class="source-select-chevron"
      />
    </SelectTrigger>
    <SelectPortal :to="portalTarget ?? 'body'">
      <SelectContent
        class="source-select-menu"
        position="popper"
        align="end"
        :side-offset="8"
        :collision-padding="16"
        @escape-key-down="(event) => event.stopPropagation()"
      >
        <SelectViewport>
          <SelectItem
            v-for="option in options"
            :key="option.value"
            :value="option.value"
            :text-value="option.label"
            class="source-select-option"
          >
            <PreviewIcon :name="option.icon" :size="16" />
            <SelectItemText>{{ option.label }}</SelectItemText>
            <SelectItemIndicator class="source-select-check">
              <PreviewIcon name="check" :size="15" />
            </SelectItemIndicator>
          </SelectItem>
        </SelectViewport>
      </SelectContent>
    </SelectPortal>
  </SelectRoot>
</template>

<style>
.source-select-trigger {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  min-height: 40px;
  padding: 0 12px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  background: color-mix(in srgb, var(--surface) 88%, transparent);
  color: var(--text);
  font-size: calc(13px * var(--font-scale, 1));
  cursor: pointer;
  transition:
    border-color var(--micro-duration) var(--ease-standard),
    background var(--micro-duration) var(--ease-standard),
    box-shadow var(--micro-duration) var(--ease-standard);
}
.source-select-trigger:hover,
.source-select-trigger[data-state='open'] {
  border-color: var(--accent-ink, var(--accent));
  background: var(--accent-wash);
}
.source-select-trigger:focus-visible {
  outline: 2px solid var(--accent-ink, var(--accent));
  outline-offset: 2px;
}
.source-select-trigger:disabled {
  opacity: 0.55;
  cursor: wait;
}
.source-select-trigger > svg:first-child {
  color: var(--accent-ink, var(--accent));
  flex-shrink: 0;
}
.source-select-label {
  white-space: nowrap;
}
.source-select-chevron {
  color: var(--muted);
  transition: transform var(--micro-duration) var(--ease-standard);
}
.source-select-trigger[data-state='open'] .source-select-chevron {
  transform: rotate(180deg);
}
.source-select-menu {
  z-index: var(--z-modal, 100);
  min-width: 220px;
  max-height: min(320px, var(--reka-select-content-available-height));
  padding: 6px;
  overflow: auto;
  border: 1px solid var(--border-strong);
  border-radius: var(--radius-menu);
  background: var(--surface);
  color: var(--text);
  box-shadow: var(--shadow-floating);
  transform-origin: var(--reka-select-content-transform-origin);
}
.source-select-option {
  position: relative;
  display: flex;
  align-items: center;
  gap: 10px;
  min-height: 40px;
  padding: 8px 12px;
  border-radius: 10px;
  font-size: calc(13px * var(--font-scale, 1));
  cursor: pointer;
  outline: none;
  user-select: none;
  transition: background var(--micro-duration) var(--ease-standard);
}
.source-select-option > svg:first-child {
  color: var(--muted);
}
.source-select-option[data-highlighted] {
  background: var(--surface-hover);
}
.source-select-option[data-state='checked'] {
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
}
.source-select-option[data-state='checked'] > svg:first-child,
.source-select-check {
  color: var(--accent-ink, var(--accent));
}
.source-select-check {
  margin-left: auto;
}
.source-select-menu[data-state='open'] {
  animation: source-select-in var(--feedback-duration) var(--ease-standard);
}
.source-select-menu[data-state='closed'] {
  animation: source-select-out var(--micro-duration) var(--ease-exit);
}
@keyframes source-select-in {
  from {
    opacity: 0;
    transform: translateY(-5px) scale(0.98);
  }
}
@keyframes source-select-out {
  to {
    opacity: 0;
    transform: translateY(-3px) scale(0.99);
  }
}
:root[data-motion='reduced'] .source-select-menu,
:root[data-motion='reduced'] .source-select-chevron,
:root[data-motion='reduced'] .source-select-trigger,
:root[data-motion='reduced'] .source-select-option {
  animation: none;
  transition: none;
}
@media (prefers-reduced-motion: reduce) {
  .source-select-menu,
  .source-select-chevron,
  .source-select-trigger,
  .source-select-option {
    animation: none;
    transition: none;
  }
}
</style>
