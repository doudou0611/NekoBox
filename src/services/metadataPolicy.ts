import type { MetadataProvider } from './metadataScraper';
export const providerLabels: Record<MetadataProvider, string> = {
  hikarinagi: 'Hikarinagi',
  bangumi: 'Bangumi',
  vndb: 'VNDB',
  ymgal: '月幕 Galgame',
};
export const metadataFields = [
  { key: 'title', label: '作品标题', group: '文字资料' },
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
export interface MetadataConfig {
  sources: { provider: MetadataProvider; enabled: boolean }[];
  scraper: 'mixed' | MetadataProvider;
  source_timeouts: Partial<Record<MetadataProvider, number>>;
  field_orders: Partial<Record<MetadataField, MetadataProvider[]>>;
}
/** Supported data only: unavailable fields fall back to the next source. */
export const fieldProviders: Record<MetadataField, MetadataProvider[]> = {
  title: ['hikarinagi', 'bangumi', 'ymgal', 'vndb'],
  title_zh: ['hikarinagi', 'bangumi', 'ymgal', 'vndb'],
  title_en: ['hikarinagi', 'vndb'],
  description: ['hikarinagi', 'bangumi', 'ymgal', 'vndb'],
  tags: ['hikarinagi', 'bangumi', 'vndb'],
  cover: ['hikarinagi', 'bangumi', 'ymgal', 'vndb'],
  developer: ['hikarinagi', 'bangumi', 'ymgal', 'vndb'],
  publisher: ['bangumi', 'vndb'],
  release_date: ['hikarinagi', 'bangumi', 'ymgal', 'vndb'],
  rating: ['bangumi', 'vndb', 'hikarinagi'],
  expected_play_time: ['vndb'],
  engine: ['vndb', 'bangumi'],
  characters: ['ymgal', 'bangumi', 'vndb'],
  staff: ['ymgal', 'bangumi', 'vndb'],
};
export function effectiveOrder(config: MetadataConfig, field: MetadataField) {
  return (config.field_orders[field] ?? config.sources.map((s) => s.provider))
    .filter((p) => config.sources.some((s) => s.provider === p && s.enabled))
    .filter((p) => config.scraper === 'mixed' || p === config.scraper);
}
