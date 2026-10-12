<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from 'vue';
import { open } from '@tauri-apps/plugin-dialog';
import { desktop, errorText, notify } from '../../stores/library';
import {
  appSettings,
  loadAppSettings,
  saveAppSettings,
} from '../../stores/settings';
import {
  fontLibrary,
  loadFonts,
  ensureFont,
  importFontPath,
  importPreviewFont,
  deleteFont,
} from '../../stores/fonts';
import { DEFAULT_TYPOGRAPHY } from '../../types/fonts';
import { selectedFamily } from '../../composables/useTypography';
import SettingsSection from './SettingsSection.vue';
import FontChoice from './FontChoice.vue';
import PreviewIcon from '../preview/PreviewIcon.vue';

const draft = reactive({
  ...DEFAULT_TYPOGRAPHY,
  ...appSettings.value.typography,
});
const busy = ref(false),
  loadingFace = ref(false),
  error = ref(''),
  pendingDelete = ref<string | null>(null);
const fileInput = ref<HTMLInputElement>();
const roles = [
  {
    id: 'body' as const,
    label: '正文',
    note: '侧栏、说明与日常阅读',
    fontKey: 'body_font_id' as const,
    weightKey: 'body_weight' as const,
  },
  {
    id: 'title' as const,
    label: '标题',
    note: '页面标题与作品名称',
    fontKey: 'title_font_id' as const,
    weightKey: 'title_weight' as const,
  },
];
const dirty = computed(
  () => JSON.stringify(draft) !== JSON.stringify(appSettings.value.typography),
);
const bodyFamily = computed(() => selectedFamily(draft.body_font_id, 'body'));
const titleFamily = computed(() =>
  selectedFamily(draft.title_font_id, 'title'),
);
const previewKey = computed(
  () => `${draft.body_font_id}:${draft.title_font_id}:${loadingFace.value}`,
);
let selectionToken = 0;
watch(
  () => appSettings.value.typography,
  (value, previous) => {
    for (const key of Object.keys(
      DEFAULT_TYPOGRAPHY,
    ) as (keyof typeof DEFAULT_TYPOGRAPHY)[]) {
      if (value[key] !== previous?.[key] && draft[key] === previous?.[key])
        Object.assign(draft, { [key]: value[key] });
    }
  },
);
watch(
  () => [draft.body_font_id, draft.title_font_id],
  async () => {
    const token = ++selectionToken;
    loadingFace.value = true;
    error.value = '';
    try {
      await Promise.all(
        [...new Set([draft.body_font_id, draft.title_font_id])].map(ensureFont),
      );
    } catch (cause) {
      if (token === selectionToken) error.value = errorText(cause);
    } finally {
      if (token === selectionToken) loadingFace.value = false;
    }
  },
  { immediate: true },
);
onMounted(async () => {
  try {
    await Promise.all([loadAppSettings(), loadFonts()]);
  } catch (cause) {
    error.value = errorText(cause);
  }
});
async function save() {
  if (busy.value || loadingFace.value) return;
  busy.value = true;
  error.value = '';
  try {
    await Promise.all([
      ensureFont(draft.body_font_id),
      ensureFont(draft.title_font_id),
    ]);
    await saveAppSettings({ ...appSettings.value, typography: { ...draft } }, [
      'typography',
    ]);
    notify(
      desktop ? '字体设置已应用到整个界面。' : '字体设置已在预览会话中应用。',
    );
  } catch (cause) {
    error.value = errorText(cause);
  } finally {
    busy.value = false;
  }
}
async function restore() {
  if (busy.value) return;
  Object.assign(draft, DEFAULT_TYPOGRAPHY);
  await save();
}
async function importPaths() {
  if (!desktop) {
    fileInput.value?.click();
    return;
  }
  if (busy.value) return;
  error.value = '';
  try {
    const paths = await open({
      multiple: true,
      filters: [{ name: '字体文件', extensions: ['ttf', 'otf', 'ttc'] }],
    });
    if (!paths) return;
    busy.value = true;
    const failures: string[] = [];
    for (const path of typeof paths === 'string' ? [paths] : paths) {
      try {
        await importFontPath(path);
      } catch (cause) {
        failures.push(errorText(cause));
      }
    }
    error.value = failures.join(' ');
    if (!failures.length) notify('字体已加入字体库，可分别用于正文和标题。');
  } catch (cause) {
    error.value = errorText(cause);
  } finally {
    busy.value = false;
  }
}
async function importFiles(event: Event) {
  const input = event.target as HTMLInputElement;
  busy.value = true;
  error.value = '';
  try {
    for (const file of Array.from(input.files ?? []))
      await importPreviewFont(file);
  } catch (cause) {
    error.value = errorText(cause);
  } finally {
    busy.value = false;
    input.value = '';
  }
}
async function remove(id: string) {
  if (busy.value || loadingFace.value) return;
  busy.value = true;
  error.value = '';
  try {
    await deleteFont(id);
    if (draft.body_font_id === id) draft.body_font_id = null;
    if (draft.title_font_id === id) draft.title_font_id = null;
    pendingDelete.value = null;
    notify('字体已删除，正在使用的对应字体会恢复为默认。');
  } catch (cause) {
    error.value = errorText(cause);
  } finally {
    busy.value = false;
  }
}
function size(bytes: number) {
  return bytes < 1024 * 1024
    ? `${Math.round(bytes / 1024)} KB`
    : `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}
</script>
<template>
  <SettingsSection
    title="字体与阅读"
    description="为标题挑一份气质，为正文留一份舒适。"
  >
    <div class="font-settings settings-card">
      <header class="font-panel-heading">
        <div>
          <span class="eyebrow">LETTERS & STORIES</span>
          <h3>让每一行字，都合你心意</h3>
          <p>调整即时预览，保存后应用到整个界面。</p>
        </div>
        <button
          class="secondary-button font-import"
          :disabled="busy || !appSettings.loaded"
          @click="importPaths"
        >
          <PreviewIcon name="plus" :size="17" />{{
            busy ? '正在处理…' : '导入字体'
          }}
        </button>
      </header>
      <input
        ref="fileInput"
        class="sr-only"
        tabindex="-1"
        type="file"
        accept=".ttf,.otf"
        multiple
        aria-label="导入字体文件"
        @change="importFiles"
      />
      <section
        class="font-preview"
        aria-label="字体效果预览"
        :style="{
          '--font-scale': draft.text_scale / 100,
          '--body-font-weight': draft.body_weight,
          '--title-font-weight': draft.title_weight,
        }"
      >
        <div class="font-preview-meta">
          <span>阅读预览</span
          ><span
            >{{ draft.text_scale }}%<i />{{
              loadingFace ? '正在载入字体' : dirty ? '尚未保存' : '当前设置'
            }}</span
          >
        </div>
        <Transition name="font-sample" mode="out-in"
          ><div :key="previewKey" class="font-preview-sample">
            <div
              class="font-preview-title"
              role="heading"
              aria-level="3"
              :style="{ fontFamily: titleFamily }"
            >
              把故事，读成喜欢的模样。
            </div>
            <p class="font-preview-body" :style="{ fontFamily: bodyFamily }">
              收藏的每一部作品，都有属于你的光。<br />让文字舒展，让下一次相遇更清晰。
            </p>
            <p
              class="font-preview-alphabet"
              :style="{ fontFamily: bodyFamily }"
            >
              NekoBox · Aa Bb Cc · 0123456789
            </p>
          </div></Transition
        >
        <span class="font-preview-decoration" aria-hidden="true">Aa</span>
      </section>
      <div class="font-controls">
        <div class="font-role-grid">
          <section v-for="role in roles" :key="role.id" class="font-role">
            <header>
              <span class="font-role-mark">{{
                role.id === 'body' ? 'Aa' : '字'
              }}</span>
              <div>
                <h4>{{ role.label }}字体</h4>
                <p>{{ role.note }}</p>
              </div>
            </header>
            <FontChoice
              v-model="draft[role.fontKey]"
              :label="`${role.label}字体`"
              :disabled="busy || !appSettings.loaded"
            /><label class="font-slider"
              ><span
                >{{ role.label }}粗细
                <output>{{ draft[role.weightKey] }}</output></span
              ><input
                v-model.number="draft[role.weightKey]"
                type="range"
                min="100"
                max="900"
                step="100"
                :aria-label="`${role.label}粗细`"
                :disabled="busy"
                :style="{
                  '--range-progress': `${(draft[role.weightKey] - 100) / 8}%`,
                }"
              /><small>纤细 <span>厚重</span></small></label
            >
          </section>
        </div>
        <section class="font-scale">
          <label class="font-slider"
            ><span
              >整体字号 <output>{{ draft.text_scale }}%</output></span
            ><input
              v-model.number="draft.text_scale"
              type="range"
              min="80"
              max="150"
              step="5"
              aria-label="整体字号"
              :disabled="busy"
              :style="{
                '--range-progress': `${(draft.text_scale - 80) / 0.7}%`,
              }"
          /></label>
          <div class="font-scale-presets">
            <button
              v-for="preset in [
                { value: 90, label: '紧凑' },
                { value: 100, label: '默认' },
                { value: 115, label: '舒适' },
                { value: 130, label: '宽松' },
              ]"
              :key="preset.value"
              :class="{ active: draft.text_scale === preset.value }"
              :aria-pressed="draft.text_scale === preset.value"
              :disabled="busy"
              @click="draft.text_scale = preset.value"
            >
              {{ preset.label }} <span>{{ preset.value }}%</span>
            </button>
          </div>
        </section>
        <p class="font-weight-note">
          可变字体支持连续字重；静态字体的粗细效果取决于字体本身。
        </p>
      </div>
      <section class="font-library" aria-label="已导入字体">
        <header>
          <div>
            <h4>
              我的字体库 <span>{{ fontLibrary.fonts.length }}</span>
            </h4>
            <p>支持 TTF、OTF、TTC，单个文件最多 128 MB。导入后保存在软件中。</p>
          </div>
        </header>
        <TransitionGroup
          v-if="fontLibrary.fonts.length"
          name="font-list"
          tag="ul"
          class="font-library-list"
          ><li v-for="font in fontLibrary.fonts" :key="font.id">
            <div class="font-library-glyph" aria-hidden="true">Aa</div>
            <div class="font-library-copy">
              <strong :title="font.name">{{ font.name }}</strong
              ><small
                >{{ font.format }} · {{ size(font.size_bytes)
                }}<span v-if="font.weight_range">
                  · 可变字重 {{ font.weight_range[0] }}–{{
                    font.weight_range[1]
                  }}</span
                ></small
              >
            </div>
            <div class="font-library-badges">
              <span v-if="appSettings.value.typography.body_font_id === font.id"
                >正文</span
              ><span
                v-if="appSettings.value.typography.title_font_id === font.id"
                >标题</span
              >
            </div>
            <div v-if="pendingDelete === font.id" class="font-delete-confirm">
              <span>删除后使用默认字体</span
              ><button
                class="quiet-button"
                :disabled="busy"
                @click="pendingDelete = null"
              >
                取消</button
              ><button
                class="quiet-button font-delete-button"
                :disabled="busy || loadingFace"
                @click="remove(font.id)"
              >
                删除
              </button>
            </div>
            <button
              v-else
              class="icon-button"
              :aria-label="`删除字体 ${font.name}`"
              :disabled="busy || loadingFace"
              @click="pendingDelete = font.id"
            >
              <PreviewIcon name="trash" :size="17" />
            </button></li
        ></TransitionGroup>
        <div v-else class="font-library-empty">
          <PreviewIcon name="font" :size="25" />
          <div>
            <strong>收藏你喜欢的字体</strong>
            <p>从一份字体文件开始，为展厅换一种书写方式。</p>
          </div>
        </div>
      </section>
      <p v-if="error" class="preference-error" role="alert">{{ error }}</p>
      <footer class="font-actions">
        <button
          class="quiet-button"
          :disabled="busy || loadingFace || !appSettings.loaded"
          @click="restore"
        >
          <PreviewIcon name="reset" :size="16" />恢复默认</button
        ><span v-if="dirty" class="font-unsaved">调整尚未保存</span
        ><button
          class="primary-button"
          :disabled="busy || loadingFace || !appSettings.loaded"
          @click="save"
        >
          {{ busy ? '正在保存…' : '保存字体设置' }}
        </button>
      </footer>
    </div>
  </SettingsSection>
</template>
<style scoped>
.font-settings {
  padding: 24px !important;
}
.font-panel-heading {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 20px;
  margin-bottom: 22px;
}
.font-panel-heading h3 {
  font-size: calc(20px * var(--font-scale, 1));
  font-weight: clamp(100, calc(500 + var(--title-font-weight, 500) - 500), 900);
  font-family: var(--font-display);
  margin: 7px 0;
}
.font-panel-heading p {
  font-size: calc(12px * var(--font-scale, 1));
  color: var(--muted);
  line-height: 1.8;
}
.font-import {
  display: flex;
  gap: 7px;
  align-items: center;
  flex-shrink: 0;
}
.font-preview {
  position: relative;
  isolation: isolate;
  overflow: hidden;
  padding: 22px 26px;
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  background: linear-gradient(130deg, var(--accent-wash), var(--surface));
  min-height: 255px;
}
.font-preview-meta {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  font-size: calc(11px * var(--font-scale, 1));
  color: var(--muted);
  position: relative;
  z-index: 1;
}
.font-preview-meta > span:last-child {
  display: flex;
  align-items: center;
  gap: 9px;
}
.font-preview-meta i {
  width: 3px;
  height: 3px;
  border-radius: 50%;
  background: var(--subtle);
}
.font-preview-sample {
  position: relative;
  z-index: 1;
  padding-top: 24px;
}
.font-preview-title {
  font-size: calc(30px * var(--font-scale, 1));
  font-weight: var(--title-font-weight);
  line-height: 1.55;
  margin-bottom: 14px;
  overflow-wrap: anywhere;
}
.font-preview-body {
  font-size: calc(14px * var(--font-scale, 1));
  font-weight: var(--body-font-weight);
  line-height: 1.9;
  color: var(--text);
}
.font-preview-alphabet {
  font-size: calc(12px * var(--font-scale, 1));
  font-weight: var(--body-font-weight);
  color: var(--muted);
  margin-top: 14px;
  letter-spacing: 0.05em;
}
.font-preview-decoration {
  position: absolute;
  right: -9px;
  bottom: -35px;
  font-family: var(--font-display);
  font-size: calc(165px * var(--font-scale, 1));
  line-height: 1;
  color: var(--accent);
  opacity: 0.055;
  z-index: 0;
  pointer-events: none;
}
.font-controls {
  margin-block: 24px;
}
.font-role-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 16px;
}
.font-role {
  min-width: 0;
  padding: 18px;
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  background: var(--surface);
}
.font-role header {
  display: flex;
  align-items: center;
  gap: 12px;
  margin-bottom: 16px;
}
.font-role h4 {
  font-size: calc(14px * var(--font-scale, 1));
  font-weight: clamp(100, calc(500 + var(--title-font-weight, 500) - 500), 900);
}
.font-role header p {
  font-size: calc(11px * var(--font-scale, 1));
  line-height: 1.6;
  color: var(--muted);
  margin-top: 4px;
}
.font-role-mark {
  display: grid;
  place-items: center;
  width: 42px;
  height: 42px;
  border-radius: 13px;
  font-family: var(--font-display);
  font-size: calc(22px * var(--font-scale, 1));
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
}
.font-slider {
  display: grid;
  gap: 5px;
  margin-top: 17px;
}
.font-slider > span {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: calc(12px * var(--font-scale, 1));
  font-weight: clamp(100, calc(500 + var(--body-font-weight, 400) - 400), 900);
}
.font-slider output {
  min-width: 48px;
  padding: 4px 7px;
  border-radius: 7px;
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
  text-align: center;
  font-size: calc(11px * var(--font-scale, 1));
  font-variant-numeric: tabular-nums;
}
.font-controls .font-slider input[type='range'] {
  appearance: none;
  padding: 0;
  border: 0;
  border-radius: 0;
  height: 36px;
  min-height: 36px;
  background: transparent;
  cursor: pointer;
}
.font-slider input::-webkit-slider-runnable-track {
  height: 5px;
  border-radius: 99px;
  background: linear-gradient(
    to right,
    var(--accent) 0 var(--range-progress),
    var(--border-strong) var(--range-progress) 100%
  );
}
.font-slider input::-webkit-slider-thumb {
  appearance: none;
  width: 18px;
  height: 18px;
  margin-top: -6.5px;
  border: 3px solid var(--surface);
  border-radius: 50%;
  background: var(--accent);
  box-shadow:
    0 0 0 1px var(--accent),
    0 3px 8px rgb(var(--shadow-ink) / 15%);
  transition: transform var(--micro-duration) var(--ease-standard);
}
.font-slider input:hover::-webkit-slider-thumb {
  transform: scale(1.12);
}
.font-slider input:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
  border-radius: 8px;
}
.font-slider small {
  display: flex;
  justify-content: space-between;
  font-size: calc(10px * var(--font-scale, 1));
  color: var(--subtle);
}
.font-scale {
  padding: 18px;
  margin-top: 16px;
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
}
.font-scale .font-slider {
  margin: 0;
}
.font-scale-presets {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 8px;
  margin-top: 10px;
}
.font-scale-presets button {
  padding: 9px 6px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--surface);
  color: var(--muted);
  font-size: calc(11px * var(--font-scale, 1));
  transition:
    background var(--micro-duration),
    border-color var(--micro-duration),
    transform var(--micro-duration);
}
.font-scale-presets button span {
  margin-left: 5px;
  opacity: 0.7;
}
.font-scale-presets button.active {
  border-color: var(--accent);
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
}
.font-scale-presets button:hover {
  transform: translateY(-2px);
}
.font-weight-note {
  font-size: calc(11px * var(--font-scale, 1));
  color: var(--muted);
  line-height: 1.8;
  margin-top: 12px;
}
.font-library {
  border-top: 1px solid var(--border);
  padding-top: 22px;
}
.font-library h4 {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: calc(13px * var(--font-scale, 1));
  font-weight: clamp(100, calc(500 + var(--title-font-weight, 500) - 500), 900);
}
.font-library h4 span {
  display: grid;
  place-items: center;
  min-width: 21px;
  height: 21px;
  font-size: calc(10px * var(--font-scale, 1));
  color: var(--accent-ink, var(--accent));
  background: var(--accent-wash);
  border-radius: 6px;
}
.font-library header p {
  font-size: calc(11px * var(--font-scale, 1));
  color: var(--muted);
  line-height: 1.8;
  margin-top: 6px;
}
.font-library-list {
  display: grid;
  gap: 8px;
  padding: 0;
  margin-top: 16px;
  list-style: none;
  max-height: 340px;
  overflow: auto;
}
.font-library-list li {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 10px 12px;
  border: 1px solid var(--border);
  border-radius: 12px;
  background: var(--surface);
}
.font-library-glyph {
  display: grid;
  place-items: center;
  width: 40px;
  height: 40px;
  flex-shrink: 0;
  background: var(--accent-wash);
  border-radius: 10px;
  font-family: var(--font-display);
  font-size: calc(20px * var(--font-scale, 1));
  color: var(--accent-ink, var(--accent));
}
.font-library-copy {
  flex: 1;
  min-width: 0;
}
.font-library-copy strong {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: calc(12px * var(--font-scale, 1));
  font-weight: clamp(100, calc(500 + var(--body-font-weight, 400) - 400), 900);
}
.font-library-copy small {
  display: block;
  color: var(--muted);
  font-size: calc(10px * var(--font-scale, 1));
  line-height: 1.7;
  margin-top: 3px;
}
.font-library-badges {
  display: flex;
  gap: 4px;
}
.font-library-badges span {
  padding: 3px 5px;
  font-size: calc(9px * var(--font-scale, 1));
  border-radius: 5px;
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
}
.font-delete-confirm {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: 5px;
}
.font-delete-confirm span {
  font-size: calc(10px * var(--font-scale, 1));
  color: var(--muted);
}
.font-delete-confirm button {
  min-height: 36px;
  padding: 6px 8px;
  font-size: calc(11px * var(--font-scale, 1));
}
.font-delete-button {
  color: var(--danger);
}
.font-library-empty {
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 22px 18px;
  margin-top: 16px;
  border: 1px dashed var(--border-strong);
  border-radius: var(--radius-lg);
  color: var(--muted);
  background: var(--accent-wash);
}
.font-library-empty > svg {
  color: var(--accent-ink, var(--accent));
}
.font-library-empty strong {
  font-size: calc(12px * var(--font-scale, 1));
  font-weight: clamp(100, calc(500 + var(--body-font-weight, 400) - 400), 900);
  color: var(--text);
}
.font-library-empty p {
  font-size: calc(11px * var(--font-scale, 1));
  line-height: 1.8;
  margin-top: 4px;
}
.font-actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 12px;
  justify-content: space-between;
  margin-top: 22px;
  padding-top: 20px;
  border-top: 1px solid var(--border);
}
.font-actions > .quiet-button {
  display: flex;
  gap: 7px;
  align-items: center;
}
.font-unsaved {
  font-size: calc(11px * var(--font-scale, 1));
  color: var(--muted);
  margin-left: auto;
}
.font-sample-enter-active,
.font-sample-leave-active {
  transition:
    opacity var(--micro-duration),
    transform var(--micro-duration) var(--ease-standard);
}
.font-sample-enter-from {
  opacity: 0;
  transform: translateY(5px);
}
.font-sample-leave-to {
  opacity: 0;
  transform: translateY(-4px);
}
.font-list-enter-active,
.font-list-leave-active,
.font-list-move {
  transition:
    opacity var(--feedback-duration),
    transform var(--feedback-duration) var(--ease-standard);
}
.font-list-enter-from,
.font-list-leave-to {
  opacity: 0;
  transform: translateY(6px);
}
:root[data-motion='reduced']
  :is(
    .font-sample-enter-active,
    .font-sample-leave-active,
    .font-list-enter-active,
    .font-list-leave-active,
    .font-list-move,
    .font-scale-presets button
  ) {
  transition: none;
  transform: none;
}
@media (prefers-reduced-motion: reduce) {
  .font-sample-enter-active,
  .font-sample-leave-active,
  .font-list-enter-active,
  .font-list-leave-active,
  .font-list-move {
    transition: none;
    transform: none;
  }
}
@media (max-width: 850px) {
  .font-role-grid {
    grid-template-columns: 1fr;
  }
}
@media (max-width: 600px) {
  .font-settings {
    padding: 18px !important;
  }
  .font-panel-heading {
    align-items: flex-start;
    flex-wrap: wrap;
    gap: 12px;
  }
  .font-preview {
    padding: 18px;
  }
  .font-scale-presets {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .font-library-list li {
    flex-wrap: wrap;
  }
  .font-delete-confirm {
    width: 100%;
  }
}
</style>
