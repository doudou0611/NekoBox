<script setup lang="ts">
import { nextTick } from 'vue';
import { desktop } from '../stores/library';
import type { PreviewGame } from '../preview/data';
import CatalogStoryPanel from './CatalogStoryPanel.vue';
import HikarinagiRatesWall from './HikarinagiRatesWall.vue';
import CatalogReviews from './CatalogReviews.vue';
defineProps<{ game: Pick<PreviewGame, 'game_id' | 'description'> }>();
const page = defineModel<'introduction' | 'characters' | 'ratings'>('page', {
  default: 'introduction',
});
async function showRatings() {
  page.value = 'ratings';
  await nextTick();
  document.getElementById('story-tab-ratings')?.focus({ preventScroll: true });
}
</script>
<template>
  <div class="story-overview">
    <Transition name="story-page" mode="out-in">
      <section
        :id="`story-panel-${page}`"
        :key="page"
        class="story-page"
        role="tabpanel"
        :aria-labelledby="`story-tab-${page}`"
        tabindex="0"
      >
        <div v-if="page === 'introduction'" class="story-introduction">
          <article class="detail-prose story-description">
            <p class="eyebrow">ABOUT THIS STORY</p>
            <h2>作品简介</h2>
            <p
              v-for="(paragraph, index) in game.description
                .split('\n')
                .filter(Boolean)"
              :key="index"
            >
              {{ paragraph }}
            </p>
            <p v-if="!game.description.trim()" class="story-empty">
              这个故事的简介还未补全，可在“资料”中刮削或编辑。
            </p>
          </article>
          <div class="story-sidebar">
            <HikarinagiRatesWall
              :game-id="game.game_id"
              summary
              @show-ratings="showRatings"
            />
            <CatalogStoryPanel :game-id="game.game_id" notes-only />
          </div>
        </div>
        <CatalogStoryPanel
          v-else-if="page === 'characters'"
          :game-id="game.game_id"
        />
        <div v-else class="story-rating-page">
          <HikarinagiRatesWall :game-id="game.game_id" /><CatalogReviews
            :game-id="game.game_id"
          />
        </div>
        <p v-if="!desktop && page === 'characters'" class="story-empty">
          在桌面版匹配作品后，这里会展示完整的人物资料。
        </p>
      </section>
    </Transition>
  </div>
</template>
<style scoped>
.story-overview {
  min-width: 0;
  container: story-overview / inline-size;
}
.story-page {
  min-width: 0;
}
.story-introduction {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 32px;
  align-items: start;
}
.story-sidebar {
  display: grid;
  gap: 20px;
  min-width: 0;
  align-self: start;
}
.story-description {
  max-width: 74ch;
  overflow-wrap: anywhere;
}
.story-rating-page {
  display: grid;
  gap: 32px;
  min-width: 0;
}
.story-empty {
  margin-top: 20px;
  color: var(--muted);
  line-height: 1.8;
  font-size: var(--type-label);
}
@container story-overview (min-width:850px) {
  .story-introduction {
    grid-template-columns: minmax(0, 1fr) minmax(300px, 380px);
    gap: clamp(32px, 4cqi, 64px);
  }
}
.story-page-enter-active,
.story-page-leave-active {
  transition:
    opacity var(--feedback-duration) var(--ease-standard),
    transform var(--feedback-duration) var(--ease-standard);
}
.story-page-enter-from {
  opacity: 0;
  transform: translateY(8px);
}
.story-page-leave-to {
  opacity: 0;
  transform: translateY(-4px);
}
:root[data-motion='light'] .story-page-enter-from,
:root[data-motion='light'] .story-page-leave-to {
  transform: none;
}
:root[data-motion='reduced'] .story-page-enter-active,
:root[data-motion='reduced'] .story-page-leave-active {
  transition: none;
  transform: none;
}
@media (prefers-reduced-motion: reduce) {
  .story-page-enter-active,
  .story-page-leave-active {
    transition: none;
    transform: none;
  }
}
</style>
