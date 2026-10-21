<script setup lang="ts">
import { computed } from 'vue';
import {
  communityOverview,
  type CommunityRating,
} from '../services/communityRatings';
const props = defineProps<{ ratings: readonly CommunityRating[] }>();
const overview = computed(() => communityOverview(props.ratings));
const score = (value: number) =>
  new Intl.NumberFormat('zh-CN', {
    minimumFractionDigits: 1,
    maximumFractionDigits: 2,
  }).format(value);
const integer = (value: number) => new Intl.NumberFormat('zh-CN').format(value);
</script>

<template>
  <section class="community-overview" aria-label="多站口碑概览">
    <header class="overview-heading">
      <h3>口碑概览</h3>
      <p>各站分数换算为 10 分对照，保留各自的评分算法。</p>
    </header>
    <div class="overview-panels">
      <section class="overview-comparison" aria-label="各站评分对照">
        <div class="overview-range">
          <div>
            <span>{{
              overview.points.length > 1 ? '各站评分区间' : '当前可用评分'
            }}</span>
            <p>{{ overview.points.length }} 个社区已有评分</p>
          </div>
          <strong v-if="overview.range"
            >{{ score(overview.range.low)
            }}<template v-if="overview.range.low !== overview.range.high"
              ><span>—</span>{{ score(overview.range.high) }}</template
            ><small>/ 10</small></strong
          >
          <strong v-else>—</strong>
        </div>
        <div
          v-if="overview.points.length"
          class="overview-score-plot"
          role="img"
          :aria-label="`各站评分换算为十分制：${overview.points.map((p) => `${p.rating.label} ${score(p.score)} 分`).join('，')}`"
        >
          <div
            v-for="point in overview.points"
            :key="point.rating.source"
            class="overview-score-row"
          >
            <span class="overview-source-label">{{ point.rating.label }}</span>
            <div class="overview-score-track">
              <span
                class="overview-score-dot"
                :style="{ left: `${point.score * 10}%` }"
              ></span>
            </div>
            <strong>{{ score(point.score) }}</strong>
          </div>
          <div class="overview-score-axis" aria-hidden="true">
            <span></span>
            <div>
              <span v-for="tick in [0, 2, 4, 6, 8, 10]" :key="tick">{{
                tick
              }}</span>
            </div>
            <span></span>
          </div>
        </div>
        <p v-else class="overview-empty">已有来源暂未提供可对照的评分。</p>
      </section>
      <section class="overview-samples" aria-label="各站评分人数">
        <header>
          <h4>评价规模</h4>
          <span>各站分别统计</span>
        </header>
        <div v-if="overview.samples.length" class="overview-sample-list">
          <div
            v-for="rating in overview.samples"
            :key="rating.source"
            class="overview-sample-row"
          >
            <div>
              <span class="overview-source-label">{{ rating.label }}</span
              ><span
                ><strong>{{ integer(rating.voteCount!) }}</strong> 人评分</span
              >
            </div>
            <div class="overview-sample-track">
              <span
                :style="{
                  width: `${(rating.voteCount! / overview.maxVotes) * 100}%`,
                }"
              ></span>
            </div>
          </div>
        </div>
        <p v-else class="overview-empty">这些来源暂未提供评分人数。</p>
        <p class="overview-sample-note">
          <template v-if="overview.unknownSamples"
            >另有 {{ overview.unknownSamples }} 个社区未提供人数。</template
          >跨站用户可能重合，人数不相加。
        </p>
      </section>
    </div>
  </section>
</template>

<style scoped>
.community-overview {
  margin-top: 24px;
  padding-top: 22px;
  border-top: 1px solid var(--border);
}
.overview-heading {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px 20px;
  flex-wrap: wrap;
  margin-bottom: 20px;
}
.overview-heading h3 {
  margin: 0;
  color: var(--text);
  font-size: var(--type-label);
  font-weight: 600;
}
.overview-heading p,
.overview-empty,
.overview-sample-note {
  margin: 0;
  color: var(--subtle);
  font-size: var(--type-caption);
  line-height: 1.7;
}
.overview-panels {
  display: grid;
  grid-template-columns: minmax(0, 1.35fr) minmax(0, 1fr);
  gap: 28px;
}
.overview-comparison,
.overview-samples {
  min-width: 0;
}
.overview-range {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 16px;
  margin-bottom: 24px;
}
.overview-range > div > span {
  color: var(--muted);
  font-size: var(--type-label);
}
.overview-range p {
  margin: 5px 0 0;
  color: var(--subtle);
  font-size: var(--type-caption);
}
.overview-range > strong {
  display: flex;
  align-items: baseline;
  gap: 10px;
  color: var(--text);
  font-size: calc(28px * var(--font-scale, 1));
  font-weight: 550;
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
  letter-spacing: -0.035em;
}
.overview-range > strong > span {
  color: var(--subtle);
  font-size: 0.65em;
  font-weight: 400;
}
.overview-range small {
  color: var(--subtle);
  font-size: var(--type-caption);
  font-weight: 400;
  letter-spacing: 0;
}
.overview-score-plot {
  display: grid;
  gap: 15px;
}
.overview-score-row,
.overview-score-axis {
  display: grid;
  grid-template-columns: 94px minmax(0, 1fr) 40px;
  align-items: center;
  gap: 14px;
}
.overview-source-label {
  color: var(--muted);
  font-size: var(--type-caption);
  overflow-wrap: anywhere;
}
.overview-score-row > strong {
  color: var(--text);
  font-size: var(--type-label);
  font-weight: 500;
  font-variant-numeric: tabular-nums;
  text-align: right;
}
.overview-score-track {
  position: relative;
  height: 5px;
  margin: 0 5px;
  border-radius: 99px;
  background: var(--border);
}
.overview-score-dot {
  position: absolute;
  top: 50%;
  width: 9px;
  height: 9px;
  border: 2px solid var(--surface);
  border-radius: 50%;
  background: var(--accent-ink, var(--accent));
  box-shadow: 0 0 0 1px var(--accent-ink, var(--accent));
  transform: translate(-50%, -50%);
}
.overview-score-axis > div {
  display: flex;
  justify-content: space-between;
  color: var(--subtle);
  font-size: 10px;
  font-variant-numeric: tabular-nums;
}
.overview-samples {
  padding-left: 28px;
  border-left: 1px solid var(--border);
}
.overview-samples > header {
  display: flex;
  justify-content: space-between;
  align-items: baseline;
  flex-wrap: wrap;
  gap: 8px;
  margin-bottom: 20px;
}
.overview-samples h4 {
  margin: 0;
  color: var(--muted);
  font-size: var(--type-label);
  font-weight: 500;
}
.overview-samples > header > span {
  color: var(--subtle);
  font-size: var(--type-caption);
}
.overview-sample-list {
  display: grid;
  gap: 14px;
}
.overview-sample-row > div:first-child {
  display: flex;
  justify-content: space-between;
  gap: 14px;
  margin-bottom: 7px;
}
.overview-sample-row > div:first-child > span:last-child {
  color: var(--subtle);
  font-size: var(--type-caption);
  white-space: nowrap;
}
.overview-sample-row strong {
  color: var(--text);
  font-weight: 500;
  font-variant-numeric: tabular-nums;
}
.overview-sample-track {
  height: 3px;
  overflow: hidden;
  border-radius: 99px;
  background: var(--border);
}
.overview-sample-track > span {
  display: block;
  height: 100%;
  border-radius: inherit;
  background: color-mix(
    in srgb,
    var(--accent-ink, var(--accent)) 45%,
    transparent
  );
}
.overview-sample-note {
  margin-top: 16px;
}
@container community-wall (max-width: 700px) {
  .overview-panels {
    grid-template-columns: minmax(0, 1fr);
    gap: 22px;
  }
  .overview-samples {
    padding: 20px 0 0;
    border-left: 0;
    border-top: 1px solid var(--border);
  }
}
@container community-wall (max-width: 400px) {
  .overview-range {
    flex-wrap: wrap;
  }
  .overview-score-row,
  .overview-score-axis {
    grid-template-columns: 78px minmax(0, 1fr) 34px;
    gap: 10px;
  }
}
</style>
