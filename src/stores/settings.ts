import { reactive } from 'vue';
import { api, desktop } from './library';
import { DEFAULT_SETTINGS, type AppSettings } from '../types/settings';
import { DEFAULT_TYPOGRAPHY } from '../types/fonts';
import { titlePreferences } from '../services/titlePreferences';

function normalized(value: Partial<AppSettings>): AppSettings {
  return {
    ...DEFAULT_SETTINGS,
    ...value,
    startup_page:
      value.startup_page === 'showroom'
        ? 'home'
        : (value.startup_page ?? DEFAULT_SETTINGS.startup_page),
    detail_layout: value.detail_layout === 'cover' ? 'cover' : 'poster',
    typography: { ...DEFAULT_TYPOGRAPHY, ...value.typography },
  };
}

function publish(value: AppSettings) {
  appSettings.value = value;
  titlePreferences.primary = value.primary_title_language;
  titlePreferences.secondary = value.secondary_title_language;
  titlePreferences.loaded = true;
}

export const appSettings = reactive({
  value: normalized(DEFAULT_SETTINGS),
  loaded: !desktop,
});
let loading: Promise<void> | undefined;
export function loadAppSettings(): Promise<void> {
  if (!desktop || appSettings.loaded) return Promise.resolve();
  return (loading ??= api('get_app_settings', {})
    .then((value) => {
      publish(normalized(value));
      appSettings.loaded = true;
    })
    .catch((error) => {
      titlePreferences.loaded = true;
      throw error;
    })
    .finally(() => {
      loading = undefined;
    }));
}
let saving: Promise<unknown> = Promise.resolve();
export async function saveAppSettings(
  value: AppSettings,
  keys: (keyof AppSettings)[] = Object.keys(value) as (keyof AppSettings)[],
) {
  const operation = saving
    .catch(() => {})
    .then(async () => {
      const next = { ...appSettings.value };
      for (const key of keys) Object.assign(next, { [key]: value[key] });
      const saved = desktop
        ? await api('save_app_settings', next)
        : JSON.parse(JSON.stringify(next));
      publish(normalized(saved));
      return appSettings.value;
    });
  saving = operation;
  return operation;
}
