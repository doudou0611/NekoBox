<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from 'vue';
import { api, desktop, errorText, local } from '../stores/library';
import type { GameDetail } from '../types/domain';
import { publicReviews, type PublicReview } from '../services/catalogDetails';
import ReviewRadar from './ReviewRadar.vue';
import { catalogBindingKey } from '../services/catalogIdentity';
const props = defineProps<{ gameId: string }>();
const rows = ref<PublicReview[]>([]),
  remoteId = ref(''),
  cursor = ref<string | null>(null),
  loaded = ref(false),
  loading = ref(false),
  error = ref(''),
  message = ref('');
const revealed = ref(new Set<string>());
const selected = ref<PublicReview | null>(null);
const dialog = ref<HTMLDialogElement>();
let opener: HTMLElement | null = null,
  version = 0;
const bindings = computed(() =>
  catalogBindingKey(
    (local.records[props.gameId] as GameDetail | undefined)?.metadata ?? [],
  ),
);
async function load(refresh = false, more = false) {
  if (!desktop || loading.value) return;
  const token = ++version;
  const continuation = more ? cursor.value || '' : '';
  loading.value = true;
  error.value = '';
  try {
    const result = await api('get_catalog_reviews', {
      game_id: props.gameId,
      cursor: continuation,
      refresh,
    });
    if (token !== version) return;
    const snapshot = result.snapshot;
    const parsed = snapshot
      ? publicReviews(snapshot.items, snapshot.remote_id)
      : [];
    if (
      more &&
      snapshot &&
      remoteId.value &&
      snapshot.remote_id !== remoteId.value
    )
      throw new Error('作品绑定已变化，请重新加载评论。');
    rows.value = more
      ? [...new Map([...rows.value, ...parsed].map((r) => [r.id, r])).values()]
      : parsed;
    remoteId.value = snapshot?.remote_id || '';
    cursor.value =
      snapshot?.next_cursor === continuation
        ? null
        : snapshot?.next_cursor || null;
    message.value = snapshot?.message || '';
    loaded.value = true;
    if (!more) revealed.value = new Set();
  } catch (cause) {
    if (token === version) error.value = errorText(cause);
  } finally {
    if (token === version) loading.value = false;
  }
}
watch(
  [() => props.gameId, bindings],
  () => {
    version++;
    loading.value = false;
    rows.value = [];
    cursor.value = null;
    remoteId.value = '';
    loaded.value = false;
    message.value = '';
    error.value = '';
    revealed.value = new Set();
    dialog.value?.close();
    selected.value = null;
    if (desktop) void load();
  },
  { immediate: true },
);
onUnmounted(() => {
  version++;
  dialog.value?.close();
});
function toggle(review: PublicReview) {
  const next = new Set(revealed.value);
  if (next.has(review.id)) next.delete(review.id);
  else next.add(review.id);
  revealed.value = next;
}
async function open(review: PublicReview, event: MouseEvent) {
  opener = event.currentTarget as HTMLElement;
  selected.value = review;
  await nextTick();
  dialog.value?.showModal();
}
function closed() {
  selected.value = null;
  if (opener?.isConnected) opener.focus({ preventScroll: true });
}
function date(value: string) {
  const timestamp = Date.parse(value);
  return Number.isFinite(timestamp)
    ? new Date(timestamp).toLocaleDateString('zh-CN')
    : '';
}
</script>
<template>
  <section
    class="catalog-reviews"
    :aria-busy="loading"
    aria-label="鲲 Galgame 玩家短评"
  >
    <header class="reviews-heading">
      <div>
        <p class="eyebrow">WORDS FROM OTHER PLAYERS</p>
        <h2>玩家短评<span>鲲 Galgame · NextMoe</span></h2>
      </div>
      <button
        v-if="desktop"
        class="secondary-button"
        :disabled="loading"
        @click="load(true)"
      >
        {{ loading ? '读取中…' : '刷新短评' }}
      </button>
    </header>
    <p class="reviews-note">
      来自社区的公开评分与短评，按发布时间排列。含剧透内容由你决定是否展开。
    </p>
    <p v-if="!desktop" class="reviews-empty">
      请在桌面版连接 NextMoe 账户后查看玩家短评。
    </p>
    <p v-else-if="loading && !rows.length" class="reviews-empty" role="status">
      正在收集玩家的声音…
    </p>
    <p v-else-if="loaded && !rows.length" class="reviews-empty">
      当前作品还没有可展示的公开评分。
    </p>
    <p v-if="error" class="reviews-error" role="alert">
      {{ error
      }}<button :disabled="loading" @click="load(false, !!rows.length)">
        重试
      </button>
    </p>
    <p v-if="message" class="reviews-note" role="status">{{ message }}</p>
    <div v-if="rows.length" class="review-grid">
      <article
        v-for="(review, index) in rows"
        :key="review.id"
        class="review-card"
        :style="{ '--review-order': Math.min(index, 5) }"
      >
        <header class="review-author">
          <span class="review-avatar" aria-hidden="true">{{
            review.userId.slice(-2)
          }}</span>
          <div>
            <strong>用户 #{{ review.userId }}</strong
            ><time v-if="date(review.date)" :datetime="review.date">{{
              date(review.date)
            }}</time>
          </div>
          <div class="review-score">
            <strong>{{ review.score }}</strong
            ><span>/10</span>
          </div>
        </header>
        <div class="review-content">
          <ReviewRadar
            v-if="review.aspects.some((a) => a.score != null)"
            :aspects="review.aspects"
          />
          <div class="review-excerpt">
            <button
              v-if="review.spoiler && !revealed.has(review.id)"
              class="review-spoiler-cover"
              :aria-label="`展开用户 ${review.userId} 的剧透短评`"
              @click="toggle(review)"
            >
              <span aria-hidden="true">◇</span
              ><strong>这段短评可能包含剧透</strong><small>点击后查看</small>
            </button>
            <p v-else-if="review.summary">{{ review.summary }}</p>
            <p v-else class="review-no-summary">
              这位玩家留下了评分，尚未填写短评。
            </p>
          </div>
        </div>
        <div class="review-badges">
          <span>{{ review.recommend }}</span
          ><span v-if="review.completion">{{ review.completion }}</span
          ><button
            v-if="review.spoiler"
            :aria-pressed="revealed.has(review.id)"
            @click="toggle(review)"
          >
            {{ revealed.has(review.id) ? '收起剧透' : '含剧透内容' }}</button
          ><span v-else>无剧透</span>
        </div>
        <footer>
          <span>公开社区评分</span
          ><button
            :disabled="review.spoiler && !revealed.has(review.id)"
            @click="open(review, $event)"
          >
            阅读完整短评 <span aria-hidden="true">↗</span>
          </button>
        </footer>
      </article>
    </div>
    <button
      v-if="cursor"
      class="secondary-button reviews-more"
      :disabled="loading"
      @click="load(false, true)"
    >
      {{ loading ? '读取中…' : '查看更多玩家评分' }}
    </button>
    <Teleport to="body"
      ><dialog
        ref="dialog"
        class="ui-dialog review-dialog"
        aria-labelledby="public-review-title"
        @close="closed"
      >
        <template v-if="selected"
          ><header class="reviews-heading">
            <div>
              <p class="eyebrow">PLAYER'S VOICE</p>
              <h2 id="public-review-title">
                用户 #{{ selected.userId }} 的短评
              </h2>
            </div>
            <button
              class="quiet-button"
              autofocus
              aria-label="关闭玩家短评"
              @click="dialog?.close()"
            >
              关闭
            </button>
          </header>
          <div class="review-dialog-summary">
            <ReviewRadar
              v-if="selected.aspects.some((a) => a.score != null)"
              :aspects="selected.aspects"
            />
            <div>
              <strong>{{ selected.score }} / 10</strong>
              <p>
                {{ selected.recommend
                }}<template v-if="selected.completion">
                  · {{ selected.completion }}</template
                >
              </p>
              <small>{{ date(selected.date) }}</small>
            </div>
          </div>
          <p class="review-full-text">
            {{ selected.summary || '这位玩家没有填写短评。' }}
          </p></template
        >
      </dialog></Teleport
    >
  </section>
</template>
<style scoped>
.catalog-reviews {
  min-width: 0;
  container: review-grid / inline-size;
  padding: clamp(20px, 3vw, 32px);
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  background: var(--surface-glass);
}
.reviews-heading {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 16px;
}
.reviews-heading .eyebrow {
  margin: 0 0 8px;
  font-size: 9px;
  letter-spacing: 0.14em;
}
h2 {
  margin: 0;
  font-size: calc(22px * var(--font-scale, 1));
  font-weight: 600;
}
h2 > span {
  display: inline-block;
  margin-left: 16px;
  font-size: var(--type-caption);
  font-weight: 400;
  color: var(--subtle);
}
.reviews-note,
.reviews-empty {
  font-size: var(--type-label);
  color: var(--muted);
  line-height: 1.9;
}
.reviews-note {
  margin: 18px 0 24px;
}
.reviews-empty {
  padding: 30px 0;
}
.review-grid {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 20px;
}
.review-card {
  display: flex;
  flex-direction: column;
  min-width: 0;
  padding: 22px;
  border: 1px solid var(--border);
  border-radius: 18px;
  background: color-mix(in srgb, var(--surface) 80%, transparent);
  transition:
    border-color var(--feedback-duration),
    transform var(--feedback-duration);
}
.review-card:hover {
  border-color: var(--border-strong);
  transform: translateY(-2px);
}
.review-author {
  display: flex;
  gap: 10px;
  align-items: center;
  min-width: 0;
}
.review-avatar {
  display: grid;
  place-items: center;
  flex: 0 0 38px;
  height: 38px;
  border: 1px solid var(--border);
  border-radius: 50%;
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
  font-size: var(--type-caption);
}
.review-author > div:first-of-type {
  flex: 1;
  min-width: 0;
}
.review-author strong {
  font-size: var(--type-label);
}
.review-author time {
  display: block;
  margin-top: 5px;
  font-size: var(--type-caption);
  color: var(--subtle);
}
.review-score {
  flex-shrink: 0;
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}
.review-score strong {
  font-size: 30px;
  color: var(--accent-ink, var(--accent));
  font-weight: 600;
}
.review-score span {
  color: var(--subtle);
  font-size: var(--type-label);
}
.review-content {
  display: flex;
  align-items: center;
  gap: 12px;
  flex: 1;
  min-height: 174px;
  margin: 16px -6px;
}
.review-content :deep(.review-radar) {
  flex: 0 0 138px;
  width: 138px;
}
.review-excerpt {
  flex: 1;
  min-width: 0;
}
.review-excerpt p {
  margin: 0;
  font-size: var(--type-label);
  line-height: 1.9;
  overflow-wrap: anywhere;
  white-space: pre-line;
  display: -webkit-box;
  -webkit-line-clamp: 4;
  -webkit-box-orient: vertical;
  overflow: hidden;
}
.review-no-summary {
  color: var(--subtle);
}
.review-spoiler-cover {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 9px;
  padding: 12px 0;
  width: 100%;
  text-align: left;
  color: var(--muted);
}
.review-spoiler-cover > span {
  color: var(--accent-ink, var(--accent));
  font-size: 24px;
}
.review-spoiler-cover strong {
  font-size: var(--type-label);
  line-height: 1.7;
  font-weight: 500;
}
.review-spoiler-cover small {
  color: var(--subtle);
}
.review-badges {
  display: flex;
  flex-wrap: wrap;
  gap: 7px;
  margin-top: auto;
  padding-top: 8px;
}
.review-badges > * {
  padding: 6px 10px;
  border: 1px solid var(--border);
  border-radius: 99px;
  font-size: var(--type-caption);
  line-height: 1.4;
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
}
.review-badges button {
  border-style: dashed;
}
.review-card footer {
  display: flex;
  justify-content: space-between;
  align-items: center;
  flex-wrap: wrap;
  gap: 10px;
  margin-top: 22px;
  padding-top: 16px;
  border-top: 1px solid var(--border);
  font-size: var(--type-caption);
  color: var(--subtle);
}
.review-card footer button {
  color: var(--accent-ink, var(--accent));
}
.review-card footer button:disabled {
  opacity: 0.5;
  cursor: default;
}
.reviews-more {
  display: flex;
  margin: 28px auto 0;
}
.reviews-error {
  color: var(--danger);
  font-size: var(--type-label);
  line-height: 1.8;
}
.reviews-error button {
  color: var(--accent-ink, var(--accent));
  margin-left: 12px;
  text-decoration: underline;
}
.review-dialog {
  margin: auto;
  width: min(680px, calc(100vw - 32px));
  color: var(--text);
  background: var(--surface);
}
.review-dialog h2 {
  font-size: var(--type-title);
}
.review-dialog-summary {
  display: flex;
  align-items: center;
  gap: 24px;
  margin: 24px 0;
}
.review-dialog-summary > div > strong {
  font-size: 36px;
  color: var(--accent-ink, var(--accent));
}
.review-dialog-summary p,
.review-dialog-summary small {
  color: var(--muted);
  font-size: var(--type-label);
  line-height: 1.8;
}
.review-full-text {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  line-height: 2;
  font-size: var(--type-body);
}
@container review-grid (max-width:1100px) {
  .review-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}
@container review-grid (max-width:660px) {
  .review-grid {
    grid-template-columns: minmax(0, 1fr);
  }
  .review-content :deep(.review-radar) {
    flex-basis: 150px;
    width: 150px;
  }
}
:root[data-motion='reduced'] .review-card {
  transition: none;
  transform: none;
}
@media (prefers-reduced-motion: reduce) {
  .review-card {
    transition: none;
    transform: none;
  }
}
</style>

<style scoped>
:root[data-motion='full'] .review-card {
  animation: review-arrive var(--layout-duration) var(--ease-standard) both;
  animation-delay: calc(var(--review-order) * 35ms);
}
:root[data-motion='full'] .review-dialog[open] {
  animation: review-arrive var(--layout-duration) var(--ease-standard) both;
}
:root[data-motion='light'] .review-dialog[open] {
  animation: review-fade var(--feedback-duration) ease both;
}
@keyframes review-arrive {
  from {
    opacity: 0;
    transform: translateY(9px);
  }
  to {
    opacity: 1;
    transform: none;
  }
}
@keyframes review-fade {
  from {
    opacity: 0;
  }
  to {
    opacity: 1;
  }
}
:root[data-motion='reduced'] .review-card,
:root[data-motion='reduced'] .review-dialog {
  animation: none !important;
}
@media (prefers-reduced-motion: reduce) {
  .review-card,
  .review-dialog {
    animation: none !important;
  }
}
</style>
