import { reactive } from 'vue';
import { convertFileSrc } from '@tauri-apps/api/core';
import { api, desktop } from './library';
import { appSettings } from './settings';
import type { UserFont } from '../types/fonts';

export const fontLibrary = reactive({
  fonts: [] as UserFont[],
  loaded: !desktop,
  ready: new Set<string>(),
  failures: {} as Record<string, string>,
});
const faces = new Map<string, FontFace>();
const pending = new Map<string, Promise<void>>();
const previewSources = new Map<string, string>();
let loading: Promise<void> | undefined;
export const fontFamily = (id: string) => `NekoFont_${id}`;
export function loadFonts(): Promise<void> {
  if (!desktop || fontLibrary.loaded) return Promise.resolve();
  return (loading ??= api('list_fonts', {})
    .then((fonts) => {
      fontLibrary.fonts = fonts;
      fontLibrary.loaded = true;
    })
    .finally(() => {
      loading = undefined;
    }));
}
export async function ensureFont(id: string | null): Promise<void> {
  if (!id || fontLibrary.ready.has(id)) return;
  if (pending.has(id)) return pending.get(id);
  await loadFonts();
  if (fontLibrary.ready.has(id)) return;
  if (pending.has(id)) return pending.get(id);
  const font = fontLibrary.fonts.find((f) => f.id === id);
  if (!font) throw new Error('所选字体暂时不可用，已使用默认字体。');
  const source = desktop
    ? convertFileSrc(font.filename, 'userfont')
    : previewSources.get(id);
  if (!source) throw new Error('字体来源已不可用，请重新导入。');
  const task = Promise.resolve()
    .then(async () => {
      try {
        const face = new FontFace(fontFamily(id), `url("${source}")`, {
          weight: font.weight_range?.join(' ') ?? String(font.weight),
          display: 'swap',
        });
        await face.load();
        if (!fontLibrary.fonts.some((entry) => entry.id === id)) return;
        document.fonts.add(face);
        faces.set(id, face);
        fontLibrary.ready.add(id);
        delete fontLibrary.failures[id];
      } catch {
        const message = `“${font.name}”加载失败，请选择其他字体或重新导入。`;
        fontLibrary.failures[id] = message;
        throw new Error(message);
      }
    })
    .finally(() => {
      pending.delete(id);
    });
  pending.set(id, task);
  return task;
}
export async function importFontPath(path: string) {
  fontLibrary.fonts = await api('import_font', { path });
  fontLibrary.loaded = true;
  for (const id of new Set([
    appSettings.value.typography.body_font_id,
    appSettings.value.typography.title_font_id,
  ])) {
    if (id && fontLibrary.fonts.some((font) => font.id === id))
      await ensureFont(id);
  }
}
export async function importPreviewFont(file: File) {
  if (!/\.(ttf|otf)$/i.test(file.name))
    throw new Error('预览支持 TTF、OTF；字体集合请在桌面版导入。');
  if (file.size > 128 * 1024 * 1024)
    throw new Error('单个字体不能超过 128 MB。');
  const bytes = await file.arrayBuffer();
  const hash = await crypto.subtle.digest('SHA-256', bytes);
  const id = Array.from(new Uint8Array(hash), (b) =>
    b.toString(16).padStart(2, '0'),
  ).join('');
  if (fontLibrary.fonts.some((f) => f.id === id)) return;
  const url = URL.createObjectURL(file);
  const format = file.name.toLowerCase().endsWith('.otf') ? 'otf' : 'ttf';
  const font: UserFont = {
    id,
    filename: `${id}.${format}`,
    name: file.name.replace(/\.[^.]+$/, ''),
    family: file.name.replace(/\.[^.]+$/, ''),
    format: format.toUpperCase(),
    weight: 400,
    weight_range: null,
    size_bytes: file.size,
    imported_at: new Date().toISOString(),
  };
  previewSources.set(id, url);
  fontLibrary.fonts.push(font);
  try {
    await ensureFont(id);
  } catch (error) {
    fontLibrary.fonts = fontLibrary.fonts.filter((f) => f.id !== id);
    previewSources.delete(id);
    URL.revokeObjectURL(url);
    throw error;
  }
}
export async function deleteFont(id: string) {
  if (desktop) {
    const result = await api('delete_font', { id, confirmed: true });
    fontLibrary.fonts = result.fonts;
    appSettings.value = { ...appSettings.value, typography: result.typography };
  } else {
    fontLibrary.fonts = fontLibrary.fonts.filter((f) => f.id !== id);
    const typography = { ...appSettings.value.typography };
    if (typography.body_font_id === id) typography.body_font_id = null;
    if (typography.title_font_id === id) typography.title_font_id = null;
    appSettings.value = { ...appSettings.value, typography };
  }
  const face = faces.get(id);
  if (face) document.fonts.delete(face);
  faces.delete(id);
  fontLibrary.ready.delete(id);
  delete fontLibrary.failures[id];
  const url = previewSources.get(id);
  if (url) URL.revokeObjectURL(url);
  previewSources.delete(id);
}
