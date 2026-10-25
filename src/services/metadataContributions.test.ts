import { describe, expect, it } from 'vitest';
import {
  mergedMetadataSources,
  metadataContributions,
} from './metadataContributions';
import type { ExternalSource, SourcedField } from '../types/domain';
const field = (
  provider: string,
  name: string,
  value: string,
  remote_id = '1',
): SourcedField => ({
  provider,
  remote_id,
  field: name,
  value: JSON.stringify(value),
  fetched_at: '2026-10-17T08:00:00Z',
  cached: false,
  manually_edited: false,
});
describe('source contributions', () => {
  it('merges official pages with fetched data and adopted fields into one source row', () => {
    const title = field('kun', 'title_ja', '作品', '517');
    const link: ExternalSource = {
      provider: 'kun',
      kind: 'kun',
      label: '鲲 Galgame 作品页',
      remote_id: '517',
      url: 'https://www.kungal.com/galgame/517',
      official: true,
    };
    const rows = mergedMetadataSources(
      { metadata: [title], metadata_origins: { title_ja: title } },
      [link, link],
    );
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({
      provider: 'kun',
      remote: '517',
      fetched: title.fetched_at,
      links: [link],
      fields: [{ key: 'title_ja', label: '日文标题', adopted: true }],
    });
  });
  it('retains link-only and metadata-only rows without inventing fetched fields', () => {
    const link: ExternalSource = {
      provider: 'dlsite',
      kind: 'dlsite',
      label: 'DLsite 官方商品',
      remote_id: 'RJ123',
      url: 'https://www.dlsite.com/home/work/=/product_id/RJ123.html',
      official: true,
    };
    const rows = mergedMetadataSources(
      { metadata: [field('vndb', 'description', '简介', 'v1')] },
      [link],
    );
    expect(rows).toHaveLength(2);
    expect(rows[0]).toMatchObject({
      label: 'DLsite',
      fetched: null,
      fields: [],
      links: [link],
    });
    expect(rows[1]).toMatchObject({
      provider: 'vndb',
      links: [],
      fields: [{ key: 'description', label: '简介', adopted: false }],
    });
  });
  it('never joins different work IDs just because their provider matches', () => {
    const link: ExternalSource = {
      provider: 'vndb',
      kind: 'vndb',
      label: 'VNDB 作品页',
      remote_id: 'v2',
      url: 'https://vndb.org/v2',
      official: true,
    };
    const rows = mergedMetadataSources(
      { metadata: [field('vndb', 'description', '另一个条目', 'v1')] },
      [link],
    );
    expect(rows).toHaveLength(2);
    expect(rows.find((row) => row.remote === 'v1')?.links).toEqual([]);
    expect(rows.find((row) => row.remote === 'v2')?.fields).toEqual([]);
  });
  it('labels Kun data and retained cross-site IDs without fabricating other sources', () => {
    const result = metadataContributions({
      metadata: [
        field('kun', 'title', '作品', '517'),
        field(
          'kun',
          'external_refs',
          '[{"source":"vndb","external_id":"v31813"}]',
          '517',
        ),
      ],
    });
    expect(result).toHaveLength(1);
    expect(result[0]).toMatchObject({
      label: '鲲 Galgame',
      mark: '鲲',
      remote: '517',
    });
    expect(result[0]!.fields).toContainEqual({
      key: 'external_refs',
      label: '关联站点 ID',
      adopted: false,
    });
  });
  it('lists fetched data independently from the fields actually adopted by Mixed', () => {
    const monthTitle = field('ymgal', 'title', '月幕标题');
    const monthSummary = field('ymgal', 'description', '月幕简介');
    const vndbSummary = field('vndb', 'description', 'VNDB 简介');
    const vndbCover = field('vndb', 'cover_path', 'covers/vndb.png');
    const result = metadataContributions({
      metadata: [monthTitle, monthSummary, vndbSummary, vndbCover],
      metadata_origins: {
        title: monthTitle,
        description: vndbSummary,
        cover: vndbCover,
      },
    });
    expect(result[0]!.label).toBe('月幕 Galgame');
    expect(result[0]!.fields).toEqual([
      { key: 'title_ja', label: '日文标题', adopted: false },
      { key: 'description', label: '简介', adopted: false },
    ]);
    expect(result[1]!.fields.every((entry) => entry.adopted)).toBe(true);
  });
  it('deduplicates language variants and distinguishes a cover link from a downloaded cover', () => {
    const result = metadataContributions({
      metadata: [
        field('ymgal', 'title', '标题'),
        field('ymgal', 'title_ja', '标题'),
        field('ymgal', 'description', '原文'),
        field('ymgal', 'description_zh_translation', '译文'),
        field('ymgal', 'cover_url', 'https://cdn.example/cover.jpg'),
      ],
    });
    expect(result[0]!.fields.map((f) => f.label)).toEqual([
      '日文标题',
      '简介',
      '封面链接',
    ]);
    expect(result[0]!.fields.every((f) => !f.adopted)).toBe(true);
  });
  it('omits empty, malformed, manually edited and unknown data without inventing fetched fields', () => {
    const invalid = field('vndb', 'description', '');
    invalid.value = '{bad';
    const manual = field('vndb', 'title', '自定标题');
    manual.manually_edited = true;
    const result = metadataContributions({
      metadata: [
        field('vndb', 'description', '  '),
        field('vndb', 'characters', '[]'),
        field('vndb', 'staff', 'not JSON'),
        field('vndb', 'unknown', 'secret'),
        invalid,
        manual,
        field('vndb', 'source_rating', '0'),
      ],
    });
    expect(result[0]!.fields).toEqual([
      { key: 'rating', label: '来源评分', adopted: false },
    ]);
    expect(metadataContributions(undefined)).toEqual([]);
  });
  it('keeps remote identities apart and does not mark manually overridden fields as adopted', () => {
    const cover = field('vndb', 'cover_path', 'covers/a.png');
    const override = { ...cover, manually_edited: true };
    const result = metadataContributions({
      metadata: [cover, field('vndb', 'description', '另一个作品', '2')],
      metadata_origins: { cover: override },
    });
    expect(result).toHaveLength(2);
    expect(result[0]!.fields[0]!.adopted).toBe(false);
  });
});

describe('cached landscape contribution', () => {
  it('places the adopted landscape tag after the portrait on its actual source', () => {
    const cover = field('kun', 'cover_path', 'covers/portrait.png', '517');
    const rows = mergedMetadataSources({ metadata: [cover] }, [], {
      provider: 'kun',
      path: 'covers/landscape.png',
      source_url: 'https://image.kungal.com/landscape.png',
    });
    expect(rows).toHaveLength(1);
    expect(rows[0]!.remote).toBe('517');
    expect(rows[0]!.fields).toEqual([
      { key: 'cover', label: '封面', adopted: false },
      { key: 'background_art', label: '横版封面', adopted: true },
    ]);
    expect(
      mergedMetadataSources({ metadata: [cover] }, [], null)[0]!.fields,
    ).toHaveLength(1);
  });
  it('does not assign an ambiguous cached image to a different work or invent a source link', () => {
    const game = {
      metadata: [
        field('kun', 'description', '作品一', '1'),
        field('kun', 'title', '作品二', '2'),
      ],
    };
    const rows = mergedMetadataSources(game, [], {
      provider: 'kun',
      path: 'covers/wide.png',
      source_url: 'https://cdn.example/wide.png',
    });
    expect(rows).toHaveLength(3);
    expect(
      rows
        .filter((row) => row.remote)
        .every((row) =>
          row.fields.every((field) => field.key !== 'background_art'),
        ),
    ).toBe(true);
    expect(rows.find((row) => !row.remote)).toMatchObject({
      links: [],
      fields: [{ key: 'background_art', adopted: true }],
    });
  });
  it('reports Steam-only art even when no ordinary Steam metadata was scraped', () => {
    const rows = mergedMetadataSources(undefined, [], {
      provider: 'steam',
      path: 'covers/wide.png',
      source_url:
        'https://shared.akamai.steamstatic.com/steam/apps/123/library_hero.jpg',
    });
    expect(rows).toMatchObject([
      {
        provider: 'steam',
        label: 'Steam',
        links: [],
        fields: [{ key: 'background_art', label: '横版封面', adopted: true }],
      },
    ]);
  });
  it('attributes a reused local wide cover to its adopted origin and keeps manual covers local', () => {
    const cover = field('bangumi', 'cover_path', 'covers/wide.png', '123');
    const game = { metadata: [cover], metadata_origins: { cover } };
    const artwork = {
      provider: 'local',
      path: 'covers/wide.png',
      source_url: '',
    };
    expect(mergedMetadataSources(game, [], artwork)).toHaveLength(1);
    expect(mergedMetadataSources(game, [], artwork)[0]!.provider).toBe(
      'bangumi',
    );
    game.metadata_origins.cover = { ...cover, manually_edited: true };
    const rows = mergedMetadataSources(game, [], artwork);
    expect(rows.find((row) => row.provider === 'local')?.label).toBe(
      '本地封面',
    );
    expect(
      rows
        .find((row) => row.provider === 'bangumi')
        ?.fields.some((field) => field.key === 'background_art'),
    ).toBe(false);
  });
  it('identifies PotatoVN backgrounds by their VNDB key without claiming portrait metadata', () => {
    expect(
      mergedMetadataSources(undefined, [], {
        path: 'covers/banner.png',
        provider: 'potatovn',
        source_url: 'https://statics.potatovn.net/banner/v31813.png',
      }),
    ).toMatchObject([
      {
        provider: 'potatovn',
        label: 'PotatoVN',
        remote: 'v31813',
        mark: 'PV',
        fields: [{ key: 'background_art', adopted: true }],
      },
    ]);
  });
});
