<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from 'vue';
import PreviewIcon from './preview/PreviewIcon.vue';
import PreviewCover from './preview/PreviewCover.vue';
import MetadataFieldPlan from './MetadataFieldPlan.vue';
import BackgroundArtField from './BackgroundArtField.vue';
import {
  metadataRefresh as refresh,
  refreshIsActive,
  prepareMetadataRefresh,
  startMetadataRefresh,
  cancelMetadataRefresh,
  pollMetadataRefresh,
} from '../stores/metadataRefresh';
import { metadataConfig } from '../stores/metadataSources';
import {
  fieldProviders,
  normalizeBackgroundArt,
  metadataFields,
  providerLabels,
  type MetadataConfig,
  type MetadataField,
} from '../services/metadataPolicy';
import {
  metadataProviders,
  type MetadataProvider,
} from '../services/metadataScraper';
import type { MetadataRefreshItem } from '../types/backup';

const dialog = ref<HTMLDialogElement>();
const closing = ref(false);
const config = ref<MetadataConfig>(metadataConfig());
const selected = ref<string[]>([]);
const filter = ref('all');
const query = ref('');
const page = ref(1);
const active = computed(() => refreshIsActive());
const setup = computed(() => refresh.view === 'setup');
const state = computed(() => (setup.value ? refresh.plan : refresh.state));
const rows = computed(() => state.value?.items ?? []);
const chosen = computed(() =>
  rows.value.filter((row) => selected.value.includes(row.game_id)),
);
const readyCount = computed(
  () => chosen.value.filter((row) => row.status === 'queued').length,
);
const filtered = computed(() =>
  rows.value.filter(
    (row) =>
      (filter.value === 'all' ||
        (filter.value === 'pending'
          ? ['queued', 'running'].includes(row.status)
          : row.status === filter.value)) &&
      (!query.value.trim() ||
        row.title
          .toLocaleLowerCase()
          .includes(query.value.trim().toLocaleLowerCase())),
  ),
);
const pages = computed(() =>
  Math.max(1, Math.ceil(filtered.value.length / 30)),
);
const visible = computed(() =>
  filtered.value.slice((page.value - 1) * 30, page.value * 30),
);
const percent = computed(() =>
  state.value?.total
    ? Math.round((state.value.processed / state.value.total) * 100)
    : 0,
);
const pending = computed(
  () =>
    rows.value.filter((row) => ['queued', 'running'].includes(row.status))
      .length,
);
const failedIds = computed(() =>
  rows.value.filter((row) => row.status === 'failed').map((row) => row.game_id),
);
const cancelledIds = computed(() =>
  rows.value
    .filter((row) => row.status === 'cancelled')
    .map((row) => row.game_id),
);
const sourceOrder = computed(() =>
  config.value.sources
    .filter((source) => source.enabled)
    .map((source) => source.provider),
);
const selectedAll = computed(
  () => rows.value.length > 0 && selected.value.length === rows.value.length,
);
const title = computed(() =>
  setup.value
    ? '更新游戏库'
    : active.value
      ? '让收藏焕然一新'
      : refresh.state?.status === 'cancelled'
        ? '更新已停止'
        : '本轮更新已完成',
);
const labels: Record<MetadataRefreshItem['status'], string> = {
  queued: '等待更新',
  running: '正在更新',
  succeeded: '已更新',
  skipped: '已跳过',
  failed: '更新失败',
  cancelled: '未更新',
};
function label(provider: string) {
  return provider === 'steam'
    ? 'Steam'
    : (providerLabels[provider as MetadataProvider] ?? provider);
}
function changeField(field: MetadataField, order: MetadataProvider[]) {
  // Materialize legacy fallback before enabling a previously unused provider.
  for (const item of metadataFields)
    config.value.field_orders[item.key] ??= sourceOrder.value.filter(
      (provider) => fieldProviders[item.key].includes(provider),
    );
  config.value.field_orders[field] = [...order];
  for (const source of config.value.sources)
    source.enabled = Object.values(config.value.field_orders).some((order) =>
      order?.includes(source.provider),
    );
}
function toggleField(field: MetadataField, enabled: boolean) {
  changeField(
    field,
    enabled
      ? (sourceOrder.value.length
          ? sourceOrder.value
          : [...metadataProviders]
        ).filter((provider) => fieldProviders[field].includes(provider))
      : [],
  );
}
function start() {
  const snapshot = structuredClone(
    JSON.parse(JSON.stringify(config.value)),
  ) as MetadataConfig;
  if (snapshot.scraper !== 'mixed') {
    snapshot.sources.forEach(
      (source) => (source.enabled = source.provider === snapshot.scraper),
    );
    snapshot.field_orders = {};
  }
  void startMetadataRefresh(snapshot, [...selected.value]);
}
function retry(ids: string[]) {
  if (state.value?.config)
    void startMetadataRefresh(
      JSON.parse(JSON.stringify(state.value.config)),
      ids,
    );
}
function toggleAll() {
  selected.value = selectedAll.value
    ? []
    : rows.value.map((row) => row.game_id);
}
function close() {
  refresh.open = false;
}
let closeTimer: ReturnType<typeof setTimeout> | undefined;
let opener: HTMLElement | null = null;
watch(
  () => refresh.open,
  async (open) => {
    clearTimeout(closeTimer);
    if (open) {
      closing.value = false;
      opener =
        document.activeElement instanceof HTMLElement
          ? document.activeElement
          : null;
      await nextTick();
      if (refresh.open && !dialog.value?.open) dialog.value?.showModal();
    } else if (dialog.value?.open) {
      closing.value = true;
      closeTimer = setTimeout(
        () => {
          dialog.value?.close();
          closing.value = false;
          if (opener?.isConnected) opener.focus({ preventScroll: true });
        },
        matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : 220,
      );
    }
  },
);
watch(
  () => refresh.plan,
  (plan) => {
    if (!plan) return;
    config.value = JSON.parse(JSON.stringify(plan.config ?? metadataConfig()));
    for (const field of metadataFields)
      config.value.field_orders[field.key] ??= sourceOrder.value.filter(
        (provider) => fieldProviders[field.key].includes(provider),
      );
    selected.value = plan.items.map((row) => row.game_id);
    filter.value = 'all';
    query.value = '';
    page.value = 1;
  },
);
watch([filter, query, () => refresh.view], () => {
  page.value = 1;
});
watch(
  () => refresh.state?.task_id,
  () => {
    filter.value = 'all';
    query.value = '';
    page.value = 1;
  },
);
watch(pages, (value) => {
  if (page.value > value) page.value = value;
});
onUnmounted(() => {
  clearTimeout(closeTimer);
  dialog.value?.close();
});
</script>

<template>
  <Teleport to="body">
    <dialog
      ref="dialog"
      class="refresh-workspace"
      :class="{ closing }"
      aria-labelledby="refresh-title"
      @cancel.prevent.stop="close"
      @close="refresh.open = false"
    >
      <header class="refresh-heading">
        <div>
          <p class="eyebrow">A LITTLE CARE FOR YOUR COLLECTION</p>
          <h2 id="refresh-title">{{ title }}</h2>
          <p>让每一个故事，都有完整的模样。</p>
        </div>
        <button
          type="button"
          class="refresh-dismiss"
          :aria-label="active ? '收起更新总览，继续后台运行' : '关闭更新总览'"
          @click="close"
        >
          <PreviewIcon :name="active ? 'minimize' : 'close'" :size="20" />
        </button>
      </header>
      <div class="refresh-scroll">
        <section
          class="refresh-summary"
          :class="{ live: active && !setup }"
          aria-label="更新进度"
        >
          <div class="refresh-summary-top">
            <div class="refresh-summary-title">
              <span
                class="refresh-orbit"
                :class="{ spinning: active && !setup }"
                ><PreviewIcon name="shuffle" :size="24"
              /></span>
              <div>
                <strong>{{
                  setup
                    ? '为这次更新，选择合适的方式'
                    : active
                      ? (refresh.state?.current ?? '正在准备更新')
                      : `已更新 ${state?.succeeded ?? 0} 部作品`
                }}</strong
                ><span>{{
                  setup
                    ? '本轮配置独立生效，保留你的全局刮削偏好。'
                    : refresh.state?.status === 'cancelling'
                      ? '正在停止，请等待当前请求退出…'
                      : active
                        ? '可随时收起，从任务中心查看进度。'
                        : '已完成的更新已保存，个人记录与手工资料保留。'
                }}</span>
              </div>
            </div>
            <div class="refresh-summary-number">
              <strong>{{ setup ? rows.length : percent }}</strong
              ><span>{{ setup ? '部作品' : '%' }}</span>
            </div>
          </div>
          <template v-if="!setup">
            <div
              class="refresh-track"
              role="progressbar"
              aria-label="游戏库更新进度"
              :aria-valuenow="state?.processed ?? 0"
              :aria-valuemin="0"
              :aria-valuemax="state?.total || 1"
            >
              <span :style="{ width: `${percent}%` }" />
            </div>
            <div class="refresh-stats">
              <span
                >已处理 <b>{{ state?.processed ?? 0 }}</b> /
                {{ state?.total ?? 0 }}</span
              ><span class="success"
                >更新 <b>{{ state?.succeeded ?? 0 }}</b></span
              ><span
                >跳过 <b>{{ state?.skipped ?? 0 }}</b></span
              ><span :class="{ danger: !!state?.failed }"
                >失败 <b>{{ state?.failed ?? 0 }}</b></span
              ><span v-if="active"
                >待处理 <b>{{ pending }}</b></span
              >
            </div>
          </template>
          <div v-else class="refresh-scope">
            <span
              >已选择 <b>{{ selected.length }}</b> 部 · 可更新
              <b>{{ readyCount }}</b> 部</span
            ><small>已锁定或未绑定来源的作品会跳过</small>
          </div>
        </section>

        <section v-if="setup" class="refresh-policy" aria-label="本轮刮削策略">
          <div class="refresh-policy-heading">
            <div>
              <h3>本轮刮削策略</h3>
              <p>Mixed 按字段取用资料，单源仅从所选来源更新作品资料。</p>
            </div>
            <label class="refresh-select"
              ><span class="sr-only">刮削来源</span
              ><select
                v-model="config.scraper"
                :disabled="refresh.submitting || refresh.preparing"
              >
                <option value="mixed">Mixed · 自定义混合源</option>
                <option
                  v-for="provider in metadataProviders"
                  :key="provider"
                  :value="provider"
                >
                  {{ providerLabels[provider] }} · 单源
                </option>
              </select></label
            >
          </div>
          <Transition name="refresh-policy-swap" mode="out-in">
            <div
              v-if="config.scraper === 'mixed'"
              key="mixed"
              class="refresh-mixed"
            >
              <details class="refresh-plan-details" open>
                <summary>
                  <span>按字段设置来源顺序</span
                  ><PreviewIcon name="chevron-down" :size="16" />
                </summary>
                <div class="refresh-plan-content">
                  <p class="refresh-help">
                    展开字段调整本次来源顺序；取消勾选或清空某项会保留现有资料。
                  </p>
                  <MetadataFieldPlan
                    :orders="config.field_orders"
                    :background-policy="
                      normalizeBackgroundArt(config.background_art)
                    "
                    :fallback="sourceOrder"
                    :disabled="refresh.submitting || refresh.preparing"
                    selective
                    @change-background="config.background_art = $event"
                    @change="changeField"
                    @toggle="toggleField"
                  />
                </div>
              </details>
            </div>
            <p v-else key="single" class="refresh-single">
              <PreviewIcon name="info" :size="16" />使用
              {{ providerLabels[config.scraper] }}
              更新；缺少关联时仅向该来源查找唯一的同名作品，无法确认则保留原资料。
            </p>
          </Transition>
          <BackgroundArtField
            v-if="config.scraper !== 'mixed'"
            :policy="normalizeBackgroundArt(config.background_art)"
            :disabled="refresh.submitting || refresh.preparing"
            @change="config.background_art = $event"
          />
        </section>
        <div v-else-if="state?.config" class="refresh-policy-receipt">
          <PreviewIcon name="shuffle" :size="16" /><span
            >本轮使用
            {{
              state.config.scraper === 'mixed'
                ? 'Mixed · 自定义混合源'
                : providerLabels[state.config.scraper]
            }}</span
          ><span>{{
            state.config.background_art?.cache_on_scrape
              ? '含横版背景缓存'
              : '不预取横版背景'
          }}</span>
        </div>

        <section class="refresh-results" aria-label="作品更新总览">
          <div class="refresh-list-toolbar">
            <div class="refresh-filters" aria-label="筛选更新结果">
              <button
                v-for="item in [
                  { value: 'all', label: '全部作品' },
                  ...(setup
                    ? []
                    : [
                        { value: 'pending', label: '进行中' },
                        { value: 'succeeded', label: '已更新' },
                        { value: 'failed', label: '失败' },
                      ]),
                  { value: 'skipped', label: '已跳过' },
                ]"
                :key="item.value"
                type="button"
                :aria-pressed="filter === item.value"
                @click="filter = item.value"
              >
                {{ item.label }}
              </button>
            </div>
            <label class="refresh-search"
              ><PreviewIcon name="search" :size="16" /><input
                v-model="query"
                placeholder="查找作品"
                aria-label="查找更新作品"
            /></label>
          </div>
          <div v-if="setup && rows.length" class="refresh-selection">
            <label
              ><input
                type="checkbox"
                :checked="selectedAll"
                :indeterminate="selected.length > 0 && !selectedAll"
                :disabled="refresh.submitting || refresh.preparing"
                @change="toggleAll"
              />全选作品</label
            ><span>仅更新已选 {{ selected.length }} 部</span>
          </div>
          <div v-if="refresh.preparing" class="refresh-empty" role="status">
            <span class="refresh-loading" /><strong>正在整理你的游戏库…</strong>
          </div>
          <div v-else-if="!visible.length" class="refresh-empty">
            <PreviewIcon name="games" :size="30" /><strong>{{
              rows.length ? '这里暂时没有作品' : '还没有可更新的作品'
            }}</strong
            ><span>{{
              rows.length
                ? '试试其他筛选条件。'
                : '添加游戏并确认来源后，即可在这里统一更新。'
            }}</span>
          </div>
          <div v-else class="refresh-list">
            <article
              v-for="(row, index) in visible"
              :key="`${state?.task_id || 'plan'}:${row.game_id}`"
              class="refresh-row"
              :data-status="row.status"
              :style="{ '--row-delay': `${Math.min(index, 7) * 28}ms` }"
              :aria-busy="row.status === 'running'"
            >
              <input
                v-if="setup"
                v-model="selected"
                type="checkbox"
                :value="row.game_id"
                :disabled="refresh.submitting || refresh.preparing"
                :aria-label="`选择更新 ${row.title}`"
              />
              <PreviewCover
                class="refresh-cover"
                :cover_url="row.cover_url ?? ''"
                :title="row.title"
              />
              <div class="refresh-row-copy">
                <strong :title="row.title">{{ row.title }}</strong
                ><small>{{
                  row.sources.length
                    ? row.sources.map(label).join(' · ')
                    : '尚无作品关联'
                }}</small>
                <p :class="{ danger: row.status === 'failed' }">
                  {{ row.message }}
                </p>
                <details v-if="row.messages.length" class="refresh-row-details">
                  <summary>来源执行详情 · {{ row.messages.length }}</summary>
                  <p v-for="(message, i) in row.messages" :key="i">
                    {{ message }}
                  </p>
                </details>
              </div>
              <span class="refresh-row-status"
                ><span
                  v-if="row.status === 'running'"
                  class="refresh-loading"
                /><PreviewIcon
                  v-else-if="row.status === 'succeeded'"
                  name="check"
                  :size="16"
                />{{ labels[row.status] }}</span
              >
            </article>
          </div>
          <nav
            v-if="pages > 1"
            class="refresh-pagination"
            aria-label="更新作品分页"
          >
            <button class="quiet-button" :disabled="page === 1" @click="page--">
              上一页</button
            ><span>{{ page }} / {{ pages }} · {{ filtered.length }} 部</span
            ><button
              class="quiet-button"
              :disabled="page === pages"
              @click="page++"
            >
              下一页
            </button>
          </nav>
        </section>
      </div>
      <footer class="refresh-footer">
        <p v-if="refresh.error" class="refresh-error" role="alert">
          {{ refresh.error }}
          <button
            class="quiet-button"
            @click="setup ? prepareMetadataRefresh() : pollMetadataRefresh()"
          >
            重新读取
          </button>
        </p>
        <div class="refresh-footer-inner">
          <p>
            <PreviewIcon name="info" :size="15" />{{
              active
                ? '关闭窗口仍会继续执行，退出软件会中断任务。'
                : setup
                  ? '手工资料、分组、收藏与游玩记录均会保留。'
                  : '未完成或失败的作品可继续处理。'
            }}
          </p>
          <div class="refresh-actions">
            <template v-if="setup"
              ><button type="button" class="secondary-button" @click="close">
                稍后再说</button
              ><button
                type="button"
                class="primary-button"
                :disabled="
                  refresh.preparing ||
                  refresh.submitting ||
                  !readyCount ||
                  (config.scraper === 'mixed' && !sourceOrder.length)
                "
                @click="start"
              >
                {{
                  refresh.submitting
                    ? '正在启动…'
                    : `开始更新 ${selected.length} 部`
                }}<PreviewIcon name="arrow" :size="16" /></button
            ></template>
            <template v-else-if="active"
              ><button
                type="button"
                class="quiet-button"
                :disabled="refresh.state?.status === 'cancelling'"
                @click="cancelMetadataRefresh"
              >
                {{
                  refresh.state?.status === 'cancelling'
                    ? '正在停止…'
                    : '停止更新'
                }}</button
              ><button type="button" class="primary-button" @click="close">
                后台运行<PreviewIcon name="arrow" :size="16" /></button
            ></template>
            <template v-else
              ><button
                class="secondary-button"
                :disabled="refresh.submitting || refresh.preparing"
                @click="prepareMetadataRefresh"
              >
                新建更新</button
              ><button
                v-if="failedIds.length || cancelledIds.length"
                class="primary-button"
                :disabled="refresh.submitting || refresh.preparing"
                @click="retry([...failedIds, ...cancelledIds])"
              >
                {{
                  refresh.submitting
                    ? '正在启动…'
                    : failedIds.length
                      ? `重试 ${failedIds.length + cancelledIds.length} 部`
                      : `继续 ${cancelledIds.length} 部`
                }}</button
              ><button v-else class="primary-button" @click="close">
                完成<PreviewIcon name="check" :size="16" /></button
            ></template>
          </div>
        </div>
      </footer>
    </dialog>
  </Teleport>
</template>

<style scoped>
.refresh-workspace {
  width: min(1080px, calc(100vw - 64px));
  max-width: none;
  max-height: min(940px, calc(100dvh - 56px));
  padding: 0;
  margin: auto;
  overflow: hidden;
  border: 1px solid var(--border-strong);
  border-radius: 28px;
  color: var(--text);
  background: var(--surface);
  box-shadow: 0 40px 140px rgb(0 0 0 / 35%);
}
.refresh-workspace[open] {
  display: flex;
  flex-direction: column;
  animation: refresh-arrive 420ms cubic-bezier(0.16, 1, 0.3, 1) both;
}
.refresh-workspace::backdrop {
  background: rgb(5 8 18 / 50%);
  backdrop-filter: blur(12px);
  animation: refresh-scrim 320ms ease both;
}
.refresh-workspace.closing {
  animation: refresh-depart 220ms ease both;
}
.refresh-workspace.closing::backdrop {
  animation: refresh-scrim 220ms ease reverse both;
}
.refresh-heading {
  padding: 30px 34px 24px;
  display: flex;
  justify-content: space-between;
  gap: 20px;
  background: radial-gradient(
    ellipse at 70% 0%,
    var(--accent-wash),
    transparent 72%
  );
  flex-shrink: 0;
}
.refresh-heading .eyebrow {
  color: var(--subtle);
  font-size: 9px;
  letter-spacing: 0.2em;
  margin: 0 0 8px;
}
.refresh-heading h2 {
  font-family: var(--font-display);
  font-size: 28px;
  font-weight: 750;
  letter-spacing: -0.035em;
  margin: 0;
}
.refresh-heading p:last-child {
  color: var(--muted);
  font-size: 13px;
  margin: 8px 0 0;
}
.refresh-dismiss {
  display: grid;
  place-items: center;
  align-self: flex-start;
  width: 38px;
  height: 38px;
  color: var(--muted);
  background: var(--surface-hover);
  border: 1px solid var(--border);
  border-radius: 12px;
  cursor: pointer;
  transition:
    color 180ms,
    transform 180ms,
    background 180ms;
}
.refresh-dismiss:hover {
  color: var(--text);
  transform: translateY(-2px);
  background: var(--accent-wash);
}
.refresh-scroll {
  overflow: auto;
  min-height: 0;
  overscroll-behavior: contain;
  scrollbar-gutter: stable;
  padding: 0 28px 20px 34px;
}
.refresh-summary {
  border: 1px solid var(--border);
  border-radius: 20px;
  padding: 22px 24px 18px;
  background:
    linear-gradient(115deg, var(--accent-wash), transparent 80%),
    var(--surface-hover);
}
.refresh-summary-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 20px;
}
.refresh-summary-title {
  display: flex;
  align-items: center;
  gap: 15px;
  min-width: 0;
}
.refresh-summary-title > div {
  min-width: 0;
}
.refresh-summary-title strong {
  display: block;
  font-size: 16px;
  line-height: 1.5;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.refresh-summary-title div > span {
  display: block;
  font-size: 12px;
  color: var(--muted);
  margin-top: 4px;
}
.refresh-orbit {
  display: grid;
  place-items: center;
  color: var(--accent);
  width: 45px;
  height: 45px;
  flex-shrink: 0;
  border: 1px solid color-mix(in srgb, var(--accent) 20%, transparent);
  border-radius: 15px;
  background: var(--accent-wash);
}
.refresh-orbit.spinning svg {
  animation: refresh-spin 4s linear infinite;
}
.refresh-summary-number {
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}
.refresh-summary-number strong {
  font-size: 36px;
  line-height: 1;
  font-weight: 650;
  letter-spacing: -0.05em;
  color: var(--accent);
}
.refresh-summary-number span {
  font-size: 12px;
  color: var(--muted);
  margin-left: 6px;
}
.refresh-track {
  height: 5px;
  overflow: hidden;
  border-radius: 6px;
  background: color-mix(in srgb, var(--muted) 16%, transparent);
  margin: 20px 0 13px;
}
.refresh-track > span {
  display: block;
  height: 100%;
  border-radius: inherit;
  background: var(--accent);
  transition: width 650ms cubic-bezier(0.2, 0.8, 0.2, 1);
  position: relative;
}
.live .refresh-track > span::after {
  content: '';
  position: absolute;
  inset: 0;
  background: linear-gradient(
    90deg,
    transparent,
    rgb(255 255 255 / 38%),
    transparent
  );
  animation: refresh-shimmer 2.4s ease-in-out infinite;
}
.refresh-stats,
.refresh-scope {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 12px 24px;
  color: var(--muted);
  font-size: 12px;
  font-variant-numeric: tabular-nums;
}
.refresh-stats b,
.refresh-scope b {
  color: var(--text);
  font-weight: 600;
}
.refresh-scope {
  border-top: 1px solid var(--border);
  padding-top: 14px;
  margin-top: 18px;
  justify-content: space-between;
}
.refresh-scope small {
  font-size: 11px;
}
.success {
  color: var(--success);
}
.danger {
  color: var(--danger);
}
.refresh-policy {
  padding: 24px 0 20px;
}
.refresh-policy-heading {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 18px;
}
.refresh-policy-heading h3 {
  font-size: 14px;
  font-weight: 650;
  margin: 0;
}
.refresh-policy-heading p,
.refresh-help {
  font-size: 12px;
  line-height: 1.7;
  color: var(--muted);
  margin: 6px 0 0;
}
.refresh-select select {
  font: inherit;
  font-size: 12px;
  min-width: 215px;
  padding: 11px 12px;
  border: 1px solid var(--border-strong);
  border-radius: 12px;
  background: var(--surface-hover);
  color: var(--text);
}
.refresh-plan-details {
  border: 1px solid var(--border);
  border-radius: 14px;
  margin-top: 16px;
  background: color-mix(in srgb, var(--surface-hover) 50%, transparent);
}
.refresh-plan-details > summary {
  cursor: pointer;
  padding: 15px 16px;
  display: flex;
  gap: 20px;
  align-items: center;
  justify-content: space-between;
  font-size: 12px;
  list-style: none;
}
.refresh-plan-details > summary::-webkit-details-marker {
  display: none;
}
.refresh-chain-preview {
  display: flex;
  align-items: center;
  gap: 10px;
  color: var(--muted);
  font-size: 11px;
}
.refresh-chain-preview svg {
  transition: transform 240ms;
}
.refresh-plan-details[open] .refresh-chain-preview svg {
  transform: rotate(180deg);
}
.refresh-plan-content {
  padding: 0 16px 16px;
  animation: refresh-content 300ms ease both;
}
.refresh-plan-content :deep(.field-plan) {
  margin-top: 20px;
}
.refresh-help {
  margin: 0 0 14px;
}
.refresh-single {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  color: var(--muted);
  font-size: 12px;
  line-height: 1.8;
  padding: 15px 16px;
  background: var(--accent-wash);
  border-radius: 12px;
  margin: 16px 0 0;
}
.refresh-single svg {
  flex-shrink: 0;
  margin-top: 3px;
  color: var(--accent);
}
.refresh-policy > .background-art-field {
  margin-top: 16px;
}
.refresh-cache {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  font-size: 12px;
  margin-top: 16px;
  cursor: pointer;
}
.refresh-cache small {
  color: var(--subtle);
  font-size: 11px;
  margin-left: 4px;
}
.refresh-policy-receipt {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
  padding: 18px 0;
  color: var(--muted);
  font-size: 12px;
}
.refresh-policy-receipt > span:last-child {
  margin-left: auto;
  color: var(--subtle);
  font-size: 11px;
}
.refresh-list-toolbar {
  display: flex;
  gap: 12px;
  align-items: center;
  justify-content: space-between;
  padding: 4px 0 16px;
}
.refresh-filters {
  display: flex;
  gap: 4px;
  flex-wrap: wrap;
}
.refresh-filters button {
  border: 0;
  border-radius: 9px;
  padding: 8px 11px;
  cursor: pointer;
  background: transparent;
  color: var(--muted);
  font-size: 12px;
  transition:
    color 200ms,
    background 200ms;
}
.refresh-filters button[aria-pressed='true'] {
  color: var(--accent);
  background: var(--accent-wash);
}
.refresh-search {
  display: flex;
  align-items: center;
  gap: 7px;
  color: var(--subtle);
  border: 1px solid var(--border);
  border-radius: 10px;
  padding: 8px 11px;
  max-width: 180px;
}
.refresh-search input {
  width: 100%;
  border: 0;
  outline: none;
  background: transparent;
  color: var(--text);
  font-size: 12px;
}
.refresh-search:focus-within {
  border-color: var(--accent);
}
.refresh-selection {
  display: flex;
  justify-content: space-between;
  gap: 10px;
  color: var(--subtle);
  font-size: 11px;
  margin-bottom: 10px;
  padding: 0 8px;
}
.refresh-selection label {
  display: flex;
  align-items: center;
  gap: 8px;
  cursor: pointer;
}
.refresh-list {
  display: grid;
  gap: 8px;
}
.refresh-row {
  display: flex;
  align-items: center;
  gap: 15px;
  min-width: 0;
  padding: 12px 16px;
  border: 1px solid var(--border);
  border-radius: 15px;
  background: color-mix(in srgb, var(--surface-hover) 48%, transparent);
  transition:
    border-color 350ms,
    background 350ms;
  animation: refresh-content 350ms var(--row-delay, 0ms) ease both;
}
.refresh-row[data-status='running'] {
  border-color: color-mix(in srgb, var(--accent) 48%, transparent);
  background: var(--accent-wash);
}
.refresh-cover {
  width: 42px;
  height: 57px;
  border-radius: 7px;
  overflow: hidden;
  flex: 0 0 auto;
}
.refresh-row-copy {
  flex: 1;
  min-width: 0;
}
.refresh-row-copy > strong {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 13px;
  font-weight: 600;
}
.refresh-row-copy small {
  color: var(--subtle);
  font-size: 10px;
}
.refresh-row-copy p {
  font-size: 11px;
  line-height: 1.6;
  margin: 3px 0 0;
  color: var(--muted);
  overflow-wrap: anywhere;
}
.refresh-row-copy p.danger {
  color: var(--danger);
}
.refresh-row-status {
  display: flex;
  gap: 6px;
  align-items: center;
  font-size: 11px;
  color: var(--subtle);
  white-space: nowrap;
}
.refresh-row[data-status='succeeded'] .refresh-row-status {
  color: var(--success);
}
.refresh-row[data-status='running'] .refresh-row-status {
  color: var(--accent);
}
.refresh-row[data-status='failed'] .refresh-row-status {
  color: var(--danger);
}
.refresh-row-details {
  margin-top: 7px;
  font-size: 11px;
  color: var(--muted);
}
.refresh-row-details summary {
  cursor: pointer;
  color: var(--accent);
}
.refresh-loading {
  display: inline-block;
  width: 13px;
  height: 13px;
  border: 1.5px solid var(--border-strong);
  border-top-color: var(--accent);
  border-radius: 50%;
  animation: refresh-spin 1s linear infinite;
  flex-shrink: 0;
}
.refresh-empty {
  display: grid;
  place-items: center;
  gap: 12px;
  min-height: 180px;
  color: var(--subtle);
  font-size: 12px;
}
.refresh-empty strong {
  color: var(--muted);
  font-weight: 500;
}
.refresh-pagination {
  display: flex;
  justify-content: center;
  align-items: center;
  gap: 14px;
  font-size: 11px;
  color: var(--muted);
  padding-top: 18px;
}
.refresh-footer {
  flex-shrink: 0;
  padding: 18px 34px;
  border-top: 1px solid var(--border);
  background: var(--surface);
}
.refresh-footer-inner {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 15px;
}
.refresh-footer-inner > p {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 11px;
  color: var(--subtle);
  margin: 0;
}
.refresh-footer-inner > p svg {
  flex-shrink: 0;
}
.refresh-actions {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-shrink: 0;
}
.refresh-actions button {
  min-height: 40px;
  font-size: 12px;
}
.refresh-error {
  color: var(--danger);
  background: color-mix(in srgb, var(--danger) 8%, transparent);
  border-radius: 10px;
  padding: 8px 12px;
  font-size: 12px;
  margin: 0 0 12px;
}
.refresh-workspace input[type='checkbox'] {
  accent-color: var(--accent);
  width: 14px;
  height: 14px;
  flex-shrink: 0;
  cursor: pointer;
}
.refresh-workspace button:focus-visible,
.refresh-workspace select:focus-visible,
.refresh-workspace summary:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 3px;
}
.refresh-workspace button:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}
.refresh-policy-swap-enter-active,
.refresh-policy-swap-leave-active {
  transition:
    opacity 140ms ease,
    transform 180ms ease;
}
.refresh-policy-swap-enter-from,
.refresh-policy-swap-leave-to {
  opacity: 0;
  transform: translateY(5px);
}
@keyframes refresh-arrive {
  from {
    opacity: 0;
    transform: translateY(24px) scale(0.975);
  }
  to {
    opacity: 1;
    transform: none;
  }
}
@keyframes refresh-depart {
  to {
    opacity: 0;
    transform: translateY(12px) scale(0.99);
  }
}
@keyframes refresh-scrim {
  from {
    background-color: transparent;
    backdrop-filter: blur(0);
  }
}
@keyframes refresh-content {
  from {
    opacity: 0;
    transform: translateY(7px);
  }
  to {
    opacity: 1;
    transform: none;
  }
}
@keyframes refresh-spin {
  to {
    transform: rotate(360deg);
  }
}
@keyframes refresh-shimmer {
  from {
    opacity: 0;
  }
  50% {
    opacity: 1;
  }
  to {
    opacity: 0;
  }
}
@media (max-width: 780px) {
  .refresh-workspace {
    width: calc(100vw - 24px);
    max-height: calc(100dvh - 24px);
    border-radius: 20px;
  }
  .refresh-heading {
    padding: 22px;
  }
  .refresh-scroll {
    padding: 0 18px 18px 22px;
  }
  .refresh-summary {
    padding: 18px;
  }
  .refresh-summary-title > .refresh-orbit {
    display: none;
  }
  .refresh-summary-title strong {
    white-space: normal;
  }
  .refresh-policy-heading,
  .refresh-footer-inner {
    align-items: stretch;
    flex-direction: column;
  }
  .refresh-select select {
    width: 100%;
  }
  .refresh-footer {
    padding: 16px 22px;
  }
  .refresh-actions {
    justify-content: flex-end;
  }
  .refresh-list-toolbar {
    align-items: stretch;
    flex-direction: column;
  }
  .refresh-search {
    max-width: none;
  }
  .refresh-cache small {
    margin-left: 22px;
  }
  .refresh-chain-preview {
    max-width: 48%;
    overflow: hidden;
  }
  .refresh-row {
    gap: 10px;
    padding: 12px;
  }
  .refresh-cover {
    width: 35px;
    height: 48px;
  }
}
@media (prefers-reduced-motion: reduce) {
  .refresh-workspace,
  .refresh-workspace *,
  .refresh-workspace::backdrop {
    animation: none !important;
    transition: none !important;
  }
}
:global([data-motion='reduce'] .refresh-workspace),
:global([data-motion='reduce'] .refresh-workspace *),
:global([data-motion='reduce'] .refresh-workspace::backdrop) {
  animation: none !important;
  transition: none !important;
}
</style>
