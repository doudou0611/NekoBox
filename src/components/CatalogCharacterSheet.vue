<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue';
import { api, errorText } from '../stores/library';
import { characterSheet } from '../services/catalogDetails';
const props = defineProps<{ gameId: string; characterId: string }>();
const value = ref<Record<string, unknown>>({});
const loading = ref(false),
  error = ref(''),
  message = ref(''),
  missingMedia = ref(0);
let version = 0;
async function load(refresh = false) {
  const token = ++version;
  loading.value = true;
  error.value = '';
  try {
    const result = await api('get_catalog_character', {
      game_id: props.gameId,
      character_id: props.characterId,
      refresh,
    });
    if (token === version) {
      value.value = result.character;
      message.value = result.message || '';
      missingMedia.value = result.media_summary?.missing ?? 0;
    }
  } catch (cause) {
    if (token === version) error.value = errorText(cause);
  } finally {
    if (token === version) loading.value = false;
  }
}
watch(
  () => [props.gameId, props.characterId],
  () => {
    value.value = {};
    message.value = '';
    missingMedia.value = 0;
    void load();
  },
  { immediate: true },
);
onUnmounted(() => version++);
const sheet = computed(() => characterSheet(value.value));
</script>
<template>
  <section
    class="character-sheet"
    :aria-busy="loading"
    aria-label="完整人物档案"
  >
    <header>
      <h3>人物档案</h3>
      <button class="quiet-button" :disabled="loading" @click="load(true)">
        {{ loading ? '读取中…' : '刷新资料' }}
      </button>
    </header>
    <p
      v-if="loading && !Object.keys(value).length"
      class="sheet-note"
      role="status"
    >
      正在翻开人物档案…
    </p>
    <dl v-if="sheet.facts.length" class="character-facts">
      <div v-for="fact in sheet.facts" :key="fact.label">
        <dt>{{ fact.label }}</dt>
        <dd>{{ fact.value }}</dd>
      </div>
    </dl>
    <div v-if="sheet.aliases.length" class="sheet-aliases">
      <small>其他名字</small>
      <p>{{ sheet.aliases.join(' / ') }}</p>
    </div>
    <div v-if="sheet.introduction" class="character-biography">
      <h4>人物介绍</h4>
      <p>{{ sheet.introduction }}</p>
    </div>
    <p v-else-if="!loading && !error" class="sheet-note">
      来源暂未提供人物介绍。
    </p>
    <div v-if="sheet.traits.length" class="character-traits">
      <h4>角色特征</h4>
      <ul>
        <li v-for="trait in sheet.traits" :key="trait">{{ trait }}</li>
      </ul>
    </div>
    <p v-if="error" class="sheet-note sheet-error" role="alert">
      {{ error }}<button @click="load()">重试</button>
    </p>
    <p v-if="message" class="sheet-note" role="status">{{ message }}</p>
    <p v-if="missingMedia" class="sheet-note" role="status">
      {{ missingMedia }} 张人物图片尚未下载。
    </p>
  </section>
</template>
<style scoped>
.character-sheet {
  min-width: 0;
  color: var(--text);
}
.character-sheet header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  margin-bottom: 20px;
}
h3,
h4 {
  margin: 0;
  font-size: var(--type-label);
  font-weight: 600;
}
.character-facts {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 12px;
  margin: 0 0 24px;
}
.character-facts > div {
  padding: 14px 16px;
  border: 1px solid var(--border);
  border-radius: 12px;
  background: var(--surface-hover);
}
dt,
.sheet-aliases small {
  font-size: var(--type-caption);
  color: var(--subtle);
}
dd {
  margin: 7px 0 0;
  font-size: var(--type-label);
  font-variant-numeric: tabular-nums;
}
.sheet-aliases {
  margin-bottom: 24px;
}
.sheet-aliases p {
  margin: 8px 0 0;
  color: var(--muted);
  font-size: var(--type-label);
  line-height: 1.8;
  overflow-wrap: anywhere;
}
.character-biography p {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  font-size: var(--type-label);
  line-height: 2;
  color: var(--muted);
  margin: 14px 0 24px;
}
.character-traits ul {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  padding: 0;
  margin: 14px 0 0;
  list-style: none;
}
.character-traits li {
  padding: 6px 10px;
  border-radius: 9px;
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
  font-size: var(--type-caption);
}
.sheet-note {
  color: var(--muted);
  font-size: var(--type-label);
  line-height: 1.9;
}
.sheet-note button {
  margin-left: 10px;
  text-decoration: underline;
  color: var(--accent-ink, var(--accent));
}
.sheet-error {
  color: var(--danger);
}
</style>
