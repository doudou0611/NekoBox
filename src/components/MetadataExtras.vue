<script setup lang="ts">
import { computed, ref, useId } from 'vue';
import type { SourcedField } from '../types/domain';
import { providerLabels } from '../services/metadataPolicy';
import type { MetadataProvider } from '../services/metadataScraper';
import PreviewIcon from './preview/PreviewIcon.vue';
const props = defineProps<{ fields: Record<string, SourcedField> }>();
const expanded = ref(false);
const contentId = useId();
const labels: Record<string, string> = {
  engine: '游戏引擎',
  expected_play_time: '预计游玩时长',
  characters: '角色',
  staff: '制作人员',
};
const roles: Record<string, string> = {
  main: '主角',
  primary: '主要角色',
  side: '配角',
  appears: '客串',
  scenario: '剧本',
  chardesign: '角色设计',
  art: '美术',
  music: '音乐',
  songs: '歌曲',
  director: '导演',
  staff: '其他',
};
const entries = computed(() =>
  Object.entries(props.fields).flatMap(([key, field]) => {
    try {
      const raw = JSON.parse(field.value);
      if (typeof raw !== 'string' || !raw.trim()) return [];
      const items =
        key === 'characters' || key === 'staff' ? JSON.parse(raw) : null;
      if (items && !Array.isArray(items)) return [];
      return [
        {
          key,
          label: labels[key],
          provider:
            providerLabels[field.provider as MetadataProvider] ||
            field.provider,
          text: raw,
          items: items as
            { id?: string; name?: string; role?: string }[] | null,
        },
      ];
    } catch {
      return [];
    }
  }),
);
</script>
<template>
  <section
    v-if="entries.length"
    class="workspace-card metadata-extras"
    :class="{ 'is-expanded': expanded }"
    aria-label="更多刮削资料"
  >
    <header class="workspace-card-heading">
      <div>
        <h3>更多作品资料</h3>
        <p>角色、制作人员与游玩信息，按 Mixed 的字段顺序呈现。</p>
      </div>
      <button
        type="button"
        class="metadata-extras-toggle"
        :aria-expanded="expanded"
        :aria-controls="contentId"
        :aria-label="`${expanded ? '收起' : '展开'}更多作品资料`"
        @click="expanded = !expanded"
      >
        {{ expanded ? '收起' : '展开' }}
        <PreviewIcon name="chevron-down" :size="16" />
      </button>
    </header>
    <div
      :id="contentId"
      class="metadata-extras-body"
      :aria-hidden="!expanded"
      :inert="!expanded"
    >
      <div class="metadata-extras-content">
        <article v-for="entry in entries" :key="entry.key" class="extra-group">
          <h4>
            {{ entry.label }}<small>{{ entry.provider }}</small>
          </h4>
          <ul v-if="entry.items" class="extra-people">
            <li
              v-for="(person, index) in entry.items"
              :key="`${person.id}:${index}`"
            >
              <strong>{{ person.name || '未命名' }}</strong
              ><span v-if="person.role">{{
                roles[person.role] || person.role
              }}</span>
            </li>
          </ul>
          <p v-else>{{ entry.text }}</p>
        </article>
      </div>
    </div>
  </section>
</template>
<style scoped>
.metadata-extras {
  gap: 0;
}
.metadata-extras .workspace-card-heading > div {
  flex: 1;
  min-width: 0;
}
.metadata-extras-toggle {
  display: inline-flex;
  align-items: center;
  align-self: center;
  flex-shrink: 0;
  gap: 6px;
  min-height: 36px;
  padding: 6px 12px;
  border: 1px solid var(--border);
  border-radius: var(--radius-pill);
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
  font-size: var(--type-small);
}
.metadata-extras-toggle:hover {
  border-color: var(--border-strong);
  background: var(--surface-hover);
  color: var(--text);
}
.metadata-extras-toggle svg {
  transition: transform var(--layout-duration) var(--ease-standard);
}
.metadata-extras.is-expanded .metadata-extras-toggle svg {
  transform: rotate(180deg);
}
.metadata-extras-body {
  display: grid;
  grid-template-rows: 0fr;
  visibility: hidden;
  opacity: 0;
  transition:
    grid-template-rows var(--layout-duration) var(--ease-standard),
    opacity var(--feedback-duration),
    visibility 0s var(--layout-duration);
}
.metadata-extras.is-expanded .metadata-extras-body {
  grid-template-rows: 1fr;
  visibility: visible;
  opacity: 1;
  transition-delay: 0s;
}
.metadata-extras-content {
  min-height: 0;
  overflow: hidden;
}
.extra-group:first-child {
  padding-top: 22px;
}
.extra-group + .extra-group {
  margin-top: 20px;
  padding-top: 20px;
  border-top: 1px solid var(--border);
}
.extra-group h4 {
  display: flex;
  gap: 12px;
  align-items: center;
  margin: 0 0 12px;
}
.extra-group small {
  color: var(--muted);
  font-weight: 400;
  font-size: var(--type-small);
}
.extra-people {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(160px, 1fr));
  gap: 10px;
  list-style: none;
  padding: 0;
  margin: 0;
}
.extra-people li {
  display: grid;
  gap: 5px;
  padding: 12px 14px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  background: var(--surface-hover);
}
.extra-people strong {
  font-weight: 500;
  overflow-wrap: anywhere;
}
.extra-people span {
  color: var(--muted);
  font-size: var(--type-small);
}
:root[data-motion='reduced'] .metadata-extras-body,
:root[data-motion='reduced'] .metadata-extras-toggle svg {
  transition: none;
}
@media (prefers-reduced-motion: reduce) {
  .metadata-extras-body,
  .metadata-extras-toggle svg {
    transition: none;
  }
}
</style>
