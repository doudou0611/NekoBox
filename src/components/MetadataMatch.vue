<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue';
import MetadataFieldPlan from './MetadataFieldPlan.vue';
import {
  metadataFields,
  effectiveOrder,
  providerLabels,
  normalizeBackgroundArt,
  type MetadataField,
} from '../services/metadataPolicy';
import { loadMetadataSources, metadataConfig } from '../stores/metadataSources';
import { api, desktop, errorText, loadDetail, notify } from '../stores/library';
import type { MetadataCandidate } from '../types/domain';
import { type MetadataProvider } from '../services/metadataScraper';
import PreviewCover from './preview/PreviewCover.vue';
const props = defineProps<{
  gameId: string;
  title: string;
  metadataStatus?: string;
  locked?: boolean;
  compact?: boolean;
}>();
const query = ref(props.title);
const dialog = ref<HTMLDialogElement>();
const localOrders = ref<Partial<Record<MetadataField, MetadataProvider[]>>>({});
const preset = ref('mixed');
const backgroundArt = ref(normalizeBackgroundArt());
// Remount the field plan on every open so expansion and grouping state from a
// previous scrape never leaks into the next dialog.
const planKey = ref(0);
const selectedOrders = computed(() =>
  Object.fromEntries(
    Object.entries(localOrders.value).filter(([, order]) => order.length),
  ),
);
const selectedCount = computed(() => Object.keys(selectedOrders.value).length);
function changeOrder(field: MetadataField, order: MetadataProvider[]) {
  invalidateSearch();
  candidates.value = [];
  searched.value = false;
  localOrders.value[field] = order;
  preset.value = 'custom';
}
function toggleField(field: MetadataField, selected: boolean) {
  const config = metadataConfig();
  changeOrder(
    field,
    selected
      ? effectiveOrder(config, field).length
        ? effectiveOrder(config, field)
        : ['hikarinagi']
      : [],
  );
}
function applyPreset(value: string) {
  invalidateSearch();
  candidates.value = [];
  searched.value = false;
  preset.value = value;
  const config = metadataConfig();
  localOrders.value = Object.fromEntries(
    metadataFields.map((f) => [
      f.key,
      value === 'mixed'
        ? effectiveOrder(config, f.key)
        : [value as MetadataProvider],
    ]),
  );
}

const candidates = ref<MetadataCandidate[]>([]);
const busy = ref(false);
const error = ref('');
const confirming = ref('');
const message = ref('');
const warning = ref('');
const searched = ref(false);
let searchVersion = 0;
let disposed = false;
let searchController: AbortController | null = null;
let opener: HTMLElement | null = null;
function invalidateSearch() {
  searchVersion += 1;
  searchController?.abort();
  searchController = null;
  busy.value = false;
}
function close() {
  // A native dialog's close event is queued. Invalidate before closing so a
  // response resolving in the same turn cannot populate a reopened picker.
  invalidateSearch();
  dialog.value?.close();
  if (opener?.isConnected) opener.focus({ preventScroll: true });
}
function closed() {
  if (!dialog.value?.open) invalidateSearch();
}
async function openSearch() {
  if (props.locked || !query.value.trim() || confirming.value) return;
  invalidateSearch();
  const version = searchVersion;
  opener =
    document.activeElement instanceof HTMLElement
      ? document.activeElement
      : null;
  try {
    await loadMetadataSources();
  } catch (cause) {
    error.value = errorText(cause);
    return;
  }
  if (disposed || version !== searchVersion) return;
  backgroundArt.value = normalizeBackgroundArt(metadataConfig().background_art);
  applyPreset('mixed');
  planKey.value += 1;
  candidates.value = [];
  error.value = '';
  warning.value = '';
  searched.value = false;
  const openedVersion = searchVersion;
  await nextTick();
  if (disposed || openedVersion !== searchVersion) return;
  dialog.value?.showModal();
  dialog.value
    ?.querySelector<HTMLSelectElement>('[data-mixed-preset]')
    ?.focus();
}
async function search() {
  if (
    !desktop ||
    !selectedCount.value ||
    !query.value.trim() ||
    props.locked ||
    confirming.value
  )
    return;
  invalidateSearch();
  const controller = new AbortController();
  searchController = controller;

  busy.value = true;
  error.value = '';
  warning.value = '';
  searched.value = false;
  candidates.value = [];
  const version = ++searchVersion;
  const gameId = props.gameId;
  try {
    const found = await api(
      'search_metadata_selection',
      {
        query: query.value.trim(),
        field_orders: selectedOrders.value,
      },
      { signal: controller.signal },
    );
    if (
      version === searchVersion &&
      gameId === props.gameId &&
      dialog.value?.open
    ) {
      candidates.value = Array.isArray(found) ? found : found.candidates;
      warning.value = Array.isArray(found) ? '' : found.warnings.join('；');
      searched.value = true;
    }
  } catch (cause) {
    if (version === searchVersion) error.value = errorText(cause);
  } finally {
    if (version === searchVersion) {
      busy.value = false;
      searchController = null;
    }
  }
}
async function confirm(candidate: MetadataCandidate) {
  if (props.locked || confirming.value) return;
  confirming.value = `${candidate.provider}:${candidate.remote_id}`;
  error.value = '';
  const gameId = props.gameId;
  try {
    const match = await api('confirm_metadata_selection', {
      game_id: gameId,
      background_art: backgroundArt.value,
      title_hint: candidate.title,
      provider: candidate.provider,
      remote_id: candidate.remote_id,
      field_orders: selectedOrders.value,
    });
    if (disposed || gameId !== props.gameId) return;
    await loadDetail(gameId);
    if (disposed || gameId !== props.gameId) return;
    message.value = match.cover_message ?? '';
    warning.value = match.supplementation_message ?? '';
    notify(`已通过 Mixed 更新资料：${candidate.title}。`);
    close();
  } catch (cause) {
    if (!disposed && gameId === props.gameId) error.value = errorText(cause);
  } finally {
    confirming.value = '';
  }
}
watch(
  () => props.locked,
  (locked) => {
    if (locked) close();
  },
);
watch(
  () => props.gameId,
  () => {
    close();
    query.value = props.title;
    candidates.value = [];
    message.value = '';
    warning.value = '';
    error.value = '';
  },
);
watch(
  () => props.title,
  (title) => {
    if (!query.value.trim()) query.value = title;
  },
);
onBeforeUnmount(() => {
  disposed = true;
  invalidateSearch();
  dialog.value?.close();
});
</script>
<template>
  <section
    class="metadata-match"
    :class="{ compact }"
    aria-labelledby="metadata-match-title"
  >
    <div v-if="!compact" class="metadata-match-heading">
      <div>
        <p class="eyebrow">METADATA</p>
        <h3 id="metadata-match-title">资料与作品封面</h3>
      </div>
      <span class="metadata-source">{{
        props.metadataStatus === 'synced' ? '已绑定来源资料' : '选择资料来源'
      }}</span>
    </div>
    <div class="metadata-search">
      <input
        v-model="query"
        maxlength="200"
        aria-label="资料搜索关键词"
        placeholder="输入作品名"
        :disabled="props.locked || !!confirming"
        @keydown.enter.prevent="openSearch"
      /><button
        class="secondary-button"
        :disabled="props.locked || !!confirming || !query.trim()"
        @click="openSearch"
      >
        {{ compact ? '重新刮削 · Mixed' : 'Mixed · 选择资料与封面' }}
      </button>
    </div>
    <p class="metadata-disclosure">
      Mixed
      按资料项获取内容。本次可单独调整来源顺序，或统一使用一个来源；仅发送作品名。
    </p>
    <p v-if="error && !dialog?.open" role="alert" class="metadata-error">
      {{ error }}
    </p>
    <p v-if="message" role="status" class="metadata-disclosure">
      {{ message }}
    </p>
    <p v-if="warning && !dialog?.open" role="status" class="metadata-error">
      {{ warning }}
    </p>
    <Teleport to="body"
      ><dialog
        ref="dialog"
        class="ui-dialog metadata-picker"
        aria-label="Mixed 混合刮削"
        @close="closed"
        @cancel.prevent="!confirming && close()"
      >
        <header>
          <div>
            <p class="eyebrow">MIXED SCRAPER</p>
            <h2>本次刮削，自由搭配</h2>
          </div>
          <button
            class="quiet-button"
            aria-label="关闭资料搜索"
            :disabled="props.locked || !!confirming"
            @click="close"
          >
            关闭
          </button>
        </header>
        <p class="metadata-disclosure">
          初始顺序来自设置。这里的修改仅用于本次刮削，不影响全局；取消勾选的资料项保持现有内容。
        </p>
        <div class="mixed-task-toolbar">
          <label
            >快速配置<select
              data-mixed-preset
              :value="preset"
              :disabled="!!confirming"
              @change="applyPreset(($event.target as HTMLSelectElement).value)"
            >
              <option value="mixed">沿用设置的顺序</option>
              <option value="custom" disabled>本次自定义顺序</option>
              <option
                v-for="(label, source) in providerLabels"
                :key="source"
                :value="source"
              >
                全部使用 {{ label }}
              </option>
            </select></label
          ><span class="mixed-selected">{{ selectedCount }} 项资料</span>
        </div>
        <MetadataFieldPlan
          :key="planKey"
          :orders="localOrders"
          :background-policy="backgroundArt"
          :fallback="[]"
          :disabled="!!confirming"
          selective
          @change-background="backgroundArt = $event"
          @change="changeOrder"
          @toggle="toggleField"
        />
        <form class="metadata-search" @submit.prevent="search()">
          <input
            v-model="query"
            aria-label="弹窗资料搜索关键词"
            maxlength="200"
            :disabled="!!confirming"
          /><button
            class="secondary-button"
            :disabled="
              !desktop || !selectedCount || !query.trim() || !!confirming
            "
          >
            {{ busy ? '重新搜索' : '搜索候选作品' }}
          </button>
        </form>
        <p v-if="!desktop" class="metadata-disclosure">
          浏览器中可预览本次方案；获取真实资料请使用桌面软件。
        </p>
        <p v-if="!searched && !busy" class="metadata-disclosure">
          确认顺序后搜索，选择同一作品开始刮削。
        </p>
        <p v-if="busy" role="status">正在按本次 Mixed 方案搜索…</p>
        <p v-if="error" class="metadata-error" role="alert">{{ error }}</p>
        <p v-if="warning" class="metadata-error" role="status">{{ warning }}</p>
        <p v-if="searched && !candidates.length">
          本次来源没有找到候选作品，可以调整顺序或关键词。
        </p>
        <ul class="metadata-candidates">
          <li
            v-for="candidate in candidates"
            :key="`${candidate.provider}:${candidate.remote_id}`"
          >
            <PreviewCover
              class="candidate-cover"
              :cover_url="candidate.cover_url || ''"
              :title="candidate.title"
            />
            <div class="candidate-copy">
              <strong>{{ candidate.title }}</strong
              ><small v-if="candidate.subtitle">{{ candidate.subtitle }}</small
              ><small
                >{{
                  providerLabels[candidate.provider as MetadataProvider] ||
                  candidate.provider
                }}
                · {{ candidate.remote_id }} · 匹配度
                {{ Math.round(candidate.confidence * 100) }}%</small
              >
            </div>
            <button
              class="quiet-button"
              :disabled="props.locked || !!confirming || busy"
              @click="confirm(candidate)"
            >
              {{
                confirming === `${candidate.provider}:${candidate.remote_id}`
                  ? '获取资料中…'
                  : '开始 Mixed 刮削'
              }}
            </button>
          </li>
        </ul>
      </dialog></Teleport
    >
  </section>
</template>
<style scoped>
.metadata-match {
  margin-top: var(--space-24);
  padding-top: var(--space-20);
  border-top: 1px solid var(--border);
}
.metadata-match.compact {
  margin: 0;
  padding: 0;
  border: 0;
}
.metadata-match-heading,
.metadata-search,
.metadata-picker header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-12);
}
.metadata-match-heading h3 {
  margin: 4px 0 0;
  font-size: calc(17px * var(--font-scale, 1));
}
.metadata-source,
.metadata-disclosure,
small {
  color: var(--muted);
  font-size: var(--type-small);
  line-height: 1.6;
}
.metadata-search {
  margin-top: var(--space-16);
}
.metadata-search input {
  min-width: 0;
  flex: 1;
  padding: 10px 12px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  background: var(--surface-hover);
  color: var(--text);
}
.metadata-picker {
  margin: auto;
  width: min(850px, calc(100vw - 40px));
  overflow: auto;
  background: var(--surface);
  color: var(--text);
}
.metadata-picker h2 {
  margin: 0;
}
.metadata-picker .quiet-button {
  padding-inline: var(--space-16);
}
.metadata-provider {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  width: min(100%, 360px);
  gap: 4px;
  margin-block: 16px;
  padding: 4px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  background: var(--surface-glass);
}
.metadata-provider .quiet-button {
  min-width: 0;
  min-height: 40px;
  padding: 8px 12px;
  border-radius: calc(var(--radius-control) - 4px);
  line-height: 1.4;
  transition:
    background var(--feedback-duration) var(--ease-standard),
    color var(--feedback-duration) var(--ease-standard);
}
.metadata-provider .active {
  color: var(--accent-ink, var(--accent));
  background: var(--surface-hover);
}
.metadata-candidates {
  display: grid;
  gap: 12px;
  list-style: none;
  padding: 0;
  margin-block: 0;
}
.metadata-candidates li {
  display: flex;
  align-items: center;
  gap: 16px;
  padding: 12px;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
}
.candidate-cover {
  flex: 0 0 72px;
  width: 72px;
  height: 100px;
  border-radius: 8px;
  overflow: hidden;
}
.candidate-copy {
  display: grid;
  gap: 5px;
  flex: 1;
  min-width: 0;
  overflow-wrap: anywhere;
}
.metadata-error {
  color: var(--danger);
}
@media (prefers-reduced-motion: reduce) {
  .metadata-provider .quiet-button {
    transition: none;
  }
}
:root[data-motion='reduced'] .metadata-provider .quiet-button {
  transition: none;
}
@media (max-width: 640px) {
  .metadata-picker {
    padding: 18px;
  }
  .metadata-candidates li {
    gap: 10px;
    flex-wrap: wrap;
  }
  .metadata-candidates li > button {
    margin-left: auto;
  }
  .metadata-match-heading {
    align-items: flex-start;
  }
}
</style>

<style scoped>
.mixed-task-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  padding: 16px;
  margin: 16px 0;
  background: color-mix(in srgb, var(--accent) 5%, var(--surface));
  border: 1px solid color-mix(in srgb, var(--accent) 20%, var(--border));
  border-radius: var(--radius-sm);
}
.mixed-task-toolbar label {
  display: flex;
  align-items: center;
  gap: 14px;
  color: var(--muted);
  font-size: var(--type-small);
}
.mixed-task-toolbar select {
  max-width: 100%;
  color: var(--text);
  background: var(--surface);
  padding: 9px 12px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
}
.mixed-selected {
  color: var(--accent-ink, var(--accent));
  font-size: var(--type-small);
  white-space: nowrap;
}
.metadata-picker {
  max-height: calc(100dvh - 48px);
}
@media (max-width: 640px) {
  .mixed-task-toolbar {
    align-items: flex-start;
  }
  .mixed-task-toolbar label {
    display: grid;
  }
}
</style>
