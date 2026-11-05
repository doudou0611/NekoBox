<script setup lang="ts">
import { computed, onUnmounted, reactive, ref, watch } from 'vue';
import HikarinagiReviewDialog from './HikarinagiReviewDialog.vue';
import CommunityRatingOverview from './CommunityRatingOverview.vue';
import CommunityScoreSummary from './CommunityScoreSummary.vue';
import { catalogBindingKey } from '../services/catalogIdentity';
import { api, desktop, errorText, local } from '../stores/library';
import type { GameDetail, SourcedField } from '../types/domain';
import {
  createRatesLoader,
  type RatesWallState,
} from '../services/hikarinagiRates';
import {
  communityRatings,
  createKunRatesLoader,
  ratingBars,
  type CommunityRating,
  type KunRatesState,
} from '../services/communityRatings';

const props = defineProps<{ gameId: string; summary?: boolean }>();
const emit = defineEmits<{ showRatings: [] }>();
const reviewDialog = ref<InstanceType<typeof HikarinagiReviewDialog>>();
const hika = reactive<RatesWallState>({
  game_id: '',
  wall: null,
  loading: false,
  error: '',
});
const kun = reactive<KunRatesState>({
  game_id: '',
  snapshot: null,
  loading: false,
  error: '',
});
const hikaLoader = createRatesLoader(
  hika,
  (game_id, refresh) => api('get_hikarinagi_rates', { game_id, refresh }),
  errorText,
);
const kunLoader = createKunRatesLoader(
  kun,
  (game_id, refresh) => api('get_kun_ratings', { game_id, refresh }),
  errorText,
);
const metadata = ref<{ game: string; fields: SourcedField[] }>({
  game: '',
  fields: [],
});
const chosen = ref<string | null>(null);
const wallElement = ref<HTMLElement>();
watch(
  [
    () => props.gameId,
    () => (local.records[props.gameId] as GameDetail | undefined)?.metadata,
  ],
  ([game, fields]) => {
    // Library summary updates omit metadata; retain this work's detail snapshot.
    if (fields) metadata.value = { game, fields };
    else if (metadata.value.game !== game)
      metadata.value = { game, fields: [] };
  },
  { immediate: true, deep: true },
);
watch(
  () => props.gameId,
  () => {
    chosen.value = null;
  },
);
const fields = computed(() =>
  metadata.value.game === props.gameId ? metadata.value.fields : [],
);
const binding = (providers: string[]) =>
  catalogBindingKey(fields.value, providers);
watch(
  [() => props.gameId, () => binding(['hikarinagi'])],
  ([game]) => {
    if (desktop) void hikaLoader.refresh(game);
  },
  { immediate: true },
);
watch(
  [
    () => props.gameId,
    () => binding(['kun', 'bangumi', 'vndb', 'steam', 'hikarifield']),
    () =>
      fields.value
        .filter((f) => f.provider === 'kun' && f.field === 'source_ratings')
        .map((f) => [f.remote_id, f.fetched_at, f.value].join(':'))
        .join('|'),
  ],
  ([game]) => {
    if (desktop) void kunLoader.refresh(game);
  },
  { immediate: true },
);
onUnmounted(() => {
  hikaLoader.dispose();
  kunLoader.dispose();
});
const ratings = computed(() =>
  desktop
    ? communityRatings(
        fields.value,
        kun.game_id === props.gameId ? kun.snapshot : null,
        hika.game_id === props.gameId ? hika.wall : null,
      )
    : [],
);
const selected = computed(() =>
  chosen.value === null
    ? ratings.value[0]
    : ratings.value.find((r) => r.source === chosen.value),
);
const loading = computed(() => hika.loading || kun.loading);
const bars = computed(() => (selected.value ? ratingBars(selected.value) : []));
const histogramCount = computed(() =>
  bars.value.reduce((sum, row) => sum + row.count, 0),
);
const distributionNote = computed(() =>
  selected.value?.source === 'erogamescape'
    ? '分布来自评论样本，与总评分人数可能不同。'
    : selected.value?.source === 'vndb'
      ? '分布仅包含公开投票，可能少于总评分人数。'
      : '',
);
const statuses = computed(() =>
  selected.value?.source === 'hikarinagi' && hika.wall
    ? [
        { label: '通关', count: hika.wall.status_counts.completed },
        { label: '在玩', count: hika.wall.status_counts.going },
        { label: '搁置', count: hika.wall.status_counts.on_hold },
        { label: '弃坑', count: hika.wall.status_counts.dropped },
      ].filter((row) => row.count > 0)
    : [],
);
const notices = computed(() =>
  [
    hika.error ? `Hikarinagi：${hika.error}` : hika.wall?.message,
    kun.error ? `鲲 Galgame：${kun.error}` : kun.snapshot?.message,
  ].filter((v): v is string => !!v),
);
const integer = (value: number) => new Intl.NumberFormat('zh-CN').format(value);
const scoreText = (row: CommunityRating) =>
  row.score == null
    ? '—'
    : new Intl.NumberFormat('zh-CN', {
        minimumFractionDigits:
          row.scale === 100 ? 0 : row.source === 'vndb' ? 2 : 1,
        maximumFractionDigits: 2,
      }).format(row.score);
const fetchedTime = computed(() => {
  const at = selected.value?.fetchedAt;
  return at && Number.isFinite(Date.parse(at))
    ? new Date(at).toLocaleString('zh-CN', {
        year: 'numeric',
        month: '2-digit',
        day: '2-digit',
        hour: '2-digit',
        minute: '2-digit',
      })
    : '';
});
function refresh() {
  void hikaLoader.refresh(props.gameId, true);
  void kunLoader.refresh(props.gameId, true);
}
function closeDetails() {
  const source = selected.value?.source;
  chosen.value = '';
  wallElement.value
    ?.querySelector<HTMLButtonElement>(
      `.wall-score-card[data-source="${source}"]`,
    )
    ?.focus();
}
</script>

<template>
  <aside
    ref="wallElement"
    class="hikarinagi-wall"
    :class="{ 'wall--summary': summary }"
    aria-labelledby="community-wall-title"
    :aria-busy="loading"
  >
    <header class="wall-heading">
      <div>
        <p class="eyebrow">COMMUNITY VOICES</p>
        <div class="wall-title-row">
          <h2 id="community-wall-title">
            {{ summary ? '社区口碑' : '社区评分' }}
          </h2>
          <span v-if="ratings.length" class="wall-source-count"
            >{{ ratings.length }} 个社区</span
          >
        </div>
      </div>
      <button
        v-if="desktop"
        class="wall-refresh"
        :disabled="loading"
        aria-label="刷新安利墙评分"
        @click="refresh"
      >
        <svg
          :class="{ spinning: loading }"
          width="16"
          height="16"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="1.6"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path
            d="M20 7v5h-5M4 17v-5h5M6 6a8 8 0 0 1 14 6M18 18a8 8 0 0 1-14-6"
          />
        </svg>
        <span>{{ loading ? '更新中' : '刷新评分' }}</span>
      </button>
    </header>
    <p v-if="!desktop" class="wall-empty">
      浏览器预览不获取社区评分。桌面版会展示已匹配作品的多来源口碑。
    </p>
    <div
      v-else-if="!ratings.length && loading"
      class="wall-skeleton"
      role="status"
      aria-label="正在读取社区评分"
    >
      <span v-for="i in 4" :key="i"></span>
    </div>
    <p v-else-if="!ratings.length" class="wall-empty">
      暂无社区评分。匹配作品来源后，可点击刷新获取多站评分。
    </p>
    <template v-if="ratings.length">
      <CommunityScoreSummary :ratings="ratings" />
      <template v-if="summary">
        <dl class="wall-summary-sources">
          <div v-for="rating in ratings" :key="rating.source">
            <dt>{{ rating.label }}</dt>
            <dd>
              <strong>{{ scoreText(rating) }}</strong
              ><span> / {{ rating.scale }}</span>
            </dd>
          </div>
        </dl>
        <button class="wall-summary-link" @click="emit('showRatings')">
          完整评分与玩家短评 <span aria-hidden="true">↗</span>
        </button>
      </template>
      <template v-else>
        <div class="wall-score-grid" role="group" aria-label="社区评分来源">
          <button
            v-for="rating in ratings"
            :key="rating.source"
            class="wall-score-card"
            :class="{ selected: selected?.source === rating.source }"
            :data-source="rating.source"
            :aria-expanded="selected?.source === rating.source"
            :aria-label="`查看 ${rating.label} 评分详情`"
            @click="chosen = rating.source"
          >
            <span class="wall-card-heading"
              ><span class="wall-provider"
                ><span class="wall-provider-mark" aria-hidden="true">{{
                  rating.mark
                }}</span
                >{{ rating.label }}</span
              ><span
                v-if="rating.rank"
                class="wall-rank"
                :title="`${rating.label} 站内排名`"
                >#{{ integer(rating.rank) }}</span
              ></span
            >
            <span class="wall-card-score"
              ><strong>{{ scoreText(rating) }}</strong
              ><span>/ {{ rating.scale }}</span></span
            >
            <span class="wall-card-meta"
              ><span>{{
                rating.voteCount == null
                  ? '评分人数未知'
                  : rating.voteCount === 0
                    ? '暂无评分'
                    : `${integer(rating.voteCount)} 人评分`
              }}</span
              ><span class="wall-metric">{{ rating.metric }}</span></span
            >
          </button>
        </div>
        <Transition name="wall-details" mode="out-in">
          <section
            v-if="selected"
            :key="selected.source"
            class="wall-details"
            :aria-label="`${selected.label} 社区详情`"
          >
            <header class="wall-detail-heading">
              <h3>{{ selected.label }} · 来源详情</h3>
              <button
                class="wall-refresh"
                aria-label="收起来源详情"
                @click="closeDetails"
              >
                收起详情 <span aria-hidden="true">×</span>
              </button>
            </header>
            <div class="wall-distribution">
              <div class="wall-section-heading">
                <h3>{{ selected.label }}<span>评分分布</span></h3>
                <span v-if="bars.length"
                  >{{ integer(histogramCount) }} 票样本</span
                >
              </div>
              <div
                v-if="bars.length"
                class="wall-histogram"
                role="img"
                :aria-label="`评分分布：${bars.map((bar) => `${bar.score} 分 ${bar.count} 票`).join('，')}`"
              >
                <div
                  v-for="bar in bars"
                  :key="bar.score"
                  class="wall-bar-column"
                  :class="{ peak: bar.peak }"
                  :title="`${bar.score} 分 · ${integer(bar.count)} 票`"
                >
                  <div class="wall-bar-track">
                    <div
                      class="wall-bar"
                      :style="{ height: `${bar.height}%` }"
                    ></div>
                  </div>
                  <span>{{ bar.score }}</span>
                </div>
              </div>
              <p v-else class="wall-empty wall-no-distribution">
                该来源暂未提供评分分布。
              </p>
              <p
                v-if="bars.length && distributionNote"
                class="wall-distribution-note"
              >
                {{ distributionNote }}
              </p>
              <div
                v-if="
                  selected.stats.average != null || selected.stats.stdev != null
                "
                class="wall-statistics"
              >
                <span v-if="selected.stats.average != null"
                  >平均分 <strong>{{ selected.stats.average }}</strong> /
                  {{ selected.scale }}</span
                ><span v-if="selected.stats.stdev != null"
                  >标准差 <strong>{{ selected.stats.stdev }}</strong></span
                >
              </div>
            </div>
            <div
              v-if="
                selected.tags.length ||
                statuses.length ||
                (selected.source === 'hikarinagi' && hika.wall)
              "
              class="wall-community-details"
            >
              <dl v-if="statuses.length" class="wall-statuses">
                <div v-for="status in statuses" :key="status.label">
                  <dt>{{ status.label }}</dt>
                  <dd>{{ integer(status.count) }}</dd>
                </div>
              </dl>
              <ul
                v-if="selected.tags.length"
                class="wall-keywords"
                :aria-label="`${selected.label} 社区热门标签`"
              >
                <li v-for="tag in selected.tags" :key="tag.word">
                  <span aria-hidden="true">#</span><span>{{ tag.word }}</span
                  ><strong v-if="tag.count != null">{{ tag.count }}</strong>
                </li>
              </ul>
              <button
                v-if="selected.source === 'hikarinagi' && hika.wall"
                class="wall-rating-action"
                @click="reviewDialog?.open()"
              >
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path
                    d="m12 2.6 2.9 5.9 6.5.9-4.7 4.6 1.1 6.5-5.8-3.1-5.8 3.1 1.1-6.5-4.7-4.6 6.5-.9Z"
                  /></svg
                >在 Hikarinagi 评分
              </button>
            </div>
            <footer class="wall-source">
              <span
                >{{ selected.label }} · {{ selected.metric
                }}<template v-if="selected.via !== selected.label">
                  · 经{{ selected.via }}获取</template
                ></span
              ><span
                >{{ fetchedTime ? `更新于 ${fetchedTime}` : '本地资料快照'
                }}<template v-if="selected.cached"> · 本地快照</template
                ><template v-if="selected.stale"> · 待更新</template></span
              >
            </footer>
          </section>
        </Transition>
        <CommunityRatingOverview :ratings="ratings" />
      </template>
    </template>
    <button
      v-if="
        !summary && hika.wall && !ratings.some((r) => r.source === 'hikarinagi')
      "
      class="wall-rating-action wall-review-shortcut"
      @click="reviewDialog?.open()"
    >
      在 Hikarinagi 评分
    </button>
    <p v-for="notice in notices" :key="notice" class="wall-error" role="status">
      {{ notice }}
    </p>
  </aside>
  <HikarinagiReviewDialog
    v-if="!summary"
    ref="reviewDialog"
    :game-id="gameId"
    :remote-id="hika.wall?.remote_id ?? ''"
  />
</template>

<style scoped>
.hikarinagi-wall {
  container: community-wall / inline-size;
  width: 100%;
  min-width: 0;
  padding: clamp(18px, 2.5vw, 28px);
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  background: var(--surface-glass);
  color: var(--text);
}
.wall-heading,
.wall-title-row,
.wall-card-heading,
.wall-card-meta,
.wall-section-heading,
.wall-source {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}
.wall-heading {
  margin-bottom: 22px;
}
.wall-heading .eyebrow {
  margin: 0 0 7px;
  font-size: 10px;
  letter-spacing: 0.12em;
}
.wall-title-row {
  justify-content: flex-start;
  flex-wrap: wrap;
}
.wall-title-row h2 {
  margin: 0;
  font-size: calc(22px * var(--font-scale, 1));
  font-weight: 600;
}
.wall-source-count {
  font-size: var(--type-caption);
  color: var(--subtle);
}
.wall-refresh {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  flex-shrink: 0;
  padding: 8px 10px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  color: var(--muted);
  background: transparent;
  font-size: var(--type-caption);
  transition:
    background 0.16s,
    color 0.16s;
}
.wall-refresh:hover {
  color: var(--text);
  background: var(--accent-wash);
}
.wall-score-grid,
.wall-skeleton {
  display: flex;
  flex-wrap: wrap;
  gap: 12px;
}
.wall-score-card,
.wall-skeleton > span {
  flex: 1 1 175px;
}
.wall-score-card {
  display: flex;
  flex-direction: column;
  gap: 16px;
  min-width: 0;
  padding: 17px;
  border: 1px solid var(--border);
  border-radius: calc(var(--radius-lg) - 4px);
  background: color-mix(in srgb, var(--surface-glass) 75%, var(--accent-wash));
  color: var(--text);
  text-align: left;
  transition:
    border-color 0.18s,
    background 0.18s,
    transform 0.18s,
    box-shadow 0.18s;
}
.wall-score-card:hover {
  transform: translateY(-2px);
  border-color: var(--border-strong);
}
.wall-score-card.selected {
  border-color: var(--accent-ink, var(--accent));
  background: var(--accent-wash);
  box-shadow: inset 0 0 0 1px
    color-mix(in srgb, var(--accent-ink, var(--accent)) 12%, transparent);
}
.wall-score-card:focus-visible,
.wall-refresh:focus-visible,
.wall-rating-action:focus-visible {
  outline: 2px solid var(--accent-ink, var(--accent));
  outline-offset: 4px;
}
.wall-provider {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
  font-size: var(--type-label);
  font-weight: 550;
}
.wall-provider-mark {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  flex-shrink: 0;
  border: 1px solid var(--border);
  border-radius: 8px;
  color: var(--muted);
  font-size: 12px;
  background: var(--surface-glass);
}
.wall-rank {
  color: var(--muted);
  font-size: var(--type-caption);
  font-variant-numeric: tabular-nums;
}
.wall-card-score {
  display: flex;
  align-items: baseline;
  gap: 5px;
  font-variant-numeric: tabular-nums;
}
.wall-card-score strong {
  font-size: calc(38px * var(--font-scale, 1));
  line-height: 1;
  font-weight: 650;
  letter-spacing: -0.045em;
}
.wall-card-score > span {
  color: var(--subtle);
  font-size: var(--type-label);
}
.wall-card-meta {
  align-items: baseline;
  gap: 6px;
  flex-wrap: wrap;
  color: var(--muted);
  font-size: var(--type-caption);
  font-variant-numeric: tabular-nums;
}
.wall-metric {
  color: var(--subtle);
  font-size: 10px;
}
.wall-details {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 20px 28px;
  margin-top: 24px;
  padding-top: 22px;
  border-top: 1px solid var(--border);
}
.wall-detail-heading {
  grid-column: 1 / -1;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}
.wall-detail-heading h3 {
  margin: 0;
  color: var(--muted);
  font-size: var(--type-label);
  font-weight: 500;
}
.wall-distribution {
  min-width: 0;
}
.wall-section-heading {
  align-items: baseline;
  flex-wrap: wrap;
  color: var(--subtle);
  font-size: var(--type-caption);
}
.wall-section-heading h3 {
  display: flex;
  gap: 10px;
  margin: 0;
  color: var(--text);
  font-size: var(--type-label);
  font-weight: 550;
}
.wall-section-heading h3 span {
  color: var(--muted);
  font-weight: 400;
}
.wall-histogram {
  display: flex;
  gap: clamp(4px, 1vw, 12px);
  margin-top: 20px;
}
.wall-bar-column {
  flex: 1;
  min-width: 0;
  color: var(--subtle);
  text-align: center;
  font-size: var(--type-caption);
  font-variant-numeric: tabular-nums;
}
.wall-bar-track {
  display: flex;
  align-items: flex-end;
  height: 92px;
  border-bottom: 1px solid var(--border);
}
.wall-bar {
  width: 100%;
  border-radius: 5px 5px 0 0;
  background: color-mix(
    in srgb,
    var(--accent-ink, var(--accent)) 28%,
    transparent
  );
  transition: height 0.2s ease;
}
.wall-bar-column.peak .wall-bar {
  background: var(--accent-ink, var(--accent));
}
.wall-bar-column.peak > span {
  color: var(--text);
}
.wall-bar-column > span {
  display: block;
  margin-top: 8px;
}
.wall-distribution-note {
  margin: 12px 0 0;
  color: var(--subtle);
  font-size: var(--type-caption);
}
.wall-no-distribution {
  padding: 18px 0 4px;
}
.wall-statistics {
  display: flex;
  flex-wrap: wrap;
  gap: 20px;
  margin-top: 14px;
  color: var(--muted);
  font-size: var(--type-caption);
}
.wall-statistics strong {
  color: var(--text);
  font-weight: 500;
}
.wall-community-details {
  display: flex;
  flex-direction: column;
  gap: 16px;
  min-width: 0;
}
.wall-statuses {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 10px;
  margin: 0;
}
.wall-statuses dt {
  font-size: var(--type-caption);
  color: var(--subtle);
}
.wall-statuses dd {
  margin: 6px 0 0;
  font-variant-numeric: tabular-nums;
  font-size: var(--type-label);
}
.wall-keywords {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  list-style: none;
  padding: 0;
  margin: 0;
}
.wall-keywords li {
  display: inline-flex;
  align-items: baseline;
  gap: 5px;
  max-width: 100%;
  padding: 4px 9px;
  border: 1px solid var(--border);
  border-radius: 999px;
  color: var(--muted);
  font-size: var(--type-caption);
  overflow-wrap: anywhere;
}
.wall-keywords li > span:first-child {
  color: var(--subtle);
}
.wall-keywords strong {
  font-weight: 500;
}
.wall-rating-action {
  display: inline-flex;
  justify-content: center;
  align-items: center;
  gap: 7px;
  width: fit-content;
  min-height: 36px;
  margin-top: auto;
  padding: 8px 12px;
  border: 1px solid var(--border-strong);
  border-radius: var(--radius-control);
  color: var(--text);
  background: transparent;
  font-size: var(--type-caption);
}
.wall-rating-action:hover {
  background: var(--accent-wash);
}
.wall-review-shortcut {
  margin-top: 16px;
}
.wall-rating-action svg {
  width: 16px;
  height: 16px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.6;
}
.wall-source {
  grid-column: 1 / -1;
  flex-wrap: wrap;
  color: var(--subtle);
  font-size: var(--type-caption);
  line-height: 1.7;
}
.wall-empty,
.wall-error {
  margin: 0;
  color: var(--muted);
  font-size: var(--type-caption);
  line-height: 1.8;
}
.wall-error {
  margin-top: 14px;
}
.wall-skeleton > span {
  height: 144px;
  border-radius: var(--radius-lg);
  background: var(--accent-wash);
  animation: wall-pulse 1s ease-in-out infinite alternate;
}
.spinning {
  animation: wall-spin 1s linear infinite;
}
.wall-details-enter-active,
.wall-details-leave-active {
  transition:
    opacity 0.14s ease,
    transform 0.14s ease;
}
.wall-details-enter-from,
.wall-details-leave-to {
  opacity: 0;
  transform: translateY(4px);
}
@media (min-width: 1000px) {
  .wall-details:has(.wall-community-details) {
    grid-template-columns: minmax(0, 1.25fr) minmax(0, 1fr);
  }
}
@media (max-width: 550px) {
  .wall-score-card {
    padding: 12px;
  }
  .wall-card-score strong {
    font-size: calc(30px * var(--font-scale, 1));
  }
  .wall-card-meta {
    flex-direction: column;
  }
  .wall-provider {
    font-size: var(--type-caption);
    gap: 5px;
  }
  .wall-provider-mark {
    display: none;
  }
  .wall-card-heading {
    gap: 3px;
    flex-wrap: wrap;
  }
}
@container community-wall (max-width: 735px) {
  .wall-score-grid:has(> :nth-child(4):last-child) > .wall-score-card {
    flex-basis: max(175px, calc((100% - 12px) / 2));
  }
}
@container community-wall (max-width: 922px) {
  .wall-score-grid:has(> :nth-child(5):last-child) > .wall-score-card {
    flex-basis: max(175px, calc((100% - 24px) / 3));
  }
}
@container community-wall (max-width: 1109px) {
  .wall-score-grid:has(> :nth-child(6):last-child) > .wall-score-card {
    flex-basis: max(175px, calc((100% - 24px) / 3));
  }
}
@media (prefers-reduced-motion: reduce) {
  .wall-score-card,
  .wall-refresh,
  .wall-bar,
  .wall-details-enter-active,
  .wall-details-leave-active {
    transition: none;
  }
  .spinning,
  .wall-skeleton > span {
    animation: none;
  }
  .wall-score-card:hover {
    transform: none;
  }
}
@keyframes wall-spin {
  to {
    transform: rotate(360deg);
  }
}
@keyframes wall-pulse {
  to {
    opacity: 0.45;
  }
}
</style>

<style scoped>
.wall--summary {
  align-self: start;
}
.wall--summary :deep(.community-score-summary) {
  padding: 20px;
}
.wall-summary-sources {
  display: grid;
  margin: 0;
  gap: 0;
}
.wall-summary-sources > div {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: baseline;
  gap: 16px;
  padding: 13px 0;
  border-bottom: 1px solid var(--border);
}
.wall-summary-sources dt {
  min-width: 0;
  overflow-wrap: anywhere;
  color: var(--muted);
  font-size: var(--type-label);
}
.wall-summary-sources dd {
  margin: 0;
  color: var(--text);
  font-variant-numeric: tabular-nums;
}
.wall-summary-sources dd span {
  color: var(--subtle);
  font-size: var(--type-caption);
}
.wall-summary-link {
  display: flex;
  justify-content: space-between;
  gap: 12px;
  width: 100%;
  padding: 20px 0 0;
  color: var(--accent-ink, var(--accent));
  font-size: var(--type-label);
  text-align: left;
}
</style>
