<script setup lang="ts">
import { nextTick, ref, watch } from 'vue';
import { useResizeObserver } from '@vueuse/core';
import type { GamePassage } from '../services/gamePassage';
const props = defineProps<{ passage: GamePassage | null; pending?: boolean }>();
const line = ref<HTMLElement>();
const overflowing = ref(false);
function measure() {
  overflowing.value =
    !!line.value && line.value.scrollWidth > line.value.clientWidth + 1;
}
useResizeObserver(line, measure);
watch(
  () => props.passage?.text,
  () => {
    void nextTick(measure);
  },
  { immediate: true },
);
</script>

<template>
  <div class="game-passage" :aria-busy="pending || undefined">
    <Transition
      name="game-passage"
      @before-enter="(el) => el.removeAttribute('aria-hidden')"
      @before-leave="(el) => el.setAttribute('aria-hidden', 'true')"
    >
      <figure
        v-if="passage"
        :key="`${passage.game_id}:${passage.kind}:${passage.text}`"
        :data-passage-game="passage.game_id"
      >
        <blockquote
          ref="line"
          :title="passage.text"
          :class="{ 'is-overflowing': overflowing }"
        >
          <span class="game-passage-line">{{
            passage.kind === 'quotation' ? `「${passage.text}」` : passage.text
          }}</span>
          <span
            v-if="overflowing"
            class="game-passage-haze"
            aria-hidden="true"
            >{{
              passage.kind === 'quotation'
                ? `「${passage.text}」`
                : passage.text
            }}</span
          >
        </blockquote>
        <figcaption :title="passage.title">
          {{ passage.title
          }}<span
            >·
            {{
              passage.kind === 'quotation'
                ? '简介引文'
                : passage.kind === 'excerpt'
                  ? '简介摘句'
                  : '本地资料'
            }}</span
          >
        </figcaption>
      </figure>
      <p v-else-if="!pending">从游戏库挑选今天的故事。</p>
    </Transition>
  </div>
</template>

<style>
.game-passage {
  position: relative;
  min-height: 64px;
  text-align: left;
}
.game-passage figure {
  margin: 0;
}
.game-passage blockquote,
.game-passage > p {
  margin: 0;
  color: var(--muted);
  font-size: calc(14px * var(--font-scale, 1));
  font-weight: 400;
  line-height: 1.8;
  letter-spacing: 0.025em;
  position: relative;
  display: block;
  white-space: nowrap;
  overflow: hidden;
}
.game-passage-line {
  display: block;
}
.game-passage .is-overflowing .game-passage-line {
  mask-image: linear-gradient(
    90deg,
    #000 calc(100% - 54px),
    transparent calc(100% - 4px)
  );
}
.game-passage-haze {
  position: absolute;
  inset: 0;
  filter: blur(1.6px);
  mask-image: linear-gradient(
    90deg,
    transparent calc(100% - 52px),
    #000 calc(100% - 32px),
    transparent
  );
  pointer-events: none;
}
.game-passage figcaption {
  margin-top: 6px;
  color: var(--subtle);
  font-size: 10px;
  line-height: 1.5;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.game-passage figcaption span {
  margin-left: 8px;
}
.game-passage-enter-active,
.game-passage-leave-active {
  transition:
    opacity 220ms ease,
    translate 300ms cubic-bezier(0.22, 1, 0.36, 1);
}
.game-passage-leave-active {
  position: absolute;
  inset: 0;
  pointer-events: none;
}
.game-passage-enter-from {
  opacity: 0;
  translate: 0 5px;
}
.game-passage-leave-to {
  opacity: 0;
  translate: 0 -4px;
}
@media (prefers-reduced-motion: reduce) {
  .game-passage-enter-active,
  .game-passage-leave-active {
    transition: none;
  }
}
:root[data-motion='reduced'] .game-passage *,
:root[data-motion='light'] .game-passage * {
  transition: none;
}
</style>
