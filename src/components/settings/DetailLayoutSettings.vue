<script setup lang="ts">
import PreviewIcon from '../preview/PreviewIcon.vue';
defineProps<{ disabled?: boolean }>();
const model = defineModel<'poster' | 'cover'>({ required: true });
const layouts = [
  {
    value: 'poster' as const,
    label: '海报模式',
    description: '经典竖版海报，与作品资料并排阅读',
  },
  {
    value: 'cover' as const,
    label: '封面模式',
    description: '横版大图展开故事，完整功能依然在手边',
  },
];
</script>
<template>
  <fieldset class="detail-layout-options" :disabled="disabled">
    <legend>详情页模式</legend>
    <div class="detail-layout-grid">
      <label
        v-for="layout in layouts"
        :key="layout.value"
        class="detail-layout-choice"
        :class="{ 'is-selected': model === layout.value }"
      >
        <input
          v-model="model"
          type="radio"
          name="detail-layout"
          :value="layout.value"
          :aria-label="`详情页模式：${layout.label}`"
        />
        <span
          class="detail-layout-miniature"
          :class="`preview-${layout.value}`"
          aria-hidden="true"
          ><span class="mini-art" /><span class="mini-copy"
            ><i /><i /><i /></span
          ><span class="mini-tabs"><i /><i /><i /></span
          ><span class="mini-body"><i /><i /></span
        ></span>
        <span class="detail-layout-caption"
          ><strong>{{ layout.label }}</strong
          ><small>{{ layout.description }}</small></span
        >
        <span class="detail-layout-check" aria-hidden="true"
          ><PreviewIcon v-if="model === layout.value" name="check" :size="13"
        /></span>
      </label>
    </div>
  </fieldset>
</template>
<style scoped>
.detail-layout-options {
  min-width: 0;
  border: 0;
  padding: 0;
  margin: 0;
}
.detail-layout-options legend {
  color: var(--text);
  font-size: var(--type-small);
  margin-bottom: 16px;
}
.detail-layout-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 16px;
}
.detail-layout-choice {
  position: relative;
  min-width: 0;
  padding: 14px;
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  background: var(--surface);
  cursor: pointer;
  transition:
    border-color 220ms,
    box-shadow 220ms,
    background 220ms;
}
.detail-layout-choice.is-selected {
  border-color: var(--accent-ink, var(--accent));
  background: var(--accent-wash);
  box-shadow: 0 0 0 1px color-mix(in srgb, var(--accent) 28%, transparent);
}
.detail-layout-choice:hover {
  border-color: var(--border-strong);
}
.detail-layout-choice:has(input:focus-visible) {
  outline: 2px solid var(--accent-ink, var(--accent));
  outline-offset: 3px;
}
.detail-layout-choice input {
  position: absolute;
  width: 1px;
  height: 1px;
  opacity: 0;
}
.detail-layout-options:disabled .detail-layout-choice {
  cursor: wait;
  opacity: 0.65;
}
.detail-layout-miniature {
  display: block;
  position: relative;
  overflow: hidden;
  height: 112px;
  border-radius: 8px;
  background: var(--background);
  border: 1px solid var(--border);
}
.mini-art {
  position: absolute;
  background: linear-gradient(
    145deg,
    var(--accent-wash),
    color-mix(in srgb, var(--accent) 38%, var(--surface))
  );
  overflow: hidden;
}
.mini-art:after {
  content: '';
  position: absolute;
  width: 80px;
  height: 80px;
  top: 20%;
  right: -10%;
  border: 1px solid color-mix(in srgb, var(--accent) 25%, transparent);
  border-radius: 50%;
  box-shadow: 0 0 0 18px color-mix(in srgb, var(--accent) 9%, transparent);
}
.preview-poster .mini-art {
  left: 16px;
  top: 16px;
  bottom: 26px;
  width: 48px;
  border-radius: 4px;
}
.mini-copy {
  position: absolute;
  display: grid;
  gap: 7px;
}
.mini-copy i,
.mini-body i {
  display: block;
  height: 3px;
  background: var(--border-strong);
  border-radius: 8px;
}
.mini-copy i:first-child {
  height: 5px;
  width: 72%;
  background: color-mix(in srgb, var(--text) 48%, transparent);
}
.mini-copy i:last-child {
  width: 58%;
}
.preview-poster .mini-copy {
  left: 80px;
  right: 20px;
  top: 30px;
}
.mini-tabs {
  position: absolute;
  display: flex;
  gap: 7px;
  left: 16px;
  right: 16px;
  bottom: 14px;
}
.mini-tabs i {
  width: 20px;
  height: 2px;
  background: var(--border-strong);
}
.mini-tabs i:first-child {
  background: var(--accent);
}
.preview-cover .mini-art {
  inset: 0 0 28px;
  border-radius: 0;
}
.preview-cover .mini-copy {
  left: 16px;
  right: 46%;
  top: 39px;
  gap: 5px;
}
.preview-cover .mini-copy i {
  height: 2px;
}
.preview-cover .mini-copy i:first-child {
  height: 5px;
}
.mini-body {
  display: none;
}
.detail-layout-caption {
  display: grid;
  gap: 6px;
  margin-top: 15px;
  padding-right: 22px;
}
.detail-layout-caption strong {
  font-size: 14px;
  font-weight: 500;
}
.detail-layout-caption small {
  font-size: 11px;
  color: var(--muted);
  line-height: 1.7;
}
.detail-layout-check {
  position: absolute;
  right: 14px;
  bottom: 39px;
  width: 19px;
  height: 19px;
  border: 1px solid var(--border-strong);
  border-radius: 50%;
  display: grid;
  place-items: center;
}
.is-selected .detail-layout-check {
  border-color: var(--accent);
  color: var(--accent-text);
  background: var(--accent);
}
@media (max-width: 600px) {
  .detail-layout-grid {
    grid-template-columns: 1fr;
  }
}
@media (prefers-reduced-motion: reduce) {
  .detail-layout-choice {
    transition: none;
  }
}
:root[data-motion='reduced'] .detail-layout-choice {
  transition: none;
}
</style>
