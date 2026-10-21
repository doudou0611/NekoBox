<script setup lang="ts">
import { computed } from 'vue';
import type { ExternalSource, GameDetail } from '../types/domain';
import {
  mergedMetadataSources,
  type LandscapeArtwork,
} from '../services/metadataContributions';
const props = defineProps<{
  game?: Partial<GameDetail>;
  links?: ExternalSource[];
  opening?: string;
  artwork?: LandscapeArtwork | null;
}>();
const emit = defineEmits<{ open: [source: ExternalSource] }>();
const sources = computed(() =>
  mergedMetadataSources(props.game, props.links, props.artwork),
);
</script>

<template>
  <TransitionGroup
    v-if="sources.length"
    name="source-card"
    tag="div"
    class="workspace-source-grid"
  >
    <article
      v-for="item in sources"
      :key="`${item.provider}:${item.remote}`"
      class="workspace-source source-row"
      :aria-label="`${item.label} ${item.fields.length ? '已获取资料' : '已绑定来源'}`"
    >
      <span class="source-badge">{{ item.provider.toUpperCase() }}</span>
      <div class="source-contribution">
        <div class="source-identity">
          <strong>{{ item.links[0]?.label || item.label }}</strong>
          <code v-if="item.remote">ID · {{ item.remote }}</code>
          <small v-if="item.fetched"
            >更新于 {{ new Date(item.fetched).toLocaleString() }}</small
          >
        </div>
        <div v-if="item.fields.length" class="source-field-summary">
          <ul class="source-fields" :aria-label="`${item.label} 已获取字段`">
            <li
              v-for="field in item.fields"
              :key="field.key"
              class="source-field"
              :class="{ 'is-adopted': field.adopted }"
              :aria-label="
                field.adopted ? `${field.label}，已采用` : field.label
              "
            >
              {{ field.label }}
            </li>
          </ul>
        </div>
        <small v-else class="source-no-fields">{{
          item.links.length
            ? '已绑定作品页面，尚未获取资料。'
            : '已识别来源，暂无可用资料项。'
        }}</small>
      </div>
      <div v-if="item.links.length" class="source-links">
        <button
          v-for="link in item.links"
          :key="link.url"
          type="button"
          class="quiet-button"
          :aria-label="`打开${link.label}`"
          :title="link.url"
          :disabled="opening === link.url"
          @click="emit('open', link)"
        >
          {{
            opening === link.url
              ? '打开中…'
              : item.links.length === 1
                ? '打开'
                : link.label
          }}
        </button>
      </div>
    </article>
  </TransitionGroup>
  <p v-else class="workspace-empty">
    尚未绑定来源。完成资料匹配或添加商品链接后，会在这里显示作品页面与来源资料。
  </p>
</template>

<style scoped>
.workspace-source-grid {
  grid-template-columns: minmax(0, 1fr);
  gap: 10px;
}
.source-row {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: center;
  gap: 14px;
  padding: 16px 18px;
}
.source-badge {
  align-self: start;
  margin-top: 2px;
  padding: 5px 9px;
  border-radius: var(--radius-pill);
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
  font: var(--type-caption) var(--font-mono);
  letter-spacing: 0.06em;
}
.source-contribution {
  min-width: 0;
}
.source-identity {
  display: flex;
  align-items: baseline;
  flex-wrap: wrap;
  gap: 5px 14px;
}
.source-identity strong {
  overflow-wrap: anywhere;
}
.source-field-summary {
  margin-top: 2px;
}
.source-fields {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  padding: 0;
  margin: 0;
  list-style: none;
}
.source-field {
  display: inline-flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 5px;
  max-width: 100%;
  padding: 5px 8px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  background: var(--surface);
  color: var(--muted);
  font-size: var(--type-caption);
  line-height: 1.5;
  overflow-wrap: anywhere;
}
.source-field.is-adopted {
  border-color: color-mix(in srgb, var(--accent) 25%, var(--border));
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
}
.source-no-fields {
  margin-top: 2px;
}
.source-row .source-links {
  display: flex;
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: 6px;
}
.source-links button {
  white-space: nowrap;
}
@media (max-width: 640px) {
  .source-row {
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 10px;
    padding: 14px;
  }
  .source-badge {
    justify-self: start;
  }
  .source-contribution {
    grid-column: 1 / -1;
    grid-row: 2;
  }
  .source-links {
    grid-column: 2;
    grid-row: 1;
  }
}
.source-card-enter-active,
.source-card-move {
  transition:
    opacity var(--feedback-duration) var(--ease-standard),
    transform var(--feedback-duration) var(--ease-standard);
}
.source-card-enter-from {
  opacity: 0;
  transform: translateY(6px);
}
@media (prefers-reduced-motion: reduce) {
  .source-card-enter-active,
  .source-card-move {
    transition: none;
  }
}
:global(:root[data-motion='reduced'] .source-card-enter-active),
:global(:root[data-motion='reduced'] .source-card-move) {
  transition: none;
}
</style>
