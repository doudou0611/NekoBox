import { reactive } from 'vue';
import { api, desktop } from './library';
import {
  metadataProviders,
  type MetadataProvider,
} from '../services/metadataScraper';
import type { MetadataConfig, MetadataField } from '../services/metadataPolicy';
import { normalizeBackgroundArt } from '../services/metadataPolicy';
export interface MetadataSource {
  provider: MetadataProvider;
  enabled: boolean;
}
export const metadataSources = reactive<MetadataConfig & { loaded: boolean }>({
  sources: ['kun', 'hikarinagi', 'ymgal', 'vndb', 'bangumi'].map(
    (provider) => ({
      provider: provider as MetadataProvider,
      enabled: provider === 'hikarinagi',
    }),
  ),
  scraper: 'mixed',
  field_orders: {},
  source_timeouts: {},
  background_art: normalizeBackgroundArt(),
  loaded: false,
});
export function normalizeMetadataConfig(
  saved: Partial<MetadataConfig>,
): MetadataConfig {
  const sources = Array.isArray(saved.sources)
    ? saved.sources
        .filter(
          (s, i, all) =>
            metadataProviders.includes(s.provider) &&
            typeof s.enabled === 'boolean' &&
            all.findIndex((v) => v.provider === s.provider) === i,
        )
        .map((s) => ({ ...s }))
    : [];
  for (const provider of [
    'hikarinagi',
    'bangumi',
    'vndb',
    'ymgal',
    'kun',
  ] as MetadataProvider[]) {
    if (!sources.some((s) => s.provider === provider))
      sources.push({ provider, enabled: false });
  }
  if (!sources.some((s) => s.enabled)) sources[0]!.enabled = true;
  return {
    sources,
    scraper: saved.scraper ?? 'mixed',
    field_orders: saved.field_orders ?? {},
    source_timeouts: saved.source_timeouts ?? {},
    background_art: normalizeBackgroundArt(saved.background_art),
  };
}
function apply(config: MetadataConfig) {
  metadataSources.sources = config.sources;
  metadataSources.scraper = config.scraper;
  metadataSources.field_orders = config.field_orders;
  metadataSources.source_timeouts = config.source_timeouts;
  metadataSources.background_art = normalizeBackgroundArt(
    config.background_art,
  );
}
export async function loadMetadataSources() {
  if (desktop)
    apply(normalizeMetadataConfig(await api('get_metadata_sources', {})));
  else {
    try {
      const saved = JSON.parse(
        localStorage.getItem('galgame.preview.sources') || 'null',
      );
      if (saved)
        apply(
          normalizeMetadataConfig(
            Array.isArray(saved) ? { sources: saved } : saved,
          ),
        );
    } catch {
      /* Optional preview preferences. */
    }
  }
  metadataSources.loaded = true;
}
export async function saveMetadataConfig(config: MetadataConfig) {
  config = {
    ...config,
    background_art: normalizeBackgroundArt(
      config.background_art ?? metadataSources.background_art,
    ),
  };
  if (!config.sources.some((s) => s.enabled))
    throw new Error('至少启用一个刮削源。');
  if (
    config.scraper !== 'mixed' &&
    !config.sources.some((s) => s.provider === config.scraper && s.enabled)
  )
    throw new Error('请先启用所选刮削器。');
  if (desktop) await api('save_metadata_sources', config);
  else localStorage.setItem('galgame.preview.sources', JSON.stringify(config));
  apply(config);
}
export async function saveMetadataSources(sources: MetadataSource[]) {
  return saveMetadataConfig({ ...metadataConfig(), sources });
}
export function metadataConfig(): MetadataConfig {
  return {
    sources: metadataSources.sources.map((s) => ({ ...s })),
    scraper: metadataSources.scraper,
    source_timeouts: { ...metadataSources.source_timeouts },
    background_art: normalizeBackgroundArt(metadataSources.background_art),
    field_orders: Object.fromEntries(
      Object.entries(metadataSources.field_orders).map(([f, o]) => [f, [...o]]),
    ) as Partial<Record<MetadataField, MetadataProvider[]>>,
  };
}
