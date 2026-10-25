import type { MetadataProvider } from './metadataScraper';
export const providerLabels: Record<MetadataProvider, string> = {
  hikarinagi: 'Hikarinagi',
  bangumi: 'Bangumi',
  vndb: 'VNDB',
  ymgal: '月幕 Galgame',
  kun: '鲲 Galgame',
};
export type ManualSourceChoice = MetadataProvider | 'mixed';
export function manualSourceOptions(
  sources: { provider: MetadataProvider; enabled: boolean }[],
) {
  return [
    { value: 'mixed' as const, label: 'Mixed · 源', icon: 'shuffle' },
    ...sources.map((source) => ({
      value: source.provider,
      label: `${providerLabels[source.provider]}${source.enabled ? '' : ' · 已关闭'}`,
      icon: 'search',
    })),
  ];
}
export const metadataFields = [
  { key: 'title_ja', label: '日文标题', group: '文字资料' },
  { key: 'title_zh', label: '中文标题', group: '文字资料' },
  { key: 'title_en', label: '英文标题', group: '文字资料' },
  { key: 'description', label: '简介', group: '文字资料' },
  { key: 'tags', label: '标签', group: '文字资料' },
  { key: 'cover', label: '封面', group: '作品信息' },
  { key: 'developer', label: '开发商', group: '作品信息' },
  { key: 'publisher', label: '发行商', group: '作品信息' },
  { key: 'release_date', label: '发行日期', group: '作品信息' },
  { key: 'rating', label: '来源评分', group: '作品信息' },
  { key: 'expected_play_time', label: '预计游玩时长', group: '更多资料' },
  { key: 'engine', label: '游戏引擎', group: '更多资料' },
  { key: 'characters', label: '角色', group: '更多资料' },
  { key: 'staff', label: '制作人员', group: '更多资料' },
] as const;
export type MetadataField = (typeof metadataFields)[number]['key'];
export const backgroundSourceLabels = {
  potatovn: 'PotatoVN',
  steam: 'Steam',
  kun: '鲲 Galgame',
};
export type BackgroundArtSource = keyof typeof backgroundSourceLabels;
export const DEFAULT_BACKGROUND_SOURCES: BackgroundArtSource[] = [
  'potatovn',
  'steam',
  'kun',
];
export interface BackgroundArtPolicy {
  version?: number;
  cache_on_scrape: boolean;
  sources: BackgroundArtSource[];
}
export function normalizeBackgroundArt(
  value?: Partial<BackgroundArtPolicy>,
): BackgroundArtPolicy {
  let sources = value?.sources
    ? value.sources.filter(
        (source, i, all) =>
          Object.hasOwn(backgroundSourceLabels, source) &&
          all.indexOf(source) === i,
      )
    : [...DEFAULT_BACKGROUND_SOURCES];
  if ((value?.version ?? 1) < 2 && sources.join(',') === 'steam,kun')
    sources = [...DEFAULT_BACKGROUND_SOURCES];
  return {
    version: 2,
    cache_on_scrape: value?.cache_on_scrape ?? true,
    sources,
  };
}
export interface MetadataConfig {
  sources: { provider: MetadataProvider; enabled: boolean }[];
  scraper: 'mixed' | MetadataProvider;
  source_timeouts: Partial<Record<MetadataProvider, number>>;
  field_orders: Partial<Record<MetadataField, MetadataProvider[]>>;
  background_art?: BackgroundArtPolicy;
}
/** Supported data only: unavailable fields fall back to the next source. */
export const fieldProviders: Record<MetadataField, MetadataProvider[]> = {
  title_ja: ['hikarinagi', 'bangumi', 'ymgal', 'vndb', 'kun'],
  title_zh: ['hikarinagi', 'bangumi', 'ymgal', 'vndb', 'kun'],
  title_en: ['hikarinagi', 'vndb', 'kun'],
  description: ['hikarinagi', 'bangumi', 'ymgal', 'vndb', 'kun'],
  tags: ['hikarinagi', 'bangumi', 'vndb', 'kun'],
  cover: ['hikarinagi', 'bangumi', 'ymgal', 'vndb', 'kun'],
  developer: ['hikarinagi', 'bangumi', 'ymgal', 'vndb', 'kun'],
  publisher: ['bangumi', 'vndb', 'kun'],
  release_date: ['hikarinagi', 'bangumi', 'ymgal', 'vndb', 'kun'],
  rating: ['bangumi', 'vndb', 'hikarinagi', 'kun'],
  expected_play_time: ['vndb', 'kun'],
  engine: ['vndb', 'bangumi', 'kun'],
  characters: ['ymgal', 'bangumi', 'vndb', 'kun'],
  staff: ['ymgal', 'bangumi', 'vndb', 'kun'],
};
export function effectiveOrder(config: MetadataConfig, field: MetadataField) {
  return (config.field_orders[field] ?? config.sources.map((s) => s.provider))
    .filter((p) => config.sources.some((s) => s.provider === p && s.enabled))
    .filter((p) => config.scraper === 'mixed' || p === config.scraper);
}
