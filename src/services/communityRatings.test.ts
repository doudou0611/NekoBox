import { describe, expect, it } from 'vitest';
import live from '../../src-tauri/src/backend/fixtures/kun-517-ratings.json';
import {
  communityRatings,
  communityOverview,
  weightedCommunityRating,
  createKunRatesLoader,
  ratingBars,
  type KunRatesState,
} from './communityRatings';
import type { SourcedField } from '../types/domain';
import type { KunRatingsSnapshot } from '../types/communityRatings';
const at = '2026-10-18T00:00:00Z';
const snapshot = (): KunRatingsSnapshot => ({
  remote_id: live.id,
  ratings: live.ratings,
  refs: live.refs,
  fetched_at: at,
  cached: true,
  stale: false,
  message: null,
});
const field = (
  provider: string,
  name: string,
  value: string,
  remote_id: string,
  fetched_at = at,
): SourcedField => ({
  provider,
  field: name,
  value: JSON.stringify(value),
  remote_id,
  fetched_at,
  cached: true,
  manually_edited: false,
});
describe('多来源社区评分', () => {
  it('真实响应保留四站原始分数、票数、排名及独立分布口径', () => {
    const rows = communityRatings([], snapshot(), null);
    expect(rows.map((r) => r.source)).toEqual([
      'nextmoe',
      'vndb',
      'bangumi',
      'erogamescape',
    ]);
    expect(rows.find((r) => r.source === 'nextmoe')).toMatchObject({
      score: 8.1,
      voteCount: 16,
      scale: 10,
      cached: true,
    });
    const ero = rows.find((r) => r.source === 'erogamescape')!;
    expect(ero).toMatchObject({
      score: 87,
      voteCount: 314,
      scale: 100,
      metric: '中位数',
      stats: { average: 86, stdev: 11 },
    });
    expect(ratingBars(ero).reduce((n, b) => n + b.count, 0)).toBe(321);
    expect(rows.find((r) => r.source === 'bangumi')?.rank).toBe(531);
    expect(
      ratingBars(rows.find((r) => r.source === 'bangumi')!).reduce(
        (n, b) => n + b.count,
        0,
      ),
    ).toBe(1318);
  });
  it('同一原站经多个渠道获得时只出现一次，优先新鲜完整的快照', () => {
    const fields = [
      field('vndb', 'source_rating', '7.0', 'v31813', '2026-10-17T00:00:00Z'),
      field('kun', 'source_rating', '9.9', '517'),
      field('kun', 'source_ratings', JSON.stringify(live.ratings), '517'),
      field('kun', 'external_refs', JSON.stringify(live.refs), '517'),
    ];
    const rows = communityRatings(fields, snapshot(), null);
    expect(rows.filter((r) => r.source === 'vndb')).toHaveLength(1);
    expect(rows.find((r) => r.source === 'vndb')).toMatchObject({
      score: 8.68,
      voteCount: 402,
    });
    expect(rows.find((r) => r.source === 'nextmoe')?.score).toBe(8.1);
    // A newer direct score must not inherit an older snapshot's vote count.
    fields[0] = field(
      'vndb',
      'source_rating',
      '8.9',
      'v31813',
      '2026-10-19T00:00:00Z',
    );
    expect(
      communityRatings(fields, snapshot(), null).find(
        (r) => r.source === 'vndb',
      ),
    ).toMatchObject({ score: 8.9, voteCount: null });
  });
  it('Kun 的单一回退评分不冒充鲲本站评分，不混入其他作品的同站数据', () => {
    expect(
      communityRatings(
        [field('kun', 'source_rating', '8.68', '517')],
        null,
        null,
      ),
    ).toEqual([]);
    const rows = communityRatings(
      [field('vndb', 'source_rating', '9.1', 'v1')],
      snapshot(),
      null,
    );
    expect(rows.find((r) => r.source === 'vndb')).toMatchObject({
      score: 9.1,
      voteCount: null,
    });
    expect(
      communityRatings(
        [field('kun', 'title', 'Other', '999')],
        snapshot(),
        null,
      ),
    ).toEqual([]);
  });
  it('忽略无评分、人工编辑和未知量表，缺失人数不伪造为零', () => {
    const data = snapshot();
    data.ratings = [
      { source: 'vndb', score: 8, vote_count: 0 },
      { source: 'bangumi', score: 11 },
      { source: 'unknown', score: 85 },
      { source: 'dlsite', score: 4.5 },
    ];
    const edited = {
      ...field('bangumi', 'source_rating', '10', '345691'),
      manually_edited: true,
    };
    const rows = communityRatings([edited], data, null);
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({
      source: 'dlsite',
      score: 4.5,
      scale: 5,
      voteCount: null,
    });
  });
  it('保留同站标签，不把鲲目录标签当作 VNDB 标签', () => {
    const fields = [
      field('kun', 'source_ratings', JSON.stringify(live.ratings), '517'),
      field('kun', 'source_tags', '目录标签', '517'),
      field('vndb', 'source_rating', '8.9', 'v31813', '2026-10-19T00:00:00Z'),
      field('vndb', 'source_tags', 'Romance\nRomance\nDrama', 'v31813'),
    ];
    expect(
      communityRatings(fields, null, null)
        .find((r) => r.source === 'vndb')
        ?.tags.map((t) => t.word),
    ).toEqual(['Romance', 'Drama']);
    const newer = snapshot();
    newer.fetched_at = '2026-10-20T00:00:00Z';
    expect(
      communityRatings(fields, newer, null).find((r) => r.source === 'vndb'),
    ).toMatchObject({
      score: 8.68,
      tags: [
        { word: 'Romance', count: null },
        { word: 'Drama', count: null },
      ],
    });
    const stale = { ...snapshot(), stale: true };
    expect(
      communityRatings(fields.slice(0, 2), stale, null).find(
        (r) => r.source === 'nextmoe',
      )?.stale,
    ).toBe(true);
  });
});
describe('评分异步加载', () => {
  it('显式刷新保留旧分数，切换作品后丢弃迟到结果', async () => {
    const state: KunRatesState = {
      game_id: 'a',
      snapshot: snapshot(),
      loading: false,
      error: '',
    };
    let done!: (value: { snapshot: KunRatingsSnapshot | null }) => void;
    const loader = createKunRatesLoader(
      state,
      () =>
        new Promise((resolve) => {
          done = resolve;
        }),
      String,
    );
    const pending = loader.refresh('a', true);
    const finish = done;
    expect(state.snapshot?.remote_id).toBe('517');
    const next = loader.refresh('b');
    expect(state.snapshot).toBeNull();
    done({ snapshot: null });
    await next;
    finish({ snapshot: snapshot() });
    await pending;
    expect(state.game_id).toBe('b');
    expect(state.snapshot).toBeNull();
  });
  it('失败保留当前快照', async () => {
    const state: KunRatesState = {
      game_id: 'a',
      snapshot: snapshot(),
      loading: false,
      error: '',
    };
    const loader = createKunRatesLoader(
      state,
      async () => {
        throw Error('offline');
      },
      () => 'offline',
    );
    await loader.refresh('a', true);
    expect(state.snapshot?.remote_id).toBe('517');
    expect(state.error).toBe('offline');
  });
});

describe('多站口碑概览', () => {
  it('按原站量表换算评分区间，分别保留人数而不合并用户', () => {
    const result = communityOverview(communityRatings([], snapshot(), null));
    expect(result.points.map((p) => [p.rating.source, p.score])).toEqual([
      ['nextmoe', 8.1],
      ['vndb', 8.68],
      ['bangumi', 7.9],
      ['erogamescape', 8.7],
    ]);
    expect(result.range).toEqual({ low: 7.9, high: 8.7 });
    expect(result.samples.map((r) => [r.source, r.voteCount])).toEqual([
      ['bangumi', 1318],
      ['vndb', 402],
      ['erogamescape', 314],
      ['nextmoe', 16],
    ]);
    expect(result.maxVotes).toBe(1318);
  });
  it('未知人数和缺少评分不伪造为零，单站也能安全展示', () => {
    const result = communityOverview(
      communityRatings(
        [field('vndb', 'source_rating', '8.5', 'v1')],
        null,
        null,
      ),
    );
    expect(result.range).toEqual({ low: 8.5, high: 8.5 });
    expect(result.samples).toEqual([]);
    expect(result.unknownSamples).toBe(1);
    const empty = communityOverview([]);
    expect(empty.range).toBeNull();
    expect(empty.points).toEqual([]);
  });
});

describe('NekoBox 综合评分', () => {
  it('统一原生量表并按人数加权，缺失人数与无效数据不进入分母', () => {
    const rows = communityRatings([], snapshot(), null);
    const input = [
      { ...rows[0], score: 10, scale: 10, voteCount: 1 },
      { ...rows[3], score: 50, scale: 100, voteCount: 3 },
      { ...rows[1], score: 9, voteCount: null },
      { ...rows[2], score: 8, voteCount: 0 },
      { ...rows[2], score: Number.NaN, voteCount: 1000 },
    ];
    const result = weightedCommunityRating(input);
    expect(result.score).toBeCloseTo(6.25);
    expect(result.contributions.map((c) => c.share)).toEqual([0.75, 0.25]);
    expect(result.excludedCount).toBe(2);
    expect(weightedCommunityRating(input.slice(1)).score).toBeCloseTo(5);
  });
  it('没有可用权重时不生成分数，真实零分可参与计算', () => {
    const rows = communityRatings([], snapshot(), null);
    expect(weightedCommunityRating([]).score).toBeNull();
    expect(
      weightedCommunityRating([{ ...rows[0], voteCount: null }]).score,
    ).toBeNull();
    expect(
      weightedCommunityRating([{ ...rows[3], score: 0, voteCount: 2 }]).score,
    ).toBe(0);
  });
  it('没有社区评分时隐藏来源，已绑定但无人评分的 Hikarinagi 不出现空卡片', () => {
    const wall = {
      remote_id: '897',
      source_url: 'https://www.hikarinagi.org/galgames/897/rates',
      average: null,
      rated_count: 0,
      distribution: [],
      status_counts: { completed: 2, going: 0, on_hold: 0, dropped: 0 },
      keywords: [],
      fetched_at: at,
      cached: true,
      stale: false,
      message: null,
    };
    expect(communityRatings([], null, wall)).toEqual([]);
    const rows = communityRatings([], snapshot(), wall);
    expect(rows.map((r) => r.source)).not.toContain('hikarinagi');
    expect(weightedCommunityRating(rows).contributions).toHaveLength(4);
  });
});
