<script setup lang="ts">
import { computed, nextTick, onUnmounted, reactive, ref, watch } from 'vue';
import CatalogCharacterSheet from './CatalogCharacterSheet.vue';
import { catalogBindingKey } from '../services/catalogIdentity';
import { api, desktop, errorText, local } from '../stores/library';
import type { GameDetail, SourcedField } from '../types/domain';
import {
  catalogStory,
  createStoryLoader,
  type StoryCharacter,
  type StoryState,
} from '../services/catalogStory';

const props = defineProps<{ gameId: string; notesOnly?: boolean }>();
const emit = defineEmits<{ visibility: [visible: boolean] }>();
const remembered = ref<{ game: string; fields: SourcedField[] }>({
  game: '',
  fields: [],
});
watch(
  [
    () => props.gameId,
    () => (local.records[props.gameId] as GameDetail | undefined)?.metadata,
  ],
  ([game, fields]) => {
    if (fields) remembered.value = { game, fields };
    else if (remembered.value.game !== game)
      remembered.value = { game, fields: [] };
  },
  { immediate: true, deep: true },
);
const bindings = computed(() => catalogBindingKey(remembered.value.fields));
const eligible = computed(() => desktop && bindings.value !== '[]');
const state = reactive<StoryState>({
  identity: '',
  snapshot: null,
  loading: false,
  error: '',
});
const loader = createStoryLoader(
  state,
  (game_id, refresh) => api('get_catalog_story', { game_id, refresh }),
  errorText,
);
const story = computed(() => catalogStory(state.snapshot));
const showSpoilers = ref(false);
const safeCharacters = computed(() =>
  story.value.characters.filter((c) => !c.spoiler || showSpoilers.value),
);
const hiddenSpoilers = computed(
  () => story.value.characters.filter((c) => c.spoiler).length,
);
const missingImages = computed(
  () => state.snapshot?.media_summary?.missing ?? 0,
);
const mainOnly = ref(true);
const characters = computed(() =>
  safeCharacters.value.filter((character) => !mainOnly.value || character.main),
);
const selected = ref<StoryCharacter | null>(null);
const dialog = ref<HTMLDialogElement>();
const portraitMode = ref<'image' | 'figure'>('image');
let opener: HTMLElement | null = null;
async function openCharacter(character: StoryCharacter, event: MouseEvent) {
  opener = event.currentTarget as HTMLElement;
  selected.value = character;
  portraitMode.value = character.figure ? 'figure' : 'image';
  await nextTick();
  if (selected.value?.id === character.id) dialog.value?.showModal();
}
function closed() {
  if (dialog.value?.open) return;
  selected.value = null;
  if (opener?.isConnected) opener.focus({ preventScroll: true });
}
watch(
  [() => props.gameId, bindings],
  () => {
    dialog.value?.close();
    selected.value = null;
    mainOnly.value = true;
    showSpoilers.value = false;
    if (eligible.value)
      void loader.refresh(props.gameId, `${props.gameId}:${bindings.value}`);
    else loader.clear();
  },
  { immediate: true },
);
const visible = computed(
  () =>
    eligible.value &&
    (state.loading ||
      (props.notesOnly
        ? story.value.playtimes.length > 0 || story.value.series.length > 0
        : story.value.hasContent) ||
      !!state.error),
);
watch(visible, (value) => emit('visibility', value), { immediate: true });
onUnmounted(() => {
  loader.dispose();
  dialog.value?.close();
});
function refresh() {
  void loader.refresh(props.gameId, `${props.gameId}:${bindings.value}`, true);
}
function failedImage(event: Event) {
  (event.target as HTMLImageElement).style.visibility = 'hidden';
}
</script>

<template>
  <aside
    v-if="eligible && (!notesOnly || visible)"
    class="catalog-story"
    :class="{
      'catalog-story--compact': !visible,
      'catalog-story--notes': notesOnly,
    }"
    :aria-busy="state.loading"
    :aria-label="notesOnly ? '游玩参考与所属系列' : '人物与作品资料'"
  >
    <template v-if="visible">
      <header v-if="!notesOnly" class="catalog-heading">
        <div>
          <p class="eyebrow">BEYOND THE STORY</p>
          <h2>登场人物<span>每一段相遇，都有自己的故事</span></h2>
        </div>
        <button
          class="catalog-icon-button"
          :disabled="state.loading"
          aria-label="刷新人物与作品资料"
          @click="refresh"
        >
          <svg
            :class="{ 'catalog-spinning': state.loading }"
            width="16"
            height="16"
            viewBox="0 0 24 24"
            fill="none"
            aria-hidden="true"
          >
            <path
              d="M20 7v5h-5M4 17v-5h5M5.3 7a8 8 0 0 1 13.2-1L20 8M4 16l1.5 2A8 8 0 0 0 18.7 17"
              stroke="currentColor"
              stroke-width="1.4"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
          </svg>
        </button>
      </header>
      <div
        v-if="!notesOnly && state.loading && !state.snapshot"
        class="catalog-skeleton"
        role="status"
        aria-label="正在获取人物与作品资料"
      >
        <i v-for="n in 4" :key="n"></i><span>翻开故事的另一页…</span>
      </div>
      <p
        v-if="notesOnly && state.loading && !state.snapshot"
        class="catalog-notice"
        role="status"
      >
        正在读取游玩参考…
      </p>
      <template v-if="story.hasContent">
        <section
          v-if="!notesOnly && story.characters.length"
          class="catalog-section catalog-cast"
        >
          <div class="catalog-section-heading catalog-cast-heading">
            <div class="catalog-cast-title">
              <h3>登场人物</h3>
              <span
                >{{ characters.length }} 位{{ mainOnly ? '主要角色' : '角色'
                }}{{
                  hiddenSpoilers && !showSpoilers ? ' · 已隐藏剧透' : ''
                }}</span
              >
            </div>
            <button
              type="button"
              class="catalog-filter"
              :aria-pressed="mainOnly"
              @click="mainOnly = !mainOnly"
            >
              只看主要角色
            </button>
          </div>
          <p v-if="!characters.length" class="catalog-notice">
            {{
              mainOnly
                ? '暂未收录主要角色，可关闭筛选查看全部角色。'
                : '暂无可展示的角色。'
            }}
          </p>
          <div class="catalog-character-grid">
            <button
              v-for="(c, index) in characters"
              :key="c.id"
              class="catalog-character"
              :style="{ '--cast-order': Math.min(index, 7) }"
              :aria-label="`查看${c.name}的角色资料`"
              @click="openCharacter(c, $event)"
            >
              <span class="catalog-portrait"
                ><span class="catalog-portrait-fallback" aria-hidden="true">{{
                  c.name.slice(0, 1)
                }}</span
                ><img
                  v-if="c.image || c.figure"
                  :src="(c.image || c.figure)!"
                  alt=""
                  loading="lazy"
                  decoding="async"
                  referrerpolicy="no-referrer"
                  @error="failedImage"
                /><span class="catalog-role">{{ c.role }}</span
                ><span class="catalog-portrait-open" aria-hidden="true"
                  >↗</span
                ></span
              >
              <span class="catalog-character-info"
                ><strong>{{ c.name }}</strong
                ><span v-if="c.voices.length" class="catalog-voice"
                  >CV · {{ c.voices.join(' / ') }}</span
                ><span v-else class="catalog-voice">{{ c.role }}</span></span
              >
            </button>
          </div>
          <button
            v-if="hiddenSpoilers"
            class="catalog-spoiler-button"
            :aria-pressed="showSpoilers"
            @click="showSpoilers = !showSpoilers"
          >
            {{
              showSpoilers
                ? '隐藏含剧透角色'
                : `显示含剧透角色（${hiddenSpoilers}）`
            }}
          </button>
        </section>
        <section
          v-if="notesOnly && (story.playtimes.length || story.series.length)"
          class="catalog-section catalog-notes"
        >
          <div v-if="story.playtimes.length" class="catalog-playtime">
            <span class="catalog-note-icon" aria-hidden="true">◷</span>
            <div>
              <h3>留给这个故事的时间</h3>
              <p>
                <strong>{{ story.playtimes[0]!.hours }}</strong
                ><span>小时左右</span>
              </p>
              <small
                >{{ story.playtimes[0]!.source }} 游玩参考<span
                  v-for="p in story.playtimes.slice(1)"
                  :key="p.source"
                >
                  · {{ p.source }} {{ p.hours }} 小时</span
                ></small
              >
            </div>
          </div>
          <div v-if="story.series.length" class="catalog-series">
            <span>所属系列</span><strong>{{ story.series.join(' / ') }}</strong>
          </div>
        </section>
        <div v-if="!notesOnly" class="catalog-expand-region">
          <div>
            <section v-if="story.credits.length" class="catalog-section">
              <div class="catalog-section-heading">
                <h3>幕后创作</h3>
                <span>STAFF</span>
              </div>
              <dl class="catalog-credits">
                <div v-for="credit in story.credits" :key="credit.key">
                  <dt>{{ credit.label }}</dt>
                  <dd>{{ credit.names.join('、') }}</dd>
                </div>
              </dl>
            </section>
            <section v-if="story.relations.length" class="catalog-section">
              <div class="catalog-section-heading">
                <h3>相连的故事</h3>
                <span>{{ story.relations.length }} 部作品</span>
              </div>
              <ul class="catalog-relations">
                <li v-for="relation in story.relations" :key="relation.id">
                  <span class="catalog-related-cover"
                    ><img
                      v-if="relation.image"
                      :src="relation.image"
                      alt=""
                      loading="lazy"
                      decoding="async"
                      referrerpolicy="no-referrer"
                      @error="failedImage" /></span
                  ><span
                    ><small>{{ relation.phrase }}</small
                    ><strong>{{ relation.name }}</strong></span
                  >
                </li>
              </ul>
            </section>
          </div>
        </div>
      </template>
      <p
        v-if="state.error || state.snapshot?.message"
        class="catalog-notice"
        role="status"
      >
        {{ state.error || state.snapshot?.message
        }}<button v-if="!state.loading" @click="refresh">重试</button>
      </p>
      <footer v-if="state.snapshot" class="catalog-footer">
        <span class="catalog-source-dot" aria-hidden="true"></span>资料来自鲲
        Galgame · Catalog<span v-if="state.snapshot.stale"> · 上次记录</span
        ><span v-if="missingImages"> · {{ missingImages }} 张图片未下载</span>
      </footer>
    </template>
    <button v-else class="catalog-empty-refresh" @click="refresh">
      暂无人物与主创资料<span>重新获取 ↗</span>
    </button>
    <Teleport v-if="!notesOnly" to="body">
      <dialog
        ref="dialog"
        class="catalog-character-dialog"
        aria-labelledby="catalog-character-title"
        @close="closed"
        @click="
          (event) => {
            if (event.target === dialog) dialog?.close();
          }
        "
      >
        <template v-if="selected">
          <header>
            <div>
              <p class="eyebrow">CHARACTER PORTRAIT</p>
              <h2 id="catalog-character-title">{{ selected.name }}</h2>
            </div>
            <button
              class="catalog-icon-button"
              autofocus
              aria-label="关闭角色资料"
              @click="dialog?.close()"
            >
              ×
            </button>
          </header>
          <div class="catalog-character-body">
            <div class="catalog-character-visual">
              <div
                v-if="selected.image && selected.figure"
                class="catalog-portrait-options"
                aria-label="角色图片"
              >
                <button
                  :aria-pressed="portraitMode === 'image'"
                  @click="portraitMode = 'image'"
                >
                  头像</button
                ><button
                  :aria-pressed="portraitMode === 'figure'"
                  @click="portraitMode = 'figure'"
                >
                  立绘
                </button>
              </div>
              <div
                v-if="selected.image || selected.figure"
                class="catalog-full-portrait"
              >
                <img
                  :key="portraitMode"
                  :src="
                    (selected[portraitMode] ||
                      selected.image ||
                      selected.figure)!
                  "
                  :alt="`${selected.name}${portraitMode === 'figure' ? '立绘' : '头像'}`"
                  referrerpolicy="no-referrer"
                  @error="failedImage"
                />
              </div>
              <p
                v-if="selected.name !== selected.original"
                class="catalog-character-original"
              >
                {{ selected.original }}
              </p>
              <p class="catalog-character-caption">
                {{ selected.role
                }}<span v-if="selected.voices.length">
                  · CV {{ selected.voices.join(' / ') }}</span
                >
              </p>
            </div>
            <CatalogCharacterSheet
              :key="selected.id"
              :game-id="gameId"
              :character-id="selected.id"
            />
          </div>
        </template>
      </dialog>
    </Teleport>
  </aside>
</template>

<style scoped>
.catalog-story {
  min-width: 0;
  align-self: start;
  padding: 24px;
  border: 1px solid var(--border);
  border-radius: var(--radius-xl);
  background:
    linear-gradient(145deg, var(--accent-wash), transparent 50%),
    color-mix(in srgb, var(--surface) 55%, transparent);
}
.catalog-story--compact {
  padding: 0;
  border: 0;
  background: none;
}
.catalog-heading,
.catalog-section-heading,
.catalog-character-dialog header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}
.catalog-heading .eyebrow {
  margin: 0 0 8px;
  font-size: 9px;
  letter-spacing: 0.16em;
}
.catalog-heading h2 {
  margin: 0;
  font-family: var(--font-display);
  font-size: 21px;
  font-weight: 600;
}
.catalog-heading h2 span {
  display: block;
  margin-top: 5px;
  font: 11px var(--font-body);
  color: var(--subtle);
  letter-spacing: 0.12em;
}
.catalog-icon-button {
  display: grid;
  place-items: center;
  flex: 0 0 32px;
  width: 32px;
  height: 32px;
  padding: 0;
  color: var(--muted);
  border: 1px solid var(--border);
  border-radius: 50%;
  background: color-mix(in srgb, var(--surface) 50%, transparent);
  transition:
    color var(--micro-duration),
    border-color var(--micro-duration);
}
.catalog-icon-button:hover {
  color: var(--accent);
  border-color: var(--accent);
}
.catalog-icon-button:disabled {
  cursor: wait;
}
.catalog-section {
  margin-top: 24px;
  padding-top: 20px;
  border-top: 1px solid var(--border);
}
.catalog-section-heading {
  margin-bottom: 14px;
}
.catalog-section-heading h3 {
  margin: 0;
  font-size: 13px;
  font-weight: 600;
  letter-spacing: 0.04em;
}
.catalog-section-heading > span {
  color: var(--subtle);
  font-size: 10px;
}
.catalog-character-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 12px;
}
.catalog-character {
  min-width: 0;
  padding: 0;
  overflow: hidden;
  text-align: left;
  color: var(--text);
  background: color-mix(in srgb, var(--surface) 60%, transparent);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  transition:
    transform var(--feedback-duration) var(--ease-standard),
    border-color var(--feedback-duration),
    box-shadow var(--feedback-duration);
}
.catalog-character:hover {
  transform: translateY(-3px);
  border-color: var(--border-strong);
  box-shadow: var(--shadow-subtle);
}
.catalog-portrait {
  display: block;
  position: relative;
  isolation: isolate;
  aspect-ratio: 1.12;
  overflow: hidden;
  background: linear-gradient(135deg, var(--accent-wash), var(--surface-hover));
}
.catalog-portrait img {
  width: 100%;
  height: 100%;
  object-fit: cover;
  object-position: center 20%;
  position: absolute;
  inset: 0;
  transition: transform var(--hero-duration) var(--ease-standard);
}
.catalog-character:hover img {
  transform: scale(1.045);
}
.catalog-portrait-fallback {
  position: absolute;
  inset: 0;
  display: grid;
  place-items: center;
  color: var(--subtle);
  opacity: 0.4;
  font: 48px var(--font-display);
}
.catalog-role {
  position: absolute;
  left: 8px;
  top: 8px;
  padding: 3px 7px;
  border: 1px solid rgb(255 255 255 / 22%);
  border-radius: var(--radius-pill);
  background: rgb(24 22 37 / 60%);
  color: #fff;
  font-size: 9px;
}
.catalog-portrait-open {
  position: absolute;
  bottom: 8px;
  right: 8px;
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  border-radius: 50%;
  background: rgb(24 22 37 / 60%);
  color: #fff;
  opacity: 0;
  transform: translateY(3px);
  transition:
    opacity var(--micro-duration),
    transform var(--micro-duration);
}
.catalog-character:is(:hover, :focus-visible) .catalog-portrait-open {
  opacity: 1;
  transform: none;
}
.catalog-character-info {
  display: grid;
  gap: 4px;
  padding: 10px;
}
.catalog-character-info strong {
  font-size: 12px;
  font-weight: 600;
  overflow-wrap: anywhere;
}
.catalog-voice {
  color: var(--muted);
  font-size: 10px;
  line-height: 1.6;
  overflow-wrap: anywhere;
}
.catalog-expand-button {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  width: 100%;
  padding: 10px 6px 0;
  background: none;
  border: 0;
  color: var(--muted);
  font-size: 11px;
}
.catalog-expand-button:hover,
.catalog-spoiler-button:hover {
  color: var(--accent);
}
.catalog-expand-button > span {
  transition: transform var(--feedback-duration) var(--ease-standard);
}
.rotated {
  transform: rotate(180deg);
}
.catalog-expand-region {
  display: grid;
  grid-template-rows: 1fr;
}
.catalog-expand-region > * {
  overflow: hidden;
  min-height: 0;
}
.catalog-work-toggle {
  margin-top: 12px;
}
.catalog-expand-enter-active,
.catalog-expand-leave-active {
  transition:
    grid-template-rows var(--layout-duration) var(--ease-standard),
    opacity var(--feedback-duration);
}
.catalog-expand-enter-from,
.catalog-expand-leave-to {
  grid-template-rows: 0fr;
  opacity: 0;
}
.catalog-more-cast {
  display: grid;
  gap: 4px;
}
.catalog-cast-row {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
  width: 100%;
  padding: 8px 0;
  text-align: left;
  border: 0;
  background: none;
  color: var(--text);
}
.catalog-cast-row:first-child {
  margin-top: 12px;
}
.catalog-mini-portrait {
  display: grid;
  place-items: center;
  flex: 0 0 36px;
  height: 42px;
  border-radius: 7px;
  overflow: hidden;
  background: var(--accent-wash);
  color: var(--subtle);
}
.catalog-mini-portrait img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}
.catalog-cast-row > span:nth-child(2) {
  flex: 1;
  min-width: 0;
}
.catalog-cast-row strong,
.catalog-cast-row small {
  display: block;
  font-size: 11px;
  overflow-wrap: anywhere;
}
.catalog-cast-row strong {
  font-weight: 500;
}
.catalog-cast-row small {
  margin-top: 3px;
  color: var(--subtle);
  font-size: 10px;
}
.catalog-cast-row > span:last-child {
  color: var(--subtle);
}
.catalog-cast-row:hover strong {
  color: var(--accent);
}
.catalog-spoiler-button {
  display: block;
  margin: 8px auto 0;
  padding: 5px;
  color: var(--subtle);
  font-size: 10px;
  background: none;
  border: 0;
}
.catalog-notes {
  background: linear-gradient(100deg, var(--accent-wash), transparent);
  border-radius: var(--radius-md);
  padding: 16px;
  border: 1px solid var(--border);
}
.catalog-playtime {
  display: flex;
  align-items: flex-start;
  gap: 12px;
}
.catalog-note-icon {
  color: var(--accent);
  font-size: 24px;
  line-height: 1.2;
}
.catalog-playtime h3 {
  margin: 0;
  font-size: 11px;
  color: var(--muted);
  font-weight: 500;
}
.catalog-playtime p {
  margin: 3px 0;
}
.catalog-playtime p strong {
  font-size: 25px;
  font-weight: 500;
  font-variant-numeric: tabular-nums;
  letter-spacing: -0.04em;
}
.catalog-playtime p > span {
  margin-left: 8px;
  color: var(--muted);
  font-size: 11px;
}
.catalog-playtime small {
  color: var(--subtle);
  font-size: 10px;
}
.catalog-series {
  display: flex;
  gap: 14px;
  align-items: baseline;
  font-size: 11px;
}
.catalog-playtime + .catalog-series {
  border-top: 1px solid var(--border);
  padding-top: 12px;
  margin-top: 12px;
}
.catalog-series > span {
  color: var(--subtle);
  flex-shrink: 0;
}
.catalog-series strong {
  font-weight: 500;
  overflow-wrap: anywhere;
}
.catalog-credits {
  display: grid;
  gap: 12px;
  margin: 0;
}
.catalog-credits > div {
  display: grid;
  grid-template-columns: 64px minmax(0, 1fr);
  gap: 12px;
  font-size: 11px;
  line-height: 1.8;
}
.catalog-credits dt {
  color: var(--subtle);
  overflow-wrap: anywhere;
}
.catalog-credits dd {
  margin: 0;
  color: var(--muted);
  overflow-wrap: anywhere;
}
.catalog-expand-region .catalog-credits {
  padding-top: 12px;
}
.catalog-relations {
  display: grid;
  gap: 14px;
  list-style: none;
  padding: 0;
  margin: 0;
}
.catalog-relations li {
  display: flex;
  align-items: center;
  gap: 12px;
  min-width: 0;
}
.catalog-related-cover {
  flex: 0 0 36px;
  height: 48px;
  overflow: hidden;
  border-radius: 5px;
  background: var(--accent-wash);
}
.catalog-related-cover img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}
.catalog-relations li > span:last-child {
  min-width: 0;
}
.catalog-relations small {
  display: block;
  font-size: 10px;
  color: var(--subtle);
  margin-bottom: 3px;
}
.catalog-relations strong {
  display: block;
  font-size: 12px;
  font-weight: 500;
  overflow-wrap: anywhere;
}
.catalog-footer {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 5px;
  padding-top: 18px;
  margin-top: 20px;
  border-top: 1px solid var(--border);
  color: var(--subtle);
  font-size: 10px;
}
.catalog-source-dot {
  width: 4px;
  height: 4px;
  border-radius: 50%;
  background: var(--accent);
  margin-right: 3px;
}
.catalog-notice {
  font-size: 11px;
  color: var(--muted);
  line-height: 1.8;
  overflow-wrap: anywhere;
  margin: 16px 0 0;
}
.catalog-notice button {
  margin-left: 8px;
  padding: 0;
  color: var(--accent);
  border: 0;
  background: none;
}
.catalog-empty-refresh {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 0;
  color: var(--subtle);
  font-size: 11px;
  border: 0;
  background: none;
}
.catalog-empty-refresh > span {
  color: var(--muted);
}
.catalog-skeleton {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 12px;
  margin-top: 24px;
}
.catalog-skeleton i {
  aspect-ratio: 0.9;
  background: var(--accent-wash);
  border-radius: var(--radius-md);
}
.catalog-skeleton > span {
  grid-column: 1/-1;
  text-align: center;
  color: var(--subtle);
  font-size: 11px;
}
.catalog-character-dialog {
  position: fixed;
  inset: 0;
  margin: auto;
  width: min(600px, calc(100vw - 32px));
  max-height: calc(100dvh - 48px);
  padding: 24px;
  overflow-y: auto;
  color: var(--text);
  background: var(--surface);
  border: 1px solid var(--border-strong);
  border-radius: var(--radius-xl);
  box-shadow: var(--shadow-modal);
}
.catalog-character-dialog::backdrop {
  background: transparent;
  backdrop-filter: none;
}
.catalog-character-dialog header h2 {
  margin: 3px 0 0;
  font: 23px var(--font-display);
}
.catalog-character-dialog .eyebrow {
  margin: 0;
  font-size: 9px;
}
.catalog-character-dialog .catalog-icon-button {
  font-size: 22px;
}
.catalog-full-portrait {
  display: grid;
  place-items: center;
  min-height: 160px;
  margin-top: 20px;
  border-radius: var(--radius-md);
  background: none;
}
.catalog-full-portrait img {
  max-width: 100%;
  max-height: 60dvh;
  object-fit: contain;
}
.catalog-portrait-options {
  display: flex;
  justify-content: center;
  gap: 6px;
  margin-top: 16px;
}
.catalog-portrait-options button {
  padding: 4px 14px;
  color: var(--muted);
  font-size: 12px;
  background: none;
  border: 1px solid var(--border);
  border-radius: var(--radius-pill);
}
.catalog-portrait-options [aria-pressed='true'] {
  color: var(--accent);
  background: var(--accent-wash);
  border-color: var(--accent);
}
.catalog-character-caption,
.catalog-character-original {
  text-align: center;
  color: var(--muted);
  font-size: 12px;
  margin: 16px 0 0;
  overflow-wrap: anywhere;
}
.catalog-character-original {
  color: var(--subtle);
  margin-bottom: -8px;
}
:root[data-motion='full'] .catalog-character {
  animation: catalog-cast-enter var(--hero-duration) var(--ease-standard) both;
  animation-delay: calc(var(--cast-order) * 45ms);
}
:root[data-motion='full'] .catalog-character-dialog[open] {
  animation: catalog-cast-enter var(--layout-duration) var(--ease-standard) both;
}
:root[data-motion='full'] .catalog-skeleton i {
  animation: catalog-pulse 1.8s ease-in-out infinite;
}
:root[data-motion='full'] .catalog-spinning {
  animation: catalog-spin 1s linear infinite;
}
:root[data-motion='light'] .catalog-character-dialog[open] {
  animation: catalog-fade var(--feedback-duration) ease both;
}
:root[data-motion='reduced'] .catalog-character:hover,
:root[data-motion='light'] .catalog-character:hover {
  transform: none;
}
:root[data-motion='reduced'] .catalog-character:hover img,
:root[data-motion='light'] .catalog-character:hover img {
  transform: none;
}
@keyframes catalog-cast-enter {
  from {
    opacity: 0;
    transform: translateY(10px);
  }
  to {
    opacity: 1;
    transform: none;
  }
}
@keyframes catalog-pulse {
  50% {
    opacity: 0.45;
  }
}
@keyframes catalog-spin {
  to {
    transform: rotate(360deg);
  }
}
@keyframes catalog-fade {
  from {
    opacity: 0;
  }
  to {
    opacity: 1;
  }
}
@media (prefers-reduced-motion: reduce) {
  .catalog-story *,
  .catalog-character-dialog {
    animation: none !important;
    transition: none !important;
  }
}
@container story-overview (max-width: 420px) {
  .catalog-story {
    padding: 18px;
  }
  .catalog-story--compact {
    padding: 0;
  }
  .catalog-character-grid {
    gap: 10px;
  }
  .catalog-character-info {
    padding: 8px;
  }
}
</style>

<style scoped>
.catalog-story {
  padding: clamp(20px, 3vw, 32px);
  container: cast-page / inline-size;
}
.catalog-character-grid {
  grid-template-columns: repeat(auto-fill, minmax(160px, 1fr));
  gap: 20px;
}
.catalog-portrait {
  aspect-ratio: 3 / 4;
}
.catalog-character-info {
  padding: 16px;
}
.catalog-character-info strong {
  font-size: var(--type-label);
}
.catalog-cast-heading {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: center;
  gap: 12px 20px;
  margin-bottom: 20px;
}
.catalog-cast-title {
  display: grid;
  gap: 7px;
  min-width: 0;
}
.catalog-cast-title > span {
  font-size: var(--type-caption);
  color: var(--subtle);
}
.catalog-filter {
  margin-left: auto;
  flex-shrink: 0;
  min-height: 34px;
  padding: 7px 12px;
  border: 1px solid var(--border);
  border-radius: 11px;
  font-size: var(--type-caption);
  color: var(--muted);
}
.catalog-filter[aria-pressed='true'] {
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
  border-color: var(--accent);
}
.catalog-character-dialog {
  width: min(1000px, calc(100vw - 32px));
  max-width: none;
}
.catalog-character-body {
  display: grid;
  grid-template-columns: minmax(0, 0.8fr) minmax(0, 1.2fr);
  align-items: start;
  gap: 32px;
  margin-top: 24px;
}
.catalog-character-visual {
  min-width: 0;
}
.catalog-full-portrait {
  height: auto;
  max-height: none;
  min-height: 200px;
  aspect-ratio: 3 / 4;
  margin: 0;
}
.catalog-full-portrait img {
  width: 100%;
  height: 100%;
  max-height: 580px;
  object-fit: contain;
}
@media (max-width: 700px) {
  .catalog-character-body {
    grid-template-columns: minmax(0, 1fr);
    gap: 24px;
  }
  .catalog-full-portrait {
    max-height: 440px;
    aspect-ratio: 1;
  }
}
@container cast-page (max-width:450px) {
  .catalog-character-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
  }
  .catalog-character-info {
    padding: 12px;
  }
}
</style>

<style scoped>
:root[data-motion='reduced'] .catalog-story *,
:root[data-motion='reduced'] .catalog-character-dialog {
  animation: none !important;
  transition: none !important;
}
</style>

<style scoped>
.catalog-story--notes {
  padding: 24px;
  border-radius: var(--radius-lg);
}
.catalog-story--notes .catalog-notes {
  margin: 0;
  padding: 0;
  border: 0;
  background: none;
}
.catalog-story--notes .catalog-playtime h3 {
  font-size: var(--type-label);
}
.catalog-story--notes .catalog-playtime p {
  margin: 12px 0 8px;
}
.catalog-story--notes .catalog-playtime p strong {
  font-size: calc(32px * var(--font-scale, 1));
}
.catalog-story--notes .catalog-playtime small {
  display: block;
  line-height: 1.9;
  overflow-wrap: anywhere;
}
.catalog-story--notes .catalog-series {
  line-height: 1.8;
}
.catalog-story--notes .catalog-playtime + .catalog-series {
  margin-top: 20px;
  padding-top: 16px;
}
</style>
