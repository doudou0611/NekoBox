<script setup lang="ts">
import { computed } from 'vue';
import { TITLE_LANGUAGE_LABELS, TITLE_LANGUAGE_OPTIONS } from '../../services/titlePreferences';
import type { TitleLanguage } from '../../types/settings';
import PreviewIcon from '../preview/PreviewIcon.vue';

const props = defineProps<{
  primary: TitleLanguage;
  secondary: TitleLanguage | null;
  disabled?: boolean;
}>();
const emit = defineEmits<{
  'update:primary': [value: TitleLanguage];
  'update:secondary': [value: TitleLanguage | null];
}>();

const previewTitles = {
  japanese: 'アマカノ２＋',
  chinese: '甜蜜女友２＋',
  english: 'Amakano 2+',
};

const primaryTitle = computed(() => previewTitles[props.primary]);
const secondaryTitle = computed(() =>
  props.secondary && props.secondary !== props.primary
    ? previewTitles[props.secondary]
    : '',
);
const secondaryLabel = computed(() =>
  props.secondary ? TITLE_LANGUAGE_LABELS[props.secondary] : '不显示副标题',
);

function choosePrimary(language: TitleLanguage) {
  if (props.disabled) return;
  emit('update:primary', language);
}

function chooseSecondary(language: TitleLanguage) {
  if (props.disabled) return;
  emit(
    'update:secondary',
    props.secondary === language ? null : language,
  );
}
</script>

<template>
  <div class="title-language-settings">
    <div class="title-language-heading">
      <div>
        <h4>故事该以怎样的名字相遇</h4>
        <p>
          标题语言只改变展示方式，不覆盖各来源保存的原始三语标题。
        </p>
      </div>
      <span class="title-language-mark"
        ><PreviewIcon name="font" :size="15" />TITLE</span
      >
    </div>

    <div class="title-language-preview" aria-live="polite">
      <span class="title-language-preview-kicker">LIVE PREVIEW</span>
      <Transition name="title-preview" mode="out-in">
        <div
          :key="`${primary}-${secondary ?? 'none'}`"
          class="title-language-preview-copy"
        >
          <strong>{{ primaryTitle }}</strong>
          <Transition name="title-subtitle">
            <span v-if="secondaryTitle">{{ secondaryTitle }}</span>
          </Transition>
          <small
            >{{ TITLE_LANGUAGE_LABELS[primary] }} ·
            {{ secondaryLabel }}</small
          >
        </div>
      </Transition>
      <span class="title-language-preview-orbit" aria-hidden="true" />
    </div>

    <fieldset class="title-language-group" :disabled="disabled">
      <legend>主标题</legend>
      <div class="title-language-options">
        <button
          v-for="option in TITLE_LANGUAGE_OPTIONS"
          :key="option.value"
          type="button"
          class="title-language-option"
          :class="{ selected: primary === option.value }"
          :aria-pressed="primary === option.value"
          @click="choosePrimary(option.value)"
        >
          <span class="title-language-dot" aria-hidden="true" />
          <span>
            <strong>{{ option.label }}</strong>
            <small>{{ option.description }}</small>
          </span>
        </button>
      </div>
    </fieldset>

    <fieldset class="title-language-group" :disabled="disabled">
      <legend>副标题</legend>
      <p class="title-language-note">再次点击已选语言即可隐藏副标题。</p>
      <div class="title-language-options">
        <button
          v-for="option in TITLE_LANGUAGE_OPTIONS"
          :key="option.value"
          type="button"
          class="title-language-option"
          :class="{ selected: secondary === option.value }"
          :aria-pressed="secondary === option.value"
          @click="chooseSecondary(option.value)"
        >
          <span class="title-language-dot" aria-hidden="true" />
          <span>
            <strong>{{ option.label }}</strong>
            <small>{{ option.description }}</small>
          </span>
        </button>
        <button
          type="button"
          class="title-language-option title-language-none"
          :class="{ selected: secondary === null }"
          :aria-pressed="secondary === null"
          @click="emit('update:secondary', null)"
        >
          <span class="title-language-dot" aria-hidden="true" />
          <span>
            <strong>不显示</strong>
            <small>只保留主标题</small>
          </span>
        </button>
      </div>
    </fieldset>
  </div>
</template>

<style scoped>
.title-language-settings {
  display: grid;
  gap: 20px;
}
.title-language-heading {
  display: flex;
  align-items: start;
  justify-content: space-between;
  gap: 18px;
}
.title-language-heading h4 {
  font-size: calc(14px * var(--font-scale, 1));
  font-weight: clamp(100, calc(500 + var(--title-font-weight, 500) - 500), 900);
}
.title-language-heading p {
  max-width: 48ch;
  margin-top: 7px;
  color: var(--muted);
  font-size: var(--type-small);
  line-height: 1.7;
}
.title-language-mark {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
  padding: 6px 10px;
  border: 1px solid color-mix(in srgb, var(--accent) 25%, var(--border));
  border-radius: var(--radius-pill);
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
  font-family: var(--font-mono);
  font-size: calc(9px * var(--font-scale, 1));
  letter-spacing: 0.12em;
}
.title-language-preview {
  position: relative;
  display: grid;
  justify-items: center;
  min-height: 148px;
  overflow: hidden;
  padding: 24px 32px;
  border: 1px solid color-mix(in srgb, var(--accent) 20%, var(--border));
  border-radius: var(--radius-lg);
  background:
    radial-gradient(
      circle at 50% 0%,
      color-mix(in srgb, var(--accent) 12%, transparent),
      transparent 66%
    ),
    linear-gradient(145deg, var(--surface), var(--accent-wash));
  text-align: center;
}
.title-language-preview-kicker {
  color: var(--subtle);
  font-family: var(--font-mono);
  font-size: calc(9px * var(--font-scale, 1));
  letter-spacing: 0.18em;
}
.title-language-preview-copy {
  display: grid;
  justify-items: center;
  align-content: center;
  min-height: 82px;
  gap: 4px;
}
.title-language-preview-copy strong {
  max-width: 100%;
  overflow: hidden;
  color: var(--text);
  font-family: var(--title-font, var(--font-ui));
  font-size: clamp(22px, 4vw, 34px);
  font-weight: clamp(100, calc(620 + var(--title-font-weight, 500) - 500), 900);
  text-overflow: ellipsis;
  white-space: nowrap;
}
.title-language-preview-copy span {
  max-width: 100%;
  overflow: hidden;
  color: var(--accent-ink, var(--accent));
  font-size: calc(11px * var(--font-scale, 1));
  letter-spacing: 0.14em;
  text-overflow: ellipsis;
  text-transform: uppercase;
  white-space: nowrap;
}
.title-language-preview-copy small {
  margin-top: 4px;
  color: var(--muted);
  font-size: calc(10px * var(--font-scale, 1));
}
.title-language-preview-orbit {
  position: absolute;
  right: -40px;
  bottom: -64px;
  width: 190px;
  height: 190px;
  border: 1px solid color-mix(in srgb, var(--accent) 20%, transparent);
  border-radius: 50%;
  pointer-events: none;
}
.title-language-preview-orbit::after {
  content: '';
  position: absolute;
  inset: 22px;
  border: 1px solid color-mix(in srgb, var(--accent) 12%, transparent);
  border-radius: inherit;
}
.title-language-group {
  display: grid;
  gap: 10px;
}
.title-language-group legend {
  color: var(--text);
  font-size: calc(12px * var(--font-scale, 1));
  font-weight: 600;
}
.title-language-note {
  color: var(--subtle);
  font-size: calc(10px * var(--font-scale, 1));
}
.title-language-options {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 8px;
}
.title-language-option {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
  padding: 12px 13px;
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  background: var(--surface);
  color: var(--text);
  text-align: left;
  transition:
    border-color var(--micro-duration) var(--ease-standard),
    background var(--micro-duration) var(--ease-standard),
    transform var(--micro-duration) var(--ease-standard),
    box-shadow var(--micro-duration) var(--ease-standard);
}
.title-language-option:hover,
.title-language-option:focus-visible {
  border-color: color-mix(in srgb, var(--accent) 35%, var(--border));
  background: var(--surface-hover);
}
.title-language-option:active {
  transform: translateY(1px) scale(0.99);
}
.title-language-option.selected {
  border-color: color-mix(in srgb, var(--accent) 55%, var(--border));
  background: var(--accent-wash);
  box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 12%, transparent);
}
.title-language-option:disabled {
  cursor: not-allowed;
  opacity: 0.55;
}
.title-language-option > span:last-child {
  display: grid;
  min-width: 0;
  gap: 2px;
}
.title-language-option strong {
  overflow: hidden;
  font-size: calc(11px * var(--font-scale, 1));
  font-weight: 600;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.title-language-option small {
  color: var(--muted);
  font-size: calc(9px * var(--font-scale, 1));
}
.title-language-dot {
  width: 14px;
  height: 14px;
  flex-shrink: 0;
  border: 1px solid var(--border-strong);
  border-radius: 50%;
  background: transparent;
  transition:
    border-color var(--micro-duration) var(--ease-standard),
    box-shadow var(--micro-duration) var(--ease-standard);
}
.title-language-option.selected .title-language-dot {
  border-color: var(--accent);
  box-shadow: inset 0 0 0 3px var(--surface);
  background: var(--accent);
}
.title-language-none {
  grid-column: 1 / -1;
}
.title-preview-enter-active,
.title-preview-leave-active {
  transition:
    opacity var(--feedback-duration) var(--ease-standard),
    transform var(--feedback-duration) var(--ease-standard),
    filter var(--feedback-duration) var(--ease-standard);
}
.title-preview-enter-from {
  opacity: 0;
  filter: blur(4px);
  transform: translateY(7px) scale(0.985);
}
.title-preview-leave-to {
  opacity: 0;
  filter: blur(3px);
  transform: translateY(-5px) scale(0.99);
}
.title-subtitle-enter-active,
.title-subtitle-leave-active {
  transition:
    opacity var(--micro-duration) var(--ease-standard),
    transform var(--micro-duration) var(--ease-standard);
}
.title-subtitle-enter-from,
.title-subtitle-leave-to {
  opacity: 0;
  transform: translateY(4px);
}
@media (max-width: 680px) {
  .title-language-options {
    grid-template-columns: 1fr;
  }
  .title-language-none {
    grid-column: auto;
  }
  .title-language-heading {
    display: grid;
  }
  .title-language-mark {
    justify-self: start;
  }
}
@media (prefers-reduced-motion: reduce) {
  .title-preview-enter-active,
  .title-preview-leave-active,
  .title-subtitle-enter-active,
  .title-subtitle-leave-active,
  .title-language-option,
  .title-language-dot {
    transition: none;
  }
}
:root[data-motion='reduced'] .title-preview-enter-active,
:root[data-motion='reduced'] .title-preview-leave-active,
:root[data-motion='reduced'] .title-subtitle-enter-active,
:root[data-motion='reduced'] .title-subtitle-leave-active,
:root[data-motion='reduced'] .title-language-option,
:root[data-motion='reduced'] .title-language-dot {
  transition: none;
}
</style>
