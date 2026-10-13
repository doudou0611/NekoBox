<script setup lang="ts">
import PreviewCover from './preview/PreviewCover.vue';
import { onUnmounted } from 'vue';
import { useWindowSize } from '@vueuse/core';
import { gameDrag, cancelGameDrag } from '../services/gameDrag';
const { width, height } = useWindowSize();
// This overlay owns no pointer events; the original game retains its identity.
onUnmounted(cancelGameDrag);
</script>
<template>
  <Teleport to="body">
    <div
      v-if="gameDrag"
      class="game-drag-overlay"
      :class="{
        'drag-cover': gameDrag.cover_drag,
      }"
      :data-allowed="gameDrag.allowed"
      :style="{
        left: `${gameDrag.cover_drag ? gameDrag.x - gameDrag.offset_x : Math.max(8, Math.min(gameDrag.x + 14, width - 256))}px`,
        top: `${gameDrag.cover_drag ? gameDrag.y - gameDrag.offset_y : Math.max(60, Math.min(gameDrag.y, height - 60))}px`,
        width: gameDrag.cover_drag ? `${gameDrag.cover_width}px` : undefined,
        height: gameDrag.cover_drag ? `${gameDrag.cover_height}px` : undefined,
      }"
      aria-hidden="true"
    >
      <PreviewCover
        v-if="gameDrag.cover_drag"
        :cover_url="gameDrag.cover_url"
        :title="gameDrag.title"
        class="drag-art"
      />
      <template v-else>
        <strong>{{ gameDrag.title }}</strong>
        <span>{{ gameDrag.hint }}</span>
      </template>
    </div>
  </Teleport>
</template>
<style>
.game-drag-overlay {
  position: fixed;
  z-index: 240;
  pointer-events: none;
  transform: translateY(-50%);
  max-width: min(240px, calc(100vw - 32px));
  padding: 10px 14px;
  border: 1px solid var(--border-strong);
  border-radius: var(--radius-sm);
  background: var(--surface);
  color: var(--text);
  box-shadow: var(--shadow-modal);
}
.game-drag-overlay.drag-cover {
  box-sizing: border-box;
  transform: rotate(-1deg) scale(1.025);
  transform-origin: center;
  padding: 0;
  max-width: none;
  border: 0;
  border-radius: var(--radius-lg);
  overflow: hidden;
  background: transparent;
  box-shadow: var(--shadow-modal);
  animation: drag-cover-lift 180ms var(--ease-standard) both;
  will-change: left, top;
}
.game-drag-overlay .drag-art {
  width: 100%;
  height: 100%;
  aspect-ratio: auto;
  border-radius: inherit;
}
@keyframes drag-cover-lift {
  from {
    transform: rotate(0) scale(1);
  }
  to {
    transform: rotate(-1deg) scale(1.025);
  }
}
:root[data-motion='reduced'] .game-drag-overlay.drag-cover,
:root[data-motion='light'] .game-drag-overlay.drag-cover {
  animation: none;
  transform: none;
}
@media (prefers-reduced-motion: reduce) {
  .game-drag-overlay.drag-cover {
    animation: none;
    transform: none;
  }
}
.game-drag-overlay strong,
.game-drag-overlay span {
  display: block;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
.game-drag-overlay strong {
  font-size: var(--type-small);
}
.game-drag-overlay span {
  margin-top: 4px;
  font-size: calc(11px * var(--font-scale, 1));
  color: var(--muted);
}
.game-drag-overlay[data-allowed='true'] {
  border-color: var(--accent);
}
</style>
