<script setup lang="ts">
import { ref, watch } from 'vue';
import { api, desktop, errorText, loadDetail, notify } from '../stores/library';
import type { ExternalSource, GameDetail } from '../types/domain';
import MetadataSourceCards from './MetadataSourceCards.vue';
import type { LandscapeArtwork } from '../services/metadataContributions';
const props = defineProps<{
  gameId: string;
  game?: Partial<GameDetail>;
  locked?: boolean;
}>();
const items = ref<ExternalSource[]>([]);
const artwork = ref<LandscapeArtwork | null>(null);
const error = ref('');
const busy = ref(false);
const value = ref('');
const opening = ref('');
let generation = 0;
async function bind() {
  if (props.locked || busy.value) return;
  const gameId = props.gameId;
  const submitted = value.value;
  const owner = ++generation;
  busy.value = true;
  error.value = '';
  try {
    const result = await api('bind_external_source', {
      game_id: gameId,
      install_id: null,
      provider: 'dlsite',
      value: submitted,
    });
    if (owner !== generation || gameId !== props.gameId) return;
    items.value = result;
    await loadDetail(gameId);
    if (gameId === props.gameId)
      notify(submitted.trim() ? '官方来源已绑定。' : '手动来源绑定已清除。');
  } catch (e) {
    if (owner === generation) error.value = errorText(e);
  } finally {
    if (owner === generation) busy.value = false;
  }
}
async function open(item: ExternalSource) {
  const gameId = props.gameId;
  opening.value = item.url;
  error.value = '';
  try {
    await api('open_external_source', { game_id: gameId, url: item.url });
  } catch (e) {
    if (gameId === props.gameId) error.value = errorText(e);
  } finally {
    if (opening.value === item.url) opening.value = '';
  }
}
async function refresh(includeDetail = false) {
  if (!desktop) return;
  const gameId = props.gameId;
  const owner = ++generation;
  busy.value = true;
  error.value = '';
  try {
    const [result, background] = await Promise.all([
      api('list_external_sources', { game_id: gameId }),
      api('get_showroom_art', { game_id: gameId, cache_only: true }).catch(
        () => ({ image: null }),
      ),
      ...(includeDetail ? [loadDetail(gameId)] : []),
    ]);
    if (owner === generation && gameId === props.gameId) {
      items.value = result;
      artwork.value = background.image;
    }
  } catch (e) {
    if (owner === generation) error.value = errorText(e);
  } finally {
    if (owner === generation) busy.value = false;
  }
}
watch(
  [
    () => props.gameId,
    () => props.game?.cover_url,
    () =>
      [
        ...new Set(
          (props.game?.metadata ?? []).map(
            (field) =>
              `${field.provider}:${field.remote_id ?? ''}:${field.fetched_at ?? ''}`,
          ),
        ),
      ]
        .sort()
        .join('|'),
  ],
  (current, previous) => {
    items.value = [];
    artwork.value = null;
    if (current[0] !== previous?.[0]) {
      value.value = '';
      opening.value = '';
    }
    void refresh();
  },
  { immediate: true },
);
</script>
<template>
  <section class="sources-panel">
    <header class="personal-heading">
      <slot name="heading"><h3>数据来源与链接</h3></slot>
      <button
        v-if="desktop"
        type="button"
        class="quiet-button"
        :disabled="busy"
        @click="refresh(true)"
      >
        {{ busy ? '刷新中…' : '刷新' }}
      </button>
    </header>
    <p v-if="error" class="personal-error" role="alert">{{ error }}</p>
    <MetadataSourceCards
      :game="game"
      :links="items"
      :artwork="artwork"
      :opening="opening"
      @open="open"
    />
    <details v-if="desktop" class="source-binding">
      <summary>手动绑定 DLsite 商品链接</summary>
      <form class="binding-form" @submit.prevent="bind">
        <label
          >DLsite 商品链接<input
            v-model="value"
            placeholder="https://www.dlsite.com/.../product_id/RJ….html"
            maxlength="2048"
            :disabled="locked || busy"
        /></label>
        <button class="secondary-button" :disabled="busy || locked">
          保存绑定
        </button>
        <small class="muted"
          >留空保存会清除该手动绑定。链接在系统浏览器中打开。</small
        >
      </form>
    </details>
  </section>
</template>
<style scoped>
.binding-form {
  display: grid;
  gap: 12px;
  padding-top: 14px;
}
.binding-form label {
  display: grid;
  gap: 8px;
  min-width: 0;
  color: var(--muted);
  font-size: var(--type-caption);
}
.binding-form input {
  width: 100%;
  min-width: 0;
  padding: 10px 12px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  background: var(--surface);
  color: var(--text);
}
.binding-form button {
  justify-self: start;
}
.source-binding {
  padding-top: 14px;
  border-top: 1px solid var(--border);
}
.source-binding summary {
  cursor: pointer;
  color: var(--muted);
  font-size: var(--type-caption);
}
.sources-panel {
  display: grid;
  gap: 16px;
}
.personal-heading {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
}
.personal-heading h3 {
  margin: 4px 0 0;
}
.personal-heading > button {
  flex-shrink: 0;
}
.personal-error {
  color: var(--danger);
}
</style>
