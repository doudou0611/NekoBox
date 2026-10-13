<script setup lang="ts">
import { ref } from 'vue';
import PreviewIcon from '../preview/PreviewIcon.vue';

const props = withDefaults(
  defineProps<{ title: string; description: string; collapsed?: boolean }>(),
  { collapsed: true },
);
const open = ref(!props.collapsed);
let sectionId = 0;
sectionId += 1;
const bodyId = `settings-section-body-${sectionId}`;

function expand(element: Element) {
  const el = element as HTMLElement;
  el.style.height = '0px';
  el.style.opacity = '0';
}
function expanded(element: Element, done: () => void) {
  const el = element as HTMLElement;
  const inner = el.firstElementChild;
  const height = inner ? inner.getBoundingClientRect().height : 0;
  requestAnimationFrame(() => {
    el.style.height = `${height}px`;
    el.style.opacity = '1';
  });
  el.addEventListener('transitionend', () => done(), { once: true });
}
function afterExpand(element: Element) {
  (element as HTMLElement).style.height = '';
}
function collapse(element: Element, done: () => void) {
  const el = element as HTMLElement;
  const inner = el.firstElementChild;
  const height = inner ? inner.getBoundingClientRect().height : 0;
  el.style.height = `${height}px`;
  el.style.opacity = '1';
  requestAnimationFrame(() => {
    el.style.height = '0px';
    el.style.opacity = '0';
  });
  el.addEventListener('transitionend', () => done(), { once: true });
}
</script>
<template>
  <section
    class="settings-section"
    :class="{ 'is-open': open }"
    :aria-label="title"
  >
    <button
      class="settings-section-toggle"
      type="button"
      :aria-expanded="open"
      :aria-controls="bodyId"
      @click="open = !open"
    >
      <span class="settings-intro">
        <h3>{{ title }}</h3>
        <p>{{ description }}</p>
      </span>
      <span class="settings-section-chevron" aria-hidden="true">
        <PreviewIcon name="chevron-down" :size="18" />
      </span>
    </button>
    <Transition
      name="settings-section"
      @before-enter="expand"
      @enter="expanded"
      @after-enter="afterExpand"
      @leave="collapse"
    >
      <div v-show="open" :id="bodyId" class="settings-panel">
        <slot />
      </div>
    </Transition>
  </section>
</template>
<style scoped>
.settings-section {
  overflow: hidden;
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  background: var(--surface-glass);
  backdrop-filter: blur(var(--panel-blur));
  -webkit-backdrop-filter: blur(var(--panel-blur));
  transition: border-color var(--feedback-duration, 220ms) var(--ease-standard);
}
.settings-section.is-open {
  border-color: color-mix(in srgb, var(--accent) 22%, var(--border));
}
.settings-section-toggle {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-24);
  width: 100%;
  padding: var(--space-16) var(--space-24);
  color: var(--text);
  text-align: left;
  border-radius: inherit;
  transition: background var(--feedback-duration, 220ms) var(--ease-standard);
}
.settings-section-toggle:hover {
  background: var(--surface-hover);
}
.settings-section.is-open .settings-section-toggle {
  background: color-mix(in srgb, var(--text) 3%, transparent);
}
.settings-section.is-open .settings-section-toggle:hover {
  background: var(--surface-hover);
}
.settings-intro {
  display: grid;
  gap: 4px;
  min-width: 0;
}
.settings-intro h3 {
  font-size: calc(16px * var(--font-scale, 1));
  font-weight: clamp(100, calc(500 + var(--title-font-weight, 500) - 500), 900);
}
.settings-intro p {
  color: var(--muted);
  font-size: var(--type-small);
  line-height: 1.7;
}
.settings-section-chevron {
  display: grid;
  place-items: center;
  flex-shrink: 0;
  height: 32px;
  width: 32px;
  color: var(--muted);
  border: 1px solid var(--border);
  border-radius: var(--radius-pill);
  background: var(--surface-hover);
  transition:
    transform var(--layout-duration, 300ms) var(--ease-standard),
    color var(--feedback-duration, 220ms) var(--ease-standard),
    border-color var(--feedback-duration, 220ms) var(--ease-standard),
    background var(--feedback-duration, 220ms) var(--ease-standard);
}
.settings-section-toggle:hover .settings-section-chevron {
  color: var(--text);
  border-color: var(--border-strong);
}
.settings-section.is-open .settings-section-chevron {
  transform: rotate(180deg);
  color: var(--accent-ink, var(--accent));
  border-color: color-mix(in srgb, var(--accent) 30%, transparent);
  background: var(--accent-wash);
}
.settings-panel {
  padding: var(--space-8) var(--space-24) var(--space-24);
}
.settings-panel > .settings-card {
  border: none;
  border-radius: 0;
  padding: 0;
  background: transparent;
  backdrop-filter: none;
  -webkit-backdrop-filter: none;
}
:root[data-global-glass='off'] .settings-section {
  background: var(--surface);
  backdrop-filter: none;
  -webkit-backdrop-filter: none;
}
:root[data-motion='reduced'] .settings-section,
:root[data-motion='reduced'] .settings-section-toggle,
:root[data-motion='reduced'] .settings-section-chevron {
  transition: none;
}
</style>
