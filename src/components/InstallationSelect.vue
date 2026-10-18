<script setup lang="ts">
import { formatPath } from '../services/pathDisplay';
import { computed } from 'vue';
import {
  SelectRoot,
  SelectTrigger,
  SelectPortal,
  SelectContent,
  SelectViewport,
  SelectItem,
  SelectItemText,
  SelectItemIndicator,
  SelectLabel,
  SelectGroup,
} from 'reka-ui';
import PreviewIcon from './preview/PreviewIcon.vue';
import { installationOptions } from '../services/installationVersions';
import type { GameInstallation } from '../types/domain';
const props = defineProps<{
  installations: GameInstallation[];
  disabled?: boolean;
}>();
const model = defineModel<string>({ required: true });
const options = computed(() => installationOptions(props.installations));
const current = computed(() =>
  options.value.find((item) => item.value === model.value),
);
</script>

<template>
  <SelectRoot v-model="model" :disabled="disabled || !options.length">
    <SelectTrigger class="installation-trigger" aria-label="安装版本">
      <span class="installation-source-icon"
        ><PreviewIcon
          :name="current?.source === 'Steam' ? 'steam' : 'folder'"
          :size="20"
      /></span>
      <span class="installation-copy"
        ><strong>{{ current?.label ?? '尚无安装版本' }}</strong
        ><small aria-hidden="true">{{
          formatPath(current?.path) || '导入后在这里选择启动版本'
        }}</small></span
      >
      <PreviewIcon
        name="chevron-down"
        :size="17"
        class="installation-chevron"
      />
    </SelectTrigger>
    <SelectPortal>
      <SelectContent
        class="installation-menu"
        data-detail-overlay
        position="popper"
        align="start"
        :side-offset="8"
        :collision-padding="16"
        aria-label="选择安装版本"
        @escape-key-down="(event) => event.stopPropagation()"
      >
        <SelectViewport>
          <SelectGroup>
            <SelectLabel class="installation-menu-heading"
              >选择这次旅程的入口</SelectLabel
            >
            <SelectItem
              v-for="option in options"
              :key="option.value"
              :value="option.value"
              :text-value="option.label"
              class="installation-option"
            >
              <span class="installation-source-icon"
                ><PreviewIcon
                  :name="option.source === 'Steam' ? 'steam' : 'folder'"
                  :size="20"
              /></span>
              <span class="installation-copy"
                ><SelectItemText
                  ><strong>{{ option.label }}</strong></SelectItemText
                ><small aria-hidden="true"
                  >{{ option.caption
                  }}<span v-if="!option.valid"> · 路径不可用</span></small
                ><span
                  class="installation-path"
                  aria-hidden="true"
                  :title="formatPath(option.path)"
                  >{{ formatPath(option.path) }}</span
                ></span
              >
              <SelectItemIndicator class="installation-check"
                ><PreviewIcon name="check" :size="18"
              /></SelectItemIndicator>
            </SelectItem>
          </SelectGroup>
        </SelectViewport>
      </SelectContent>
    </SelectPortal>
  </SelectRoot>
</template>

<style>
.installation-trigger {
  display: flex;
  align-items: center;
  gap: 14px;
  width: 100%;
  min-height: 76px;
  padding: 15px 18px;
  border: 1px solid var(--border-strong);
  border-radius: var(--radius-control);
  background: var(--surface);
  color: var(--text);
  text-align: left;
  cursor: pointer;
  transition:
    border-color var(--feedback-duration) var(--ease-standard),
    background var(--feedback-duration) var(--ease-standard),
    box-shadow var(--feedback-duration) var(--ease-standard);
}
.installation-trigger:hover,
.installation-trigger[data-state='open'] {
  border-color: var(--accent-ink, var(--accent));
  background: var(--accent-wash);
}
.installation-trigger:focus-visible {
  outline: 2px solid var(--accent-ink, var(--accent));
  outline-offset: 3px;
}
.installation-trigger:disabled {
  opacity: 0.6;
  cursor: default;
}
.installation-source-icon {
  display: grid;
  place-items: center;
  width: 40px;
  height: 40px;
  flex: 0 0 40px;
  border-radius: 13px;
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
}
.installation-copy {
  display: grid;
  gap: 4px;
  min-width: 0;
  flex: 1;
  font-size: calc(14px * var(--font-scale, 1));
}
.installation-copy strong {
  font-weight: clamp(100, calc(600 + var(--body-font-weight, 400) - 400), 900);
}
.installation-copy small,
.installation-path {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--muted);
  font-size: calc(12px * var(--font-scale, 1));
}
.installation-chevron {
  color: var(--muted);
  flex-shrink: 0;
  transition: transform var(--feedback-duration) var(--ease-standard);
}
.installation-trigger[data-state='open'] .installation-chevron {
  transform: rotate(180deg);
}
.installation-menu {
  z-index: var(--z-modal);
  width: var(--reka-select-trigger-width);
  max-width: calc(100vw - 32px);
  max-height: min(420px, var(--reka-select-content-available-height));
  padding: 7px;
  overflow: auto;
  border: 1px solid var(--border-strong);
  border-radius: var(--radius-menu);
  background: var(--surface);
  color: var(--text);
  box-shadow: var(--shadow-floating);
  transform-origin: var(--reka-select-content-transform-origin);
}
.installation-menu-heading {
  padding: 9px 12px 12px;
  color: var(--muted);
  font-size: calc(11px * var(--font-scale, 1));
  letter-spacing: 0.1em;
}
.installation-option {
  display: flex;
  gap: 14px;
  align-items: center;
  min-height: 88px;
  padding: 12px;
  border-radius: var(--radius-control);
  cursor: pointer;
  outline: none;
  user-select: none;
  transition: background var(--micro-duration) var(--ease-standard);
}
.installation-option[data-highlighted] {
  background: var(--surface-hover);
}
.installation-option[data-state='checked'] {
  background: var(--accent-wash);
}
.installation-check {
  color: var(--accent-ink, var(--accent));
  width: 18px;
  flex-shrink: 0;
}
.installation-menu[data-state='open'] {
  animation: installation-menu-in var(--feedback-duration) var(--ease-standard);
}
.installation-menu[data-state='closed'] {
  animation: installation-menu-out var(--micro-duration) var(--ease-exit);
}
@keyframes installation-menu-in {
  from {
    opacity: 0;
    transform: translateY(-6px) scale(0.98);
  }
  to {
    opacity: 1;
    transform: translateY(0) scale(1);
  }
}
@keyframes installation-menu-out {
  to {
    opacity: 0;
    transform: translateY(-3px) scale(0.99);
  }
}
:root[data-motion='reduced'] .installation-menu {
  animation: none;
}
:root[data-motion='reduced'] .installation-trigger,
:root[data-motion='reduced'] .installation-chevron,
:root[data-motion='reduced'] .installation-option {
  transition: none;
}
@media (prefers-reduced-motion: reduce) {
  .installation-menu {
    animation: none;
  }
  .installation-trigger,
  .installation-chevron,
  .installation-option {
    transition: none;
  }
}
</style>
