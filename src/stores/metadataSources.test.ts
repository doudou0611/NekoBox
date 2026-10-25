import { beforeEach, expect, it, vi } from 'vitest';
const mock = vi.hoisted(() => ({ api: vi.fn(), desktop: true }));
vi.mock('./library', () => ({
  api: mock.api,
  get desktop() {
    return mock.desktop;
  },
}));
let store: typeof import('./metadataSources');
beforeEach(async () => {
  vi.resetModules();
  mock.api.mockReset();
  mock.desktop = true;
  store = await import('./metadataSources');
});
it('fresh defaults enable only Hikarinagi and retain all sources for later opt-in', () => {
  expect(store.metadataSources.sources).toEqual([
    { provider: 'kun', enabled: false },
    { provider: 'hikarinagi', enabled: true },
    { provider: 'ymgal', enabled: false },
    { provider: 'vndb', enabled: false },
    { provider: 'bangumi', enabled: false },
  ]);
});
it('loading preserves existing enabled choices and order without saving over them', async () => {
  const sources = [
    { provider: 'vndb', enabled: true },
    { provider: 'bangumi', enabled: true },
    { provider: 'hikarinagi', enabled: false },
  ];
  mock.api.mockResolvedValue({ sources });
  await store.loadMetadataSources();
  expect(store.metadataSources.sources).toEqual([
    ...sources,
    { provider: 'ymgal', enabled: false },
    { provider: 'kun', enabled: false },
  ]);
  expect(mock.api).toHaveBeenCalledExactlyOnceWith('get_metadata_sources', {});
});
it('other sources can still be enabled while refusing to turn off every source', async () => {
  const sources = store.metadataSources.sources.map((source) => ({
    ...source,
    enabled: true,
  }));
  await store.saveMetadataSources(sources);
  expect(mock.api).toHaveBeenCalledExactlyOnceWith('save_metadata_sources', {
    sources,
    scraper: 'mixed',
    field_orders: {},
    source_timeouts: {},
    background_art: {
      version: 2,
      cache_on_scrape: true,
      sources: ['potatovn', 'steam', 'kun'],
    },
  });
  await expect(
    store.saveMetadataSources(
      sources.map((source) => ({ ...source, enabled: false })),
    ),
  ).rejects.toThrow('至少启用一个刮削源');
  expect(store.metadataSources.sources).toEqual(sources);
});
it('migrates legacy preview orders and preserves individual field and timeout settings', () => {
  const legacy = store.normalizeMetadataConfig({
    sources: [
      { provider: 'vndb', enabled: true },
      { provider: 'hikarinagi', enabled: false },
      { provider: 'bangumi', enabled: true },
    ],
    field_orders: { description: ['bangumi', 'vndb'] },
    source_timeouts: { vndb: 7 },
  });
  expect(legacy.sources.map((s) => s.provider)).toEqual([
    'vndb',
    'hikarinagi',
    'bangumi',
    'ymgal',
    'kun',
  ]);
  expect(legacy.scraper).toBe('mixed');
  expect(legacy.field_orders.description).toEqual(['bangumi', 'vndb']);
  expect(legacy.source_timeouts.vndb).toBe(7);
});
it('an unsuccessful policy save leaves the entire stored plan intact', async () => {
  mock.api.mockRejectedValue(new Error('保存失败'));
  const before = store.metadataConfig();
  await expect(
    store.saveMetadataConfig({
      ...before,
      field_orders: { title_ja: ['vndb'] },
      source_timeouts: { vndb: 3 },
    }),
  ).rejects.toThrow('保存失败');
  expect(store.metadataConfig()).toEqual(before);
});
it('a local plan can be rearranged without changing the persisted policy arrays', () => {
  store.metadataSources.field_orders = { description: ['bangumi', 'vndb'] };
  const local = store.metadataConfig();
  local.field_orders.description!.reverse();
  local.source_timeouts.vndb = 1;
  expect(store.metadataSources.field_orders.description).toEqual([
    'bangumi',
    'vndb',
  ]);
  expect(store.metadataSources.source_timeouts.vndb).toBeUndefined();
});
it('background policy preserves explicit offline/disabled choices and clones its sources', async () => {
  mock.api.mockResolvedValue({
    sources: store.metadataSources.sources,
    background_art: { cache_on_scrape: false, sources: [] },
  });
  await store.loadMetadataSources();
  expect(store.metadataConfig().background_art).toEqual({
    version: 2,
    cache_on_scrape: false,
    sources: [],
  });
  mock.api.mockResolvedValue({});
  const config = store.metadataConfig();
  delete config.background_art;
  await store.saveMetadataConfig(config);
  expect(mock.api).toHaveBeenLastCalledWith(
    'save_metadata_sources',
    expect.objectContaining({
      background_art: { version: 2, cache_on_scrape: false, sources: [] },
    }),
  );
  const copy = store.metadataConfig();
  copy.background_art!.sources.push('kun');
  expect(store.metadataSources.background_art!.sources).toEqual([]);
});
