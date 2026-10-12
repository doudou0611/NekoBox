<script setup lang="ts">
import { computed, ref } from 'vue';
import { desktop, local } from '../stores/library';
import GameRemovalDialog from './GameRemovalDialog.vue';
import PreviewIcon from './preview/PreviewIcon.vue';
const props = defineProps<{ gameId: string }>();
const versionOpen = ref(false),
  libraryOpen = ref(false),
  busy = ref(false);
const versions = computed(
  () => local.records[props.gameId]?.installations.length ?? 0,
);
</script>
<template>
  <section
    v-if="desktop"
    class="library-management"
    aria-label="管理游戏与版本"
  >
    <div>
      <p class="eyebrow">YOUR STORY STAYS</p>
      <h3>游戏与版本</h3>
      <p>版本可以更换，游玩记录留在游戏库。</p>
    </div>
    <div class="library-management-actions">
      <button
        class="secondary-button"
        :disabled="busy || !versions"
        @click="versionOpen = true"
      >
        <PreviewIcon name="folder" :size="17" />移除游戏版本
      </button>
      <button
        class="secondary-button library-remove"
        :disabled="busy"
        @click="libraryOpen = true"
      >
        <PreviewIcon name="trash" :size="17" />移出游戏库
      </button>
    </div>
    <GameRemovalDialog
      v-model="versionOpen"
      :game-id="gameId"
      mode="version"
      @busy="busy = $event"
    />
    <GameRemovalDialog
      v-model="libraryOpen"
      :game-id="gameId"
      mode="library"
      @busy="busy = $event"
    />
  </section>
</template>
<style scoped>
.library-management {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 24px;
  padding: 24px;
  margin-top: 24px;
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  background: var(--surface-glass);
}
.library-management h3 {
  font-size: calc(18px * var(--font-scale, 1));
  margin: 6px 0;
}
.library-management p {
  margin: 0;
  color: var(--muted);
  font-size: calc(13px * var(--font-scale, 1));
  line-height: 1.7;
}
.library-management-actions {
  display: flex;
  gap: 12px;
  flex-wrap: wrap;
}
.library-remove {
  color: var(--danger);
}
@media (max-width: 800px) {
  .library-management {
    flex-direction: column;
    align-items: stretch;
  }
  .library-management-actions button {
    flex: 1;
  }
}
</style>
