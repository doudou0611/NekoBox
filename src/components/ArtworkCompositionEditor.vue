<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch, useId } from 'vue';
import HomeDialog from './home/HomeDialog.vue';
import PreviewIcon from './preview/PreviewIcon.vue';
import LandscapeArtwork from './LandscapeArtwork.vue';
import { appSettings } from '../stores/settings';
import {
  discardComposition,
  persistComposition,
  previewComposition,
} from '../stores/artworkComposition';
import {
  DEFAULT_COMPOSITION,
  normalizeComposition,
} from '../services/artworkComposition';
import {
  api,
  coverSource,
  desktop,
  errorText,
  notify,
} from '../stores/library';

defineOptions({ inheritAttrs: false });
const props = defineProps<{
  gameId: string;
  title: string;
  source: string;
  aspect: number;
  inline?: boolean;
}>();
const open = ref(false);
const saving = ref(false);
const importing = ref(false);
const fileInput = ref<HTMLInputElement>();
const modeName = useId();
let selectionRevision = 0;
const draft = ref({ ...DEFAULT_COMPOSITION });
const previewAspect = ref(2.5);
const failure = ref('');
const previewSource = computed(() =>
  draft.value.image ? coverSource(draft.value.image.path) : props.source,
);
const previewImageAspect = computed(
  () => draft.value.image?.aspect ?? props.aspect,
);
let owner = '';
const controls = [
  { key: 'x', label: '水平位置', min: 0, max: 100, step: 1 },
  { key: 'y', label: '垂直位置', min: 0, max: 100, step: 1 },
  { key: 'zoom', label: '画面缩放', min: 1, max: 2, step: 0.01 },
] as const;
const modes = [
  {
    value: 'height',
    label: '按高度缩放',
    description: '高度贴合，宽度不足时补柔和背景',
  },
  {
    value: 'width',
    label: '按宽度缩放',
    description: '宽度贴合，保留完整横向画面',
  },
  {
    value: 'contain',
    label: '完整显示',
    description: '等比缩放，完整保留图片内容',
  },
  {
    value: 'cover',
    label: '全屏铺满',
    description: '等比填满展示区，允许裁去边缘',
  },
  {
    value: 'stretch',
    label: '拉伸铺满',
    description: '铺满展示区，图片比例可能改变',
  },
] as const;
const caption = computed(
  () =>
    (modes.find((mode) => mode.value === draft.value.fit)?.description ??
      modes[0].description) +
    (draft.value.zoom > 1 ? '；放大后可继续调整构图。' : '。'),
);
const adjustable = computed(() => {
  const ratio = previewAspect.value / previewImageAspect.value;
  const height =
    draft.value.fit === 'width'
      ? ratio
      : draft.value.fit === 'contain'
        ? Math.min(1, ratio)
        : draft.value.fit === 'cover'
          ? Math.max(1, ratio)
          : 1;
  const width = draft.value.fit === 'stretch' ? 1 : height / ratio;
  return {
    x: Math.abs(width * draft.value.zoom - 1) > 0.001,
    y: Math.abs(height * draft.value.zoom - 1) > 0.001,
  };
});
function begin(event: MouseEvent) {
  selectionRevision++;
  saving.value = false;
  importing.value = false;
  owner = props.gameId;
  const button = event.currentTarget as HTMLElement;
  const scene =
    button.closest('.showroom-scene,.cover-story-hero') ??
    button.closest('.showroom-page')?.querySelector('.showroom-scene');
  if (scene) {
    const rect = scene.getBoundingClientRect();
    previewAspect.value = rect.width / rect.height;
  }
  draft.value = normalizeComposition(
    appSettings.value.artwork_compositions[owner],
  );
  failure.value = '';
  open.value = true;
  previewComposition(owner, draft.value);
}
function close() {
  if (saving.value) return;
  selectionRevision++;
  importing.value = false;
  discardComposition(owner);
  open.value = false;
}
watch(
  draft,
  (value) => {
    if (open.value) previewComposition(owner, value);
  },
  { deep: true },
);
watch(
  () => props.gameId,
  () => {
    selectionRevision++;
    discardComposition(owner);
    open.value = false;
    saving.value = false;
    importing.value = false;
  },
);
onBeforeUnmount(() => {
  selectionRevision++;
  discardComposition(owner);
});
async function importImage(file?: File) {
  if (saving.value || importing.value) return;
  const revision = ++selectionRevision;
  const id = owner;
  const current = () =>
    open.value && id === props.gameId && revision === selectionRevision;
  importing.value = true;
  failure.value = '';
  try {
    let image: { path: string; aspect: number };
    if (desktop) {
      const { open } = await import('@tauri-apps/plugin-dialog');
      const path = await open({
        multiple: false,
        filters: [
          {
            name: '背景图片',
            extensions: ['png', 'jpg', 'jpeg', 'webp', 'gif'],
          },
        ],
      });
      if (typeof path !== 'string' || !current()) return;
      image = await api('import_showroom_image', { game_id: id, path });
    } else {
      if (!file) return;
      if (
        file.size > 32 * 1024 * 1024 ||
        !/^image\/(png|jpeg|webp|gif)$/.test(file.type)
      )
        throw Error('请选择不超过 32 MiB 的 PNG、JPEG、WebP 或 GIF 图片。');
      const path = await new Promise<string>((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(String(reader.result));
        reader.onerror = () => reject(Error('图片读取失败。'));
        reader.readAsDataURL(file);
      });
      image = { path, aspect: 1 };
    }
    const decoded = new Image();
    decoded.src = coverSource(image.path);
    await decoded.decode();
    const aspect = decoded.naturalWidth / decoded.naturalHeight;
    if (
      decoded.naturalWidth < 64 ||
      decoded.naturalHeight < 64 ||
      aspect < 0.1 ||
      aspect > 10
    )
      throw Error('图片尺寸过小或比例过于极端，请更换图片。');
    if (current())
      draft.value = {
        ...DEFAULT_COMPOSITION,
        image: { path: image.path, aspect },
      };
  } catch (error) {
    if (current()) failure.value = errorText(error);
  } finally {
    if (current()) {
      importing.value = false;
      if (fileInput.value) fileInput.value.value = '';
    }
  }
}
function chooseImage() {
  if (desktop) void importImage();
  else fileInput.value?.click();
}
async function save() {
  if (saving.value || importing.value) return;
  const id = owner;
  const revision = ++selectionRevision;
  const current = () =>
    open.value && id === props.gameId && revision === selectionRevision;
  saving.value = true;
  failure.value = '';
  try {
    await persistComposition(id, draft.value);
    if (current()) {
      open.value = false;
      notify('已保存此游戏的背景构图');
    }
  } catch (error) {
    if (current()) failure.value = errorText(error);
  } finally {
    if (revision === selectionRevision) saving.value = false;
  }
}
</script>
<template>
  <button
    v-bind="$attrs"
    type="button"
    class="artwork-compose-button secondary-button"
    :class="{ 'is-inline': inline }"
    aria-label="调整背景构图"
    title="调整背景构图"
    @click="begin"
  >
    <PreviewIcon name="tune" :size="18" />
  </button>
  <HomeDialog :open="open" title="调整背景构图" @close="close">
    <div class="composition-editor">
      <p class="composition-title">{{ title }}</p>
      <input
        ref="fileInput"
        type="file"
        hidden
        accept="image/png,image/jpeg,image/webp,image/gif"
        aria-label="导入背景图片"
        @change="importImage(($event.target as HTMLInputElement).files?.[0])"
      />
      <div
        class="composition-preview"
        :style="{ '--composition-preview-aspect': previewAspect }"
      >
        <LandscapeArtwork
          v-if="previewSource"
          :game-id="gameId"
          :source="previewSource"
          :aspect="previewImageAspect"
          :composition="draft"
        />
        <div class="composition-shade" />
      </div>
      <p class="composition-hint">{{ caption }}</p>
      <fieldset :disabled="saving || importing">
        <legend class="sr-only">此游戏的背景位置与缩放</legend>
        <div class="composition-image-actions">
          <button type="button" class="secondary-button" @click="chooseImage">
            {{ importing ? '正在导入…' : '导入背景图片' }}
          </button>
          <button
            v-if="draft.image"
            type="button"
            class="text-button"
            @click="draft = { ...DEFAULT_COMPOSITION }"
          >
            恢复自动背景
          </button>
          <span>{{
            draft.image ? '自定义图片 · 随软件保存' : '自动背景'
          }}</span>
        </div>
        <p class="composition-mode-label">图片展示方式</p>
        <div
          class="composition-modes"
          role="radiogroup"
          aria-label="图片展示方式"
        >
          <label v-for="mode in modes" :key="mode.value">
            <input
              v-model="draft.fit"
              type="radio"
              :name="modeName"
              :value="mode.value"
              :aria-label="mode.label"
            />
            <span
              ><strong>{{ mode.label }}</strong
              ><small>{{ mode.description }}</small></span
            >
          </label>
        </div>
        <div class="composition-anchors" role="group" aria-label="快速对齐">
          <button
            v-for="item in [
              { x: 0, label: '靠左' },
              { x: 50, label: '居中' },
              { x: 100, label: '靠右' },
            ]"
            :key="item.x"
            type="button"
            :aria-pressed="draft.x === item.x"
            :disabled="!adjustable.x"
            @click="draft.x = item.x"
          >
            {{ item.label }}
          </button>
        </div>
        <label
          v-for="control in controls"
          :key="control.key"
          class="composition-slider"
        >
          <span
            >{{ control.label
            }}<output
              >{{
                Math.round(
                  draft[control.key] * (control.key === 'zoom' ? 100 : 1),
                )
              }}{{ control.key === 'zoom' ? '%' : '' }}</output
            ></span
          >
          <input
            v-model.number="draft[control.key]"
            type="range"
            :aria-label="control.label"
            :min="control.min"
            :max="control.max"
            :step="control.step"
            :disabled="control.key !== 'zoom' && !adjustable[control.key]"
          />
        </label>
        <p class="composition-hint">
          首页、沉浸模式与封面详情页共用此设置。只改变显示构图，不裁改原图。
        </p>
        <p v-if="failure" class="composition-error" role="alert">
          {{ failure }}
        </p>
        <footer>
          <button
            type="button"
            class="text-button"
            @click="
              draft = {
                ...DEFAULT_COMPOSITION,
                ...(draft.image ? { image: draft.image } : {}),
              }
            "
          >
            <PreviewIcon name="reset" :size="15" />恢复默认
          </button>
          <button type="button" class="secondary-button" @click="close">
            取消
          </button>
          <button type="button" class="primary-button" @click="save">
            {{ saving ? '正在保存…' : '保存构图' }}
          </button>
        </footer>
      </fieldset>
    </div>
  </HomeDialog>
</template>
<style scoped>
.artwork-compose-button {
  position: absolute;
  right: 24px;
  bottom: 18px;
  z-index: 3;
  width: 42px;
  height: 42px;
  min-height: 42px;
  padding: 0;
  justify-content: center;
  border-radius: 50%;
  font-size: 12px;
  background: var(--surface-glass);
  backdrop-filter: blur(12px);
}
.artwork-compose-button.is-inline {
  position: static;
  flex-shrink: 0;
}
.composition-modes {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 8px;
  margin-bottom: 20px;
}
.composition-mode-label {
  font-size: var(--type-small);
  margin: 0 0 10px;
}
.composition-modes label {
  position: relative;
  cursor: pointer;
}
.composition-modes input {
  position: absolute;
  width: 1px;
  height: 1px;
  opacity: 0;
}
.composition-modes label > span {
  display: grid;
  gap: 5px;
  height: 100%;
  padding: 11px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  background: var(--surface-hover);
  transition:
    background 180ms ease,
    border-color 180ms ease;
}
.composition-modes strong {
  font-size: var(--type-small);
  font-weight: 500;
}
.composition-modes small {
  font-size: 10px;
  line-height: 1.6;
  color: var(--muted);
}
.composition-modes input:checked + span {
  background: var(--accent-wash);
  border-color: var(--accent);
  color: var(--accent-ink, var(--accent));
}
.composition-modes input:focus-visible + span {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
}
.composition-anchors button:disabled {
  opacity: 0.4;
  cursor: default;
}
.composition-title {
  margin: 0 0 14px;
  color: var(--muted);
  font-size: var(--type-small);
}
.composition-image-actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 10px;
  margin-bottom: 20px;
}
.composition-image-actions > span {
  color: var(--muted);
  font-size: 11px;
}
.composition-preview {
  position: relative;
  width: min(100%, calc(280px * var(--composition-preview-aspect)));
  aspect-ratio: var(--composition-preview-aspect);
  margin-inline: auto;
  overflow: hidden;
  border-radius: var(--radius-md);
  background: var(--background);
  border: 1px solid var(--border);
}
.composition-shade {
  position: absolute;
  inset: 0;
  background:
    linear-gradient(90deg, var(--surface), transparent 60%),
    linear-gradient(0deg, var(--surface), transparent 30%);
  pointer-events: none;
}
.composition-hint {
  color: var(--muted);
  font-size: 11px;
  line-height: 1.8;
  margin: 12px 0 18px;
}
fieldset {
  min-width: 0;
  border: 0;
  margin: 0;
  padding: 0;
}
.composition-anchors {
  display: flex;
  gap: 8px;
  margin-bottom: 20px;
}
.composition-anchors button {
  flex: 1;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  background: var(--surface-hover);
  color: var(--muted);
  padding: 8px;
  cursor: pointer;
  transition:
    background 180ms,
    color 180ms;
}
.composition-anchors button[aria-pressed='true'] {
  background: var(--accent-wash);
  color: var(--accent-ink, var(--accent));
  border-color: var(--accent);
}
.composition-slider {
  display: grid;
  gap: 10px;
  margin-bottom: 18px;
  font-size: var(--type-small);
}
.composition-slider > span {
  display: flex;
  justify-content: space-between;
}
output {
  color: var(--muted);
  font-variant-numeric: tabular-nums;
}
input {
  width: 100%;
  accent-color: var(--accent);
  cursor: pointer;
}
input:disabled {
  opacity: 0.4;
  cursor: default;
}
footer {
  display: flex;
  gap: 10px;
  align-items: center;
  flex-wrap: wrap;
}
footer .text-button {
  margin-right: auto;
  display: flex;
  align-items: center;
  gap: 6px;
}
.composition-error {
  color: var(--danger, var(--text));
  font-size: var(--type-small);
}
@media (max-width: 650px) {
  .artwork-compose-button {
    right: 14px;
    bottom: 14px;
  }
  .composition-modes {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}
@media (prefers-reduced-motion: reduce) {
  .composition-anchors button,
  .composition-modes label > span {
    transition: none;
  }
}
:global([data-motion='reduced']) .composition-anchors button {
  transition: none;
}
</style>
