<script setup lang="ts">
import { computed, ref } from 'vue';
import { providerLabels } from '../services/metadataPolicy';
import type { MetadataProvider } from '../services/metadataScraper';
const props = defineProps<{
  order: MetadataProvider[];
  available: MetadataProvider[];
  enabled?: MetadataProvider[];
  disabled?: boolean;
  label: string;
}>();
const emit = defineEmits<{ change: [MetadataProvider[]] }>();
const dragging = ref<MetadataProvider | null>(null);
const target = ref<MetadataProvider | null>(null);
const remaining = computed(() =>
  props.available.filter((p) => !props.order.includes(p)),
);
function reorder(source: MetadataProvider, index: number) {
  if (props.disabled) return;
  const order = props.order.filter((p) => p !== source);
  order.splice(index, 0, source);
  emit('change', order);
}
function move(event: PointerEvent) {
  if (!dragging.value) return;
  const row = document
    .elementFromPoint(event.clientX, event.clientY)
    ?.closest<HTMLElement>('[data-order-provider]');
  if (
    row &&
    row.closest('.source-order-editor') ===
      (event.currentTarget as HTMLElement).closest('.source-order-editor')
  )
    target.value = row.dataset.orderProvider as MetadataProvider;
}
function finish(event: PointerEvent) {
  if (dragging.value && target.value)
    reorder(dragging.value, props.order.indexOf(target.value));
  const handle = event.currentTarget as HTMLElement;
  if (handle.hasPointerCapture(event.pointerId))
    handle.releasePointerCapture(event.pointerId);
  dragging.value = null;
  target.value = null;
}
function start(event: PointerEvent, source: MetadataProvider) {
  if (props.disabled || event.button !== 0) return;
  event.preventDefault();
  dragging.value = source;
  target.value = source;
  (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
}
</script>
<template>
  <div class="source-order-editor">
    <TransitionGroup
      name="source-flow"
      tag="ol"
      class="source-chain"
      :aria-label="`${label}来源顺序`"
    >
      <li
        v-for="(source, index) in order"
        :key="source"
        :data-order-provider="source"
        :class="{
          dragging: dragging === source,
          target: target === source,
          dormant: enabled && !enabled.includes(source),
        }"
      >
        <button
          type="button"
          class="chain-handle"
          :aria-label="`拖动 ${providerLabels[source]} 排序`"
          :disabled="disabled"
          @pointerdown="start($event, source)"
          @pointermove="move"
          @pointerup="finish"
          @pointercancel="
            dragging = null;
            target = null;
          "
          @lostpointercapture="
            dragging = null;
            target = null;
          "
        >
          ⠿
        </button>
        <span class="chain-rank">{{ index + 1 }}</span
        ><span class="chain-label"
          >{{ providerLabels[source]
          }}<small v-if="enabled && !enabled.includes(source)"
            >未启用</small
          ></span
        >
        <div class="chain-actions">
          <button
            type="button"
            :aria-label="`${label}：${providerLabels[source]} 上移`"
            :disabled="disabled || index === 0"
            @click="reorder(source, index - 1)"
          >
            ←
          </button>
          <button
            type="button"
            :aria-label="`${label}：${providerLabels[source]} 下移`"
            :disabled="disabled || index === order.length - 1"
            @click="reorder(source, index + 1)"
          >
            →
          </button>
          <button
            type="button"
            :aria-label="`${label}：移除 ${providerLabels[source]}`"
            :disabled="disabled"
            @click="
              emit(
                'change',
                order.filter((p) => p !== source),
              )
            "
          >
            ×
          </button>
        </div>
      </li>
    </TransitionGroup>
    <div
      v-if="remaining.length"
      class="chain-available"
      :aria-label="`${label}可添加来源`"
    >
      <span>添加备选</span
      ><button
        v-for="source in remaining"
        :key="source"
        type="button"
        :disabled="disabled"
        @click="emit('change', [...order, source])"
      >
        ＋ {{ providerLabels[source] }}
      </button>
    </div>
  </div>
</template>
<style scoped>
.source-chain {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  list-style: none;
  padding: 0;
  margin: 0;
}
.source-chain li {
  display: flex;
  gap: 8px;
  align-items: center;
  padding: 8px 10px 8px 5px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  background: var(--surface-hover);
  transition:
    border-color var(--feedback-duration) var(--ease-standard),
    box-shadow var(--feedback-duration) var(--ease-standard);
}
.source-chain li:first-child {
  border-color: color-mix(in srgb, var(--accent) 42%, var(--border));
  background: color-mix(in srgb, var(--accent) 8%, var(--surface));
}
.chain-rank {
  color: var(--accent-ink, var(--accent));
  font-size: var(--type-small);
  font-variant-numeric: tabular-nums;
}
.chain-label {
  display: grid;
  gap: 2px;
  font-size: var(--type-small);
}
.chain-label small {
  color: var(--muted);
  font-size: 10px;
}
.chain-handle {
  touch-action: none;
  cursor: grab;
}
.chain-handle,
.chain-actions button {
  border: 0;
  background: transparent;
  color: var(--muted);
  min-width: 24px;
  min-height: 28px;
  padding: 2px;
  border-radius: 6px;
}
.chain-actions {
  display: flex;
  gap: 2px;
}
.chain-actions button:hover:not(:disabled) {
  background: var(--surface);
  color: var(--accent-ink, var(--accent));
}
.chain-actions button:disabled {
  opacity: 0.35;
}
.chain-available {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  margin-top: 12px;
  color: var(--muted);
  font-size: var(--type-small);
}
.chain-available button {
  border: 1px dashed var(--border-strong);
  border-radius: 20px;
  padding: 5px 10px;
  background: transparent;
  color: var(--muted);
}
.source-chain li.target {
  border-color: var(--accent);
  box-shadow: 0 0 0 2px color-mix(in srgb, var(--accent) 15%, transparent);
}
.source-chain li.dragging {
  opacity: 0.6;
}
.source-chain li.dormant {
  opacity: 0.6;
}
.source-flow-move,
.source-flow-enter-active,
.source-flow-leave-active {
  transition:
    transform 260ms var(--ease-standard),
    opacity 180ms var(--ease-standard);
}
.source-flow-enter-from,
.source-flow-leave-to {
  opacity: 0;
  transform: translateY(6px);
}
@media (prefers-reduced-motion: reduce) {
  .source-chain li,
  .source-flow-move,
  .source-flow-enter-active,
  .source-flow-leave-active {
    transition: none;
  }
}
:root[data-motion='reduced'] .source-chain li,
:root[data-motion='reduced'] .source-flow-move,
:root[data-motion='reduced'] .source-flow-enter-active,
:root[data-motion='reduced'] .source-flow-leave-active {
  transition: none;
}
</style>
