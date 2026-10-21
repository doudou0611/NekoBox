import { appSettings, loadAppSettings } from '../stores/settings';
import { ensureFont } from '../stores/fonts';
import { applyTypography } from '../composables/useTypography';

/** Prepare only selected faces before mounting text; never wait on unrelated startup work. */
export async function prepareStartupTypography(
  timeoutMs = 3000,
): Promise<string | null> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const preparation = (async () => {
    try {
      await loadAppSettings();
      const config = appSettings.value.typography;
      const ids = [
        ...new Set(
          [config.body_font_id, config.title_font_id].filter(
            (id): id is string => !!id,
          ),
        ),
      ];
      const results = await Promise.allSettled(ids.map((id) => ensureFont(id)));
      applyTypography();
      return results.some((result) => result.status === 'rejected')
        ? '部分字体未能加载，已使用默认字体回退。'
        : null;
    } catch {
      return '字体设置暂时无法读取，已使用默认字体。';
    }
  })();
  try {
    return await Promise.race([
      preparation,
      new Promise<string>((resolve) => {
        timer = setTimeout(
          () => resolve('字体准备较慢，已先打开界面，将在就绪后应用。'),
          timeoutMs,
        );
      }),
    ]);
  } finally {
    clearTimeout(timer);
  }
}
