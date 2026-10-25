<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { useRoute } from 'vue-router';
import { returnFromPreviewDetail } from '../composables/useSharedTransition';
import { useCoverAtmosphere } from '../composables/useCoverAtmosphere';
import {
  preview,
  toggleFavorite,
  showDemoAction,
  notify,
  desktop,
  loadDetail,
  launchGame,
} from '../stores/library';
import LocalInstallation from '../components/LocalInstallation.vue';
import GameLibraryActions from '../components/GameLibraryActions.vue';
import {
  hikariField,
  gameDownload,
  startHikariDownload,
} from '../stores/hikariField';
import PlaytimePanel from '../components/PlaytimePanel.vue';
import SavePanel from '../components/SavePanel.vue';
import GameInformation from '../components/GameInformation.vue';
import ScreenshotsPanel from '../components/ScreenshotsPanel.vue';
import StoryOverview from '../components/StoryOverview.vue';
import { formatPlaytime } from '../preview/data';
import PreviewCover from '../components/preview/PreviewCover.vue';
import PreviewIcon from '../components/preview/PreviewIcon.vue';
import PreviewTooltip from '../components/preview/PreviewTooltip.vue';
import GameStatusSelect from '../components/GameStatusSelect.vue';
import DetailCoverBackdrop from '../components/DetailCoverBackdrop.vue';
import ArtworkCompositionEditor from '../components/ArtworkCompositionEditor.vue';
import { useDetailArtwork } from '../composables/useDetailArtwork';
const route = useRoute();
const game = computed(() =>
  preview.games.find((item) => item.game_id === route.params.game_id),
);
const {
  artwork,
  portrait,
  pending: artPending,
  settled: artSettled,
} = useDetailArtwork(() => game.value);
const tab = ref('overview');
const overviewPage = ref<'introduction' | 'characters' | 'ratings'>(
  'introduction',
);
const overviewPages = [
  { key: 'introduction', label: '简介' },
  { key: 'characters', label: '人物' },
  { key: 'ratings', label: '评分' },
] as const;
function moveOverviewPage(event: KeyboardEvent) {
  if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
  event.preventDefault();
  const index = overviewPages.findIndex(
    (item) => item.key === overviewPage.value,
  );
  const next =
    event.key === 'Home'
      ? 0
      : event.key === 'End'
        ? overviewPages.length - 1
        : (index +
            (event.key === 'ArrowRight' ? 1 : -1) +
            overviewPages.length) %
          overviewPages.length;
  overviewPage.value = overviewPages[next]!.key;
  document.getElementById(`story-tab-${overviewPage.value}`)?.focus();
}
const remoteOnly = computed(
  () => Boolean(game.value?.hikari_field) && !game.value?.launchable,
);
const unavailable = computed(
  () => desktop && !remoteOnly.value && !game.value?.launchable,
);
const download = computed(() => gameDownload(game.value?.game_id || ''));
const startingDownload = computed(() =>
  hikariField.starting.includes(game.value?.game_id || ''),
);
const { atmosphere } = useCoverAtmosphere(
  () => (preview.missing_cover ? undefined : game.value?.cover_url),
  () => preview.theme,
);
const tabs = [
  { key: 'overview', label: '概览' },
  { key: 'activity', label: '游玩记录' },
  { key: 'saves', label: '存档' },
  { key: 'screenshots', label: '截图' },
  { key: 'information', label: '资料' },
  { key: 'launch', label: '启动' },
];
watch(
  () => [route.params.game_id, route.query.panel],
  () => {
    tab.value =
      route.query.panel === 'information' || route.query.panel === 'launch'
        ? route.query.panel
        : 'overview';
    overviewPage.value = 'introduction';
    if (desktop) void loadDetail(String(route.params.game_id ?? ''));
  },
  { immediate: true },
);
function moveTab(event: KeyboardEvent) {
  if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
  event.preventDefault();
  const index = tabs.findIndex((item) => item.key === tab.value);
  const next =
    event.key === 'Home'
      ? 0
      : event.key === 'End'
        ? tabs.length - 1
        : (index + (event.key === 'ArrowRight' ? 1 : -1) + tabs.length) %
          tabs.length;
  tab.value = tabs[next]!.key;
  document
    .querySelector<HTMLElement>(`[data-detail-tab="${tab.value}"]`)
    ?.focus();
}
</script>
<template>
  <div
    class="detail-page page-content cover-detail-page"
    data-detail-stage
    data-detail-layout="cover"
    :style="atmosphere"
  >
    <div class="detail-navigation">
      <button
        class="back-button detail-back-button"
        type="button"
        aria-label="返回原展廊位置"
        @click="returnFromPreviewDetail"
      >
        <PreviewIcon name="back" :size="18" />返回故事来处<span>Esc</span>
      </button>
    </div>
    <template v-if="game">
      <section class="detail-hero cover-story-hero" :aria-busy="artPending">
        <DetailCoverBackdrop
          :artwork="artwork"
          :portrait="portrait"
          :settled="artSettled"
        />
        <ArtworkCompositionEditor
          :game-id="game.game_id"
          :title="game.title"
          :source="artwork?.source ?? portrait"
          :aspect="artwork?.aspect ?? 0.75"
        />
        <div class="cover-story-edition" aria-hidden="true">
          <span>NEKOBOX / YOUR COLLECTION</span><span>一段值得珍藏的故事</span>
        </div>
        <div class="cover-story-heading">
          <div class="detail-cover-frame">
            <PreviewCover
              class="detail-cover"
              :data-shared-cover="game.game_id"
              :cover_url="game.cover_url"
              :title="game.title"
            />
          </div>
          <div class="detail-copy">
            <p class="cover-story-label">
              <span />{{ game.favorite ? '心中珍藏' : '你的故事，从这里继续' }}
            </p>
            <h1
              tabindex="-1"
              data-detail-heading
              :data-shared-title="game.game_id"
            >
              {{ game.title }}
            </h1>
            <p
              v-if="game.subtitle"
              class="detail-subtitle"
              :lang="desktop ? 'ja' : undefined"
            >
              {{ game.subtitle }}
            </p>
            <div class="detail-meta" aria-label="作品资料">
              <span
                ><small>评分</small
                ><strong v-if="game.source_rating != null"
                  >{{ game.source_rating.toFixed(1) }} / 10</strong
                ><strong v-else>暂无评分</strong></span
              >
              <span
                ><small>开发商</small
                ><strong>{{ game.developer || '开发商待补充' }}</strong></span
              >
              <span
                ><small>发行日期</small
                ><strong>{{ game.release_date || '日期待补充' }}</strong></span
              >
            </div>
            <div class="detail-tags" aria-label="作品标签">
              <span
                v-for="tag in [
                  ...new Set([
                    ...(desktop ? game.source_tags || [] : []),
                    ...game.tags,
                  ]),
                ]"
                :key="tag"
                >{{ tag }}</span
              >
              <span
                v-if="
                  !game.tags.length && !(desktop && game.source_tags?.length)
                "
                >暂无标签</span
              >
            </div>
            <p class="detail-intro">
              {{
                remoteOnly
                  ? '已拥有此游戏 · HIKARI FIELD'
                  : game.description.split('\n')[0]
              }}
            </p>
            <div class="detail-actions">
              <button
                class="primary-button"
                :disabled="
                  unavailable ||
                  (remoteOnly &&
                    Boolean(
                      download ||
                      startingDownload ||
                      !game.hikari_field?.released,
                    ))
                "
                @click="
                  remoteOnly
                    ? startHikariDownload(game.game_id)
                    : desktop
                      ? launchGame(game.game_id)
                      : showDemoAction('启动游戏')
                "
              >
                <PreviewIcon
                  :name="remoteOnly ? 'download' : 'play'"
                  :size="18"
                />{{
                  remoteOnly
                    ? download
                      ? '正在下载…'
                      : startingDownload
                        ? '正在准备…'
                        : !game.hikari_field?.released
                          ? '暂未开放下载'
                          : '下载游戏'
                    : unavailable
                      ? game.install_count
                        ? '需要配置启动入口'
                        : '尚未导入游戏版本'
                      : desktop
                        ? '启动游戏'
                        : '启动故事 · 演示'
                }}</button
              ><PreviewTooltip
                :text="game.favorite ? '取消演示收藏' : '加入演示收藏'"
              >
                <button
                  class="secondary-button favorite-detail"
                  :class="{ 'is-favorite': game.favorite }"
                  :aria-label="`${game.favorite ? '取消收藏' : '收藏'}${game.title}`"
                  :aria-pressed="game.favorite"
                  :data-favorite="game.game_id"
                  @click="toggleFavorite(game.game_id)"
                >
                  <PreviewIcon name="heart" :size="18" />{{
                    game.favorite ? '已收藏' : '收藏'
                  }}
                </button>
              </PreviewTooltip>
              <GameStatusSelect
                :key="game.game_id"
                :game-id="game.game_id"
                :status="game.status"
              />
              <div class="detail-playtime">
                <small>{{ desktop ? '故事记录时长' : '演示游玩时长' }}</small>
                <strong>{{ formatPlaytime(game.duration_minutes) }}</strong>
              </div>
            </div>
          </div>
        </div>
      </section>
      <div class="detail-tabs-row">
        <nav
          class="detail-tabs detail-main-tabs"
          role="tablist"
          aria-label="作品详情内容"
          @keydown="moveTab"
        >
          <button
            v-for="item in tabs"
            :id="`tab-${item.key}`"
            :key="item.key"
            role="tab"
            :data-detail-tab="item.key"
            :aria-selected="tab === item.key"
            :tabindex="tab === item.key ? 0 : -1"
            :aria-controls="`panel-${item.key}`"
            :class="{ active: tab === item.key }"
            @click="tab = item.key"
          >
            {{ item.label }}
          </button>
        </nav>
        <Transition name="overview-controls">
          <nav
            v-if="tab === 'overview'"
            class="detail-tabs detail-overview-tabs"
            role="tablist"
            aria-label="概览内容"
            @keydown="moveOverviewPage"
          >
            <button
              v-for="item in overviewPages"
              :id="`story-tab-${item.key}`"
              :key="item.key"
              type="button"
              role="tab"
              :aria-selected="overviewPage === item.key"
              :aria-controls="`story-panel-${item.key}`"
              :tabindex="overviewPage === item.key ? 0 : -1"
              :class="{ active: overviewPage === item.key }"
              @click="overviewPage = item.key"
            >
              {{ item.label }}
            </button>
          </nav>
        </Transition>
      </div>
      <Transition name="tab" mode="out-in">
        <section
          :id="`panel-${tab}`"
          :key="tab"
          class="detail-panel"
          :class="{
            'detail-panel--workspace':
              tab === 'information' || tab === 'launch',
            'detail-panel--saves': tab === 'saves',
            'detail-panel--overview': tab === 'overview',
          }"
          role="tabpanel"
          :aria-labelledby="`tab-${tab}`"
        >
          <template v-if="tab === 'information'">
            <GameInformation :key="game.game_id" :game-id="game.game_id" />
            <GameLibraryActions :key="game.game_id" :game-id="game.game_id" />
          </template>
          <LocalInstallation
            v-else-if="tab === 'launch'"
            :key="game.game_id"
            :game_id="game.game_id"
          />
          <template v-else-if="tab === 'overview'">
            <StoryOverview
              :key="game.game_id"
              v-model:page="overviewPage"
              :game="game"
            /> </template
          ><PlaytimePanel
            v-else-if="tab === 'activity'"
            :game-id="game.game_id"
          /><SavePanel
            v-else-if="tab === 'saves'"
            :key="game.game_id"
            :game-id="game.game_id"
          /><ScreenshotsPanel
            v-else-if="tab === 'screenshots'"
            :game-id="game.game_id"
          /><template v-else>
            <div class="detail-prose">
              <p class="eyebrow">A SPACE FOR FUTURE MEMORIES</p>
              <h2>
                {{
                  tabs.find((item) => item.key === tab)?.label
                }}，将在这里延续。
              </h2>
              <p>
                {{
                  desktop
                    ? '此面板尚未接入，不读取存档或截图；当前只提供顶部的基本进程时长记录。'
                    : '此面板尚未实现。原型不读取真实记录、存档或截图，也不会创建模拟数据库记录。'
                }}
              </p>
              <button
                class="secondary-button"
                @click="
                  showDemoAction(
                    tabs.find((item) => item.key === tab)?.label ?? '此功能',
                  )
                "
              >
                {{ desktop ? '了解功能状态' : '了解演示边界'
                }}<PreviewIcon name="arrow" :size="17" />
              </button>
            </div>
          </template>
        </section>
      </Transition>
      <details v-if="!desktop" class="prototype-tools">
        <summary>原型异常测试 · 不属于正式产品界面</summary>
        <div>
          <button
            class="quiet-button"
            aria-label="演示源卡消失"
            @click="
              preview.show_empty = !preview.show_empty;
              notify(
                preview.show_empty
                  ? '源展廊已切为空库；返回将柔和降级。'
                  : '源展廊已恢复。',
              );
            "
          >
            {{ preview.show_empty ? '恢复源展廊' : '演示源卡消失' }}</button
          ><button
            class="quiet-button"
            aria-label="演示缺失封面"
            @click="preview.missing_cover = !preview.missing_cover"
          >
            {{ preview.missing_cover ? '恢复封面' : '演示缺失封面' }}
          </button>
        </div>
      </details>
    </template>
    <section v-else class="empty-stage">
      <PreviewIcon name="spark" :size="44" />
      <h1 tabindex="-1" data-detail-heading>这个故事，还不在展廊里。</h1>
      <p>
        {{
          desktop
            ? '未找到本地作品，请检查是否已移除库记录或数据库是否可用。'
            : '未找到演示作品。此原型不查询真实数据库或远端服务。'
        }}
      </p>
    </section>
  </div>
</template>
<style scoped>
.detail-panel--workspace {
  background: transparent;
  border: 0;
  box-shadow: none;
  padding: 0;
  backdrop-filter: none;
  display: grid;
  grid-template-columns: minmax(0, 1fr);
}
.detail-panel--overview {
  display: block;
  min-width: 0;
}
</style>

<style scoped>
.detail-panel--saves {
  background: transparent;
  border: 0;
  box-shadow: none;
  padding: 0;
  backdrop-filter: none;
  min-width: 0;
}
.detail-panel--saves :deep(input),
.detail-panel--saves :deep(select) {
  min-width: 0;
  max-width: 100%;
}
.detail-panel--saves :deep(p),
.detail-panel--saves :deep(code) {
  overflow-wrap: anywhere;
}
</style>

<style scoped>
.detail-tabs-row {
  display: flex;
  align-items: center;
  gap: clamp(20px, 4vw, 56px);
  margin-top: var(--space-48);
  border-bottom: 1px solid var(--border);
  min-width: 0;
}
.detail-tabs-row .detail-tabs {
  margin-top: 0;
  border-bottom: 0;
}
.detail-main-tabs {
  flex: 1 1 auto;
  min-width: 0;
  scrollbar-width: none;
}
.detail-main-tabs::-webkit-scrollbar {
  display: none;
}
.detail-overview-tabs {
  flex: 0 0 auto;
  justify-content: flex-end;
  margin-left: auto;
  gap: var(--space-32);
}
.detail-tabs-row button {
  transition:
    color var(--feedback-duration),
    border-color var(--feedback-duration);
}
.detail-tabs-row button:focus-visible {
  outline: 2px solid var(--accent-ink, var(--accent));
  outline-offset: -2px;
  border-radius: 3px;
}
.overview-controls-enter-active,
.overview-controls-leave-active {
  transition:
    opacity var(--feedback-duration) var(--ease-standard),
    transform var(--feedback-duration) var(--ease-standard);
}
.overview-controls-enter-from,
.overview-controls-leave-to {
  opacity: 0;
  transform: translateY(3px);
}
:root[data-motion='light'] .overview-controls-enter-from,
:root[data-motion='light'] .overview-controls-leave-to {
  transform: none;
}
:root[data-motion='reduced'] .overview-controls-enter-active,
:root[data-motion='reduced'] .overview-controls-leave-active,
:root[data-motion='reduced'] .detail-tabs-row button {
  transition: none;
  transform: none;
}
@media (prefers-reduced-motion: reduce) {
  .overview-controls-enter-active,
  .overview-controls-leave-active,
  .detail-tabs-row button {
    transition: none;
    transform: none;
  }
}
@media (max-width: 700px) {
  .detail-tabs-row {
    gap: 20px;
  }
  .detail-main-tabs {
    gap: 20px;
  }
  .detail-overview-tabs {
    gap: 18px;
  }
}
</style>

<style scoped>
.cover-detail-page {
  container: cover-detail / inline-size;
  padding-top: 28px;
}
.cover-story-hero {
  position: relative;
  isolation: isolate;
  display: flex;
  flex-direction: column;
  justify-content: flex-end;
  min-height: clamp(420px, 16cqw + 46svh, 760px);
  padding: clamp(22px, 4svh, 54px) clamp(24px, 3.6vw, 54px);
  overflow: hidden;
  border: 1px solid var(--border);
  border-radius: 24px;
  box-shadow: 0 20px 60px -45px var(--cover-secondary, var(--accent));
}
.cover-story-edition {
  position: absolute;
  left: clamp(24px, 3.6vw, 54px);
  right: clamp(24px, 3.6vw, 54px);
  top: 24px;
  height: 64px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 24px;
  color: var(--subtle);
  font-size: 9px;
  letter-spacing: 0.17em;
}
.cover-story-heading {
  display: block;
  width: 100%;
  padding-top: clamp(80px, 10svh, 110px);
}
.cover-story-hero .detail-cover-frame {
  position: absolute;
  left: clamp(24px, 3.6vw, 54px);
  top: 24px;
  width: 48px;
  max-width: 48px;
}
.cover-story-edition > span:first-child {
  margin-left: 66px;
}
.cover-story-hero .detail-cover {
  aspect-ratio: 3/4;
  border-radius: 10px;
  overflow: hidden;
}
.cover-story-hero .detail-copy {
  min-width: 0;
  max-width: min(850px, 78%);
}
.cover-story-label {
  display: flex;
  gap: 9px;
  align-items: center;
  color: var(--accent-ink, var(--accent));
  font-size: 11px;
  letter-spacing: 0.08em;
  margin: 0 0 14px;
}
.cover-story-label > span {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: currentColor;
  box-shadow: 0 0 0 5px var(--accent-wash);
}
.cover-story-hero h1 {
  font-size: calc(clamp(30px, min(3.7vw, 6svh), 62px) * var(--font-scale, 1));
  line-height: 1.25;
  margin: 0 0 14px;
  text-wrap: balance;
  overflow-wrap: anywhere;
}
.cover-story-hero .detail-subtitle {
  color: var(--muted);
  margin-bottom: clamp(12px, 2.2svh, 22px);
}
.cover-story-hero .detail-tags {
  max-height: 60px;
  overflow: auto;
  margin-top: clamp(10px, 1.8svh, 18px);
}
.cover-story-hero .detail-intro {
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
  margin-top: clamp(12px, 2svh, 20px);
  max-width: 58ch;
}
.cover-story-hero .detail-actions {
  margin-top: clamp(14px, 2.4svh, 24px);
  gap: 10px;
}
.cover-story-hero .detail-playtime {
  width: 100%;
  min-height: 20px;
  margin-top: 6px;
  padding: 0;
}
.cover-detail-page .detail-tabs-row {
  margin-top: 28px;
}
.cover-detail-page .detail-panel {
  animation: cover-panel-arrive 420ms cubic-bezier(0.22, 1, 0.36, 1) both;
}
@keyframes cover-panel-arrive {
  from {
    opacity: 0;
    transform: translateY(12px);
  }
  to {
    opacity: 1;
    transform: none;
  }
}
@media (max-width: 1000px) {
  .cover-story-hero .detail-copy {
    max-width: 90%;
  }
  .cover-story-edition > span:last-child {
    display: none;
  }
}
@media (max-width: 700px) {
  .cover-story-hero {
    padding: 24px;
  }
  .cover-story-heading {
    padding-top: 96px;
  }
  .cover-story-edition > span:first-child {
    margin-left: 58px;
  }
  .cover-story-hero .detail-cover-frame {
    width: 40px;
  }
  .cover-story-hero .detail-copy {
    max-width: 100%;
    width: 100%;
  }
  .cover-story-hero h1 {
    font-size: calc(30px * var(--font-scale, 1));
  }
  .cover-story-hero .detail-subtitle {
    margin-bottom: 16px;
  }
  .cover-story-hero .detail-tags {
    max-height: 30px;
  }
  .cover-story-hero .detail-intro {
    margin-top: 14px;
  }
  .cover-story-hero .detail-actions {
    margin-top: 18px;
  }
  .cover-detail-page .detail-tabs-row {
    flex-wrap: wrap;
    gap: 0;
  }
  .cover-detail-page .detail-overview-tabs {
    margin-left: 0;
  }
}
@media (prefers-reduced-motion: reduce) {
  .cover-detail-page .detail-panel {
    animation: none;
  }
}
:root[data-motion='reduced'] .cover-detail-page .detail-panel,
:root[data-motion='light'] .cover-detail-page .detail-panel {
  animation: none;
}
</style>
