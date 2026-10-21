<script setup lang="ts">
import { computed } from 'vue';
import {
  weightedCommunityRating,
  type CommunityRating,
} from '../services/communityRatings';
const props = defineProps<{ ratings: readonly CommunityRating[] }>();
const weighted = computed(() => weightedCommunityRating(props.ratings));
const score = computed(() =>
  weighted.value.score == null ? '—' : weighted.value.score.toFixed(2),
);
const percentage = (share: number) =>
  new Intl.NumberFormat('zh-CN', {
    style: 'percent',
    maximumFractionDigits: 1,
  }).format(share);
</script>

<template>
  <section class="community-score-summary" aria-label="NekoBox 综合评分">
    <div class="score-summary-main">
      <div class="score-summary-value">
        <p class="score-summary-label">NekoBox 综合评分</p>
        <div class="score-summary-number">
          <strong>{{ score }}</strong
          ><span>/ 10</span>
        </div>
      </div>
      <div class="score-summary-context">
        <span class="score-summary-badge">人数加权</span>
        <p v-if="weighted.contributions.length">
          <strong>{{ weighted.contributions.length }}</strong> 个社区参与聚合
        </p>
        <p v-else>暂缺可用于加权的评分人数</p>
        <div
          v-if="weighted.contributions.length"
          class="score-summary-marks"
          aria-hidden="true"
        >
          <span
            v-for="item in weighted.contributions"
            :key="item.rating.source"
            :title="item.rating.label"
            >{{ item.rating.mark }}</span
          >
        </div>
      </div>
    </div>
    <div
      v-if="weighted.score != null"
      class="score-summary-meter"
      aria-hidden="true"
    >
      <span :style="{ width: `${weighted.score * 10}%` }"></span>
    </div>
    <details class="score-summary-method">
      <summary>
        <span>{{
          weighted.excludedCount
            ? `另有 ${weighted.excludedCount} 个来源缺少评分人数，未计入`
            : '基于已获取的社区评分'
        }}</span
        ><span class="score-method-toggle"
          >计算方式
          <svg
            viewBox="0 0 16 16"
            width="14"
            height="14"
            fill="none"
            aria-hidden="true"
          >
            <path
              d="m4 6 4 4 4-4"
              stroke="currentColor"
              stroke-width="1.4"
              stroke-linecap="round"
              stroke-linejoin="round"
            /></svg
        ></span>
      </summary>
      <div class="score-method-body">
        <p>
          各站分数先换算为十分制，再按评分人数加权平均。缺少评分或人数的来源不参与，同一原站只计算一次。
        </p>
        <p class="score-method-formula">
          综合评分 = Σ（十分制评分 × 该站评分人数）÷ Σ（参与来源的评分人数）
        </p>
        <dl v-if="weighted.contributions.length" class="score-method-weights">
          <div v-for="item in weighted.contributions" :key="item.rating.source">
            <dt>{{ item.rating.label }}</dt>
            <dd>{{ percentage(item.share) }}</dd>
          </div>
        </dl>
        <p>
          这是 NekoBox
          计算的参考分。各站算法不同、用户可能重合，不代表官方评分或去重后的用户均分。
        </p>
      </div>
    </details>
  </section>
</template>

<style scoped>
.community-score-summary {
  position: relative;
  container: score-summary / inline-size;
  min-width: 0;
  margin-bottom: 20px;
  padding: clamp(20px, 3cqw, 30px);
  border: 1px solid
    color-mix(in srgb, var(--accent-ink, var(--accent)) 24%, var(--border));
  border-radius: var(--radius-lg);
  background: linear-gradient(
    115deg,
    var(--accent-wash),
    color-mix(in srgb, var(--surface-glass) 92%, var(--accent-wash))
  );
}
.score-summary-main {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
  align-items: center;
  gap: 16px;
}
.score-summary-label {
  margin: 0 0 12px;
  color: var(--muted);
  font-size: var(--type-label);
  letter-spacing: 0.015em;
}
.score-summary-number {
  display: flex;
  align-items: baseline;
  gap: 10px;
  font-variant-numeric: tabular-nums;
}
.score-summary-number strong {
  font-size: calc(clamp(36px, 13cqi, 64px) * var(--font-scale, 1));
  line-height: 1;
  letter-spacing: -0.055em;
  font-weight: 600;
  color: var(--accent-ink, var(--accent));
}
.score-summary-number > span {
  color: var(--subtle);
  font-size: var(--type-label);
}
.score-summary-context {
  display: grid;
  justify-items: end;
  min-width: 0;
  max-width: 100%;
  margin-left: auto;
  gap: 10px;
  text-align: right;
}
.score-summary-badge {
  padding: 4px 10px;
  border: 1px solid
    color-mix(in srgb, var(--accent-ink, var(--accent)) 20%, var(--border));
  border-radius: 99px;
  color: var(--accent-ink, var(--accent));
  font-size: var(--type-caption);
}
.score-summary-context p {
  margin: 0;
  color: var(--muted);
  font-size: var(--type-caption);
}
.score-summary-context strong {
  color: var(--text);
  font-weight: 500;
}
.score-summary-value {
  min-width: 0;
}
.score-summary-marks {
  min-width: 0;
  max-width: 100%;
  display: flex;
  flex-wrap: wrap;
  justify-content: end;
  gap: 5px;
}
.score-summary-marks > span {
  flex: 0 0 auto;
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  border: 1px solid var(--border);
  border-radius: 8px;
  color: var(--muted);
  background: var(--surface-glass);
  font-size: 11px;
}
.score-summary-meter {
  height: 4px;
  margin-top: 24px;
  border-radius: 99px;
  overflow: hidden;
  background: var(--border);
}
.score-summary-meter > span {
  display: block;
  height: 100%;
  border-radius: inherit;
  background: linear-gradient(
    90deg,
    color-mix(in srgb, var(--accent-ink, var(--accent)) 45%, transparent),
    var(--accent-ink, var(--accent))
  );
  transition: width 0.25s ease;
}
.score-summary-method {
  margin-top: 15px;
  font-size: var(--type-caption);
  color: var(--subtle);
}
.score-summary-method > summary {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  cursor: pointer;
  list-style: none;
  line-height: 1.7;
}
.score-summary-method > summary::-webkit-details-marker {
  display: none;
}
.score-summary-method > summary:focus-visible {
  outline: 2px solid var(--accent-ink, var(--accent));
  outline-offset: 4px;
  border-radius: 4px;
}
.score-method-toggle {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  gap: 4px;
  color: var(--muted);
}
.score-method-toggle svg {
  transition: transform 0.16s ease;
}
.score-summary-method[open] .score-method-toggle svg {
  transform: rotate(180deg);
}
.score-method-body {
  margin-top: 16px;
  padding-top: 16px;
  border-top: 1px solid var(--border);
  line-height: 1.9;
  overflow-wrap: anywhere;
}
.score-method-body p {
  margin: 0 0 10px;
}
.score-method-body p:last-child {
  margin-bottom: 0;
}
.score-method-formula {
  color: var(--muted);
}
.score-method-weights {
  display: flex;
  flex-wrap: wrap;
  gap: 10px 24px;
  margin: 14px 0;
}
.score-method-weights > div {
  display: flex;
  gap: 10px;
}
.score-method-weights dt {
  color: var(--muted);
}
.score-method-weights dd {
  margin: 0;
  color: var(--text);
  font-variant-numeric: tabular-nums;
}
@container community-wall (max-width: 400px) {
  .score-summary-main {
    gap: 14px;
  }
  .score-summary-number strong {
    font-size: calc(clamp(36px, 13cqi, 54px) * var(--font-scale, 1));
  }
  .score-summary-label {
    font-size: var(--type-caption);
  }
  .score-summary-value {
    min-width: 0;
  }
  .score-summary-marks {
    min-width: 0;
    max-width: 100%;
    gap: 3px;
  }
  .score-summary-marks > span {
    flex: 0 0 auto;
    width: 20px;
    height: 20px;
    font-size: 10px;
  }
  .score-summary-method > summary {
    align-items: start;
  }
}
@container score-summary (max-width: 260px) {
  .score-summary-main {
    grid-template-columns: minmax(0, 1fr);
    gap: 16px;
  }
  .score-summary-context {
    justify-items: start;
    margin-left: 0;
    text-align: left;
  }
  .score-summary-marks {
    justify-content: start;
  }
}
@media (prefers-reduced-motion: reduce) {
  .score-summary-meter > span,
  .score-method-toggle svg {
    transition: none;
  }
}
</style>
