import { onMounted, watch, watchEffect } from 'vue';
import { appSettings, loadAppSettings } from '../stores/settings';
import {
  ensureFont,
  fontFamily,
  fontLibrary,
  loadFonts,
} from '../stores/fonts';
import { DEFAULT_TYPOGRAPHY } from '../types/fonts';
import { notify } from '../stores/library';

export const BODY_FALLBACK =
  "-apple-system, BlinkMacSystemFont, 'Segoe UI', 'PingFang SC', 'Microsoft YaHei UI', 'Microsoft YaHei', sans-serif";
export const TITLE_FALLBACK =
  "'Songti SC', 'STSong', 'SimSun', 'Times New Roman', serif";
export function selectedFamily(id: string | null, role: 'body' | 'title') {
  const fallback = role === 'body' ? BODY_FALLBACK : TITLE_FALLBACK;
  return id && fontLibrary.ready.has(id)
    ? `"${fontFamily(id)}", ${fallback}`
    : fallback;
}
export function useTypography() {
  onMounted(() => {
    void Promise.all([loadAppSettings(), loadFonts()]).catch(() =>
      notify('字体设置暂时无法读取，已使用默认字体。'),
    );
  });
  watch(
    [
      () => appSettings.value.typography?.body_font_id,
      () => appSettings.value.typography?.title_font_id,
      () => fontLibrary.loaded,
    ],
    ([body, title, loaded]) => {
      if (!loaded) return;
      for (const id of new Set([body, title])) {
        if (id)
          void ensureFont(id).catch((cause) =>
            notify(
              cause instanceof Error
                ? cause.message
                : '字体加载失败，已使用默认字体。',
            ),
          );
      }
    },
    { immediate: true },
  );
  watchEffect(applyTypography);
}

export function applyTypography() {
  const config = appSettings.value.typography ?? DEFAULT_TYPOGRAPHY;
  const root = document.documentElement;
  root.style.setProperty('--font-scale', String(config.text_scale / 100));
  root.style.setProperty('--body-font-weight', String(config.body_weight));
  root.style.setProperty('--title-font-weight', String(config.title_weight));
  for (const role of ['body', 'title'] as const) {
    const id = role === 'body' ? config.body_font_id : config.title_font_id;
    const variable = role === 'body' ? '--font-body' : '--font-display';
    if (id && fontLibrary.ready.has(id))
      root.style.setProperty(variable, selectedFamily(id, role));
    else root.style.removeProperty(variable);
  }
  root.dataset.typographyActive =
    config.body_font_id ||
    config.title_font_id ||
    config.body_weight !== 400 ||
    config.title_weight !== 500
      ? 'true'
      : 'false';
}
