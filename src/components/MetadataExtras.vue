<script setup lang="ts">
import { computed } from 'vue';
import type { SourcedField } from '../types/domain';
import { providerLabels } from '../services/metadataPolicy';
import type { MetadataProvider } from '../services/metadataScraper';
const props = defineProps<{ fields: Record<string, SourcedField> }>();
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
    aria-label="更多刮削资料"
  >
    <header class="workspace-card-heading">
      <div>
        <h3>更多作品资料</h3>
        <p>角色、制作人员与游玩信息，按 Mixed 的字段顺序呈现。</p>
      </div>
    </header>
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
  </section>
</template>
<style scoped>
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
</style>
