<script setup lang="ts">
import { computed } from 'vue';
const props = defineProps<{
  aspects: { key: string; label: string; score: number | null }[];
}>();
const point = (index: number, radius: number) => {
  const angle = (index * Math.PI) / 4 - Math.PI / 2;
  return [100 + Math.cos(angle) * radius, 100 + Math.sin(angle) * radius];
};
const rings = [0.25, 0.5, 0.75, 1].map((r) =>
  Array.from({ length: 8 }, (_, i) => point(i, 57 * r).join(',')).join(' '),
);
const vertices = computed(() =>
  props.aspects.map((a, i) => ({
    ...a,
    xy: point(i, ((a.score ?? 0) / 10) * 57),
    labelXY: point(i, 83),
  })),
);
const polygon = computed(() =>
  vertices.value.every((a) => a.score != null)
    ? vertices.value.map((a) => a.xy.join(',')).join(' ')
    : '',
);
const segments = computed(() =>
  vertices.value.flatMap((a, i) => {
    const b = vertices.value[(i + 1) % 8];
    return a.score != null && b?.score != null
      ? [{ key: a.key, points: `${a.xy.join(',')} ${b.xy.join(',')}` }]
      : [];
  }),
);
</script>
<template>
  <svg
    class="review-radar"
    viewBox="0 0 200 200"
    role="img"
    :aria-label="`分项评分：${aspects.map((a) => `${a.label}${a.score == null ? '未评分' : `${a.score}分`}`).join('，')}`"
  >
    <polygon
      v-for="(ring, index) in rings"
      :key="index"
      :points="ring"
      class="radar-ring"
    />
    <line
      v-for="(_, index) in 8"
      :key="index"
      x1="100"
      y1="100"
      :x2="point(index, 57)[0]"
      :y2="point(index, 57)[1]"
      class="radar-axis"
    />
    <polygon v-if="polygon" :points="polygon" class="radar-shape" />
    <polyline
      v-for="segment in polygon ? [] : segments"
      :key="segment.key"
      :points="segment.points"
      class="radar-segment"
    />
    <template v-for="aspect in vertices" :key="aspect.key">
      <circle
        v-if="aspect.score != null"
        :cx="aspect.xy[0]"
        :cy="aspect.xy[1]"
        r="2.4"
        class="radar-dot"
      />
      <text
        :x="aspect.labelXY[0]"
        :y="aspect.labelXY[1]"
        text-anchor="middle"
        dominant-baseline="middle"
      >
        {{ aspect.label }}
      </text>
    </template>
  </svg>
</template>
<style scoped>
.review-radar {
  display: block;
  width: 100%;
  height: auto;
  max-width: 200px;
  overflow: visible;
}
.radar-ring {
  fill: none;
  stroke: var(--border-strong);
  stroke-width: 0.7;
}
.radar-axis {
  stroke: var(--border);
  stroke-width: 0.6;
}
.radar-shape {
  fill: var(--accent-wash);
  stroke: var(--accent-ink, var(--accent));
  stroke-width: 1.6;
}
.radar-segment {
  fill: none;
  stroke: var(--accent-ink, var(--accent));
  stroke-width: 1.6;
}
.radar-dot {
  fill: var(--accent-ink, var(--accent));
}
text {
  fill: var(--muted);
  font-family: var(--font-body);
  font-size: 10px;
}
</style>
