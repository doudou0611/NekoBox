import type { SourcedField } from '../types/domain';
import type { HikarinagiRatesWall } from '../types/hikarinagi';
import type {
  KunRatingsSnapshot,
  SourceRating,
} from '../types/communityRatings';

const sources = {
  hikarinagi: { label: 'Hikarinagi', mark: 'H', scale: 10, metric: '社区评分' },
  nextmoe: { label: '鲲 Galgame', mark: '鲲', scale: 10, metric: '贝叶斯评分' },
  vndb: { label: 'VNDB', mark: 'V', scale: 10, metric: '贝叶斯评分' },
  bangumi: { label: 'Bangumi', mark: 'B', scale: 10, metric: '社区评分' },
  erogamescape: { label: '批评空间', mark: 'E', scale: 100, metric: '中位数' },
  dlsite: { label: 'DLsite', mark: 'D', scale: 5, metric: '社区评分' },
} as const;
type Source = keyof typeof sources;
export interface CommunityRating {
  source: Source;
  label: string;
  mark: string;
  scale: number;
  metric: string;
  score: number | null;
  voteCount: number | null;
  rank: number | null;
  distribution: { score: number; count: number }[];
  stats: { average: number | null; stdev: number | null };
  tags: { word: string; count: number | null }[];
  fetchedAt: string | null;
  via: string;
  stale: boolean;
  cached: boolean;
}

function decode(field: SourcedField | undefined): unknown {
  if (!field) return null;
  try {
    return JSON.parse(field.value);
  } catch {
    return null;
  }
}
function arrayField(field: SourcedField | undefined): unknown[] {
  try {
    const value = decode(field);
    const items: unknown =
      typeof value === 'string' ? JSON.parse(value) : value;
    return Array.isArray(items) ? items : [];
  } catch {
    return [];
  }
}
function finite(value: unknown, max: number): value is number {
  return (
    typeof value === 'number' &&
    Number.isFinite(value) &&
    value >= 0 &&
    value <= max
  );
}
function count(value: unknown): number | null {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0
    ? value
    : null;
}
function tagsFor(
  fields: readonly SourcedField[],
  provider: string,
  remote: string | null | undefined,
) {
  const value = decode(
    fields.find(
      (f) =>
        !f.manually_edited &&
        f.provider === provider &&
        f.remote_id === remote &&
        f.field === 'source_tags',
    ),
  );
  return typeof value === 'string'
    ? [
        ...new Set(
          value
            .split('\n')
            .map((t) => t.trim())
            .filter(Boolean),
        ),
      ]
        .slice(0, 8)
        .map((word) => ({ word, count: null }))
    : [];
}
function normalize(
  raw: unknown,
  fetchedAt: string | null,
  via: string,
  stale = false,
  cached = false,
): CommunityRating | null {
  if (!raw || typeof raw !== 'object') return null;
  const row = raw as SourceRating;
  if (!Object.hasOwn(sources, row.source)) return null;
  const source = row.source as Source;
  const config = sources[source];
  if (
    !finite(row.score, config.scale) ||
    row.vote_count === 0 ||
    (row.score === 0 && config.scale !== 100)
  )
    return null;
  const buckets = new Map<number, number>();
  for (const bucket of Array.isArray(row.distribution)
    ? row.distribution
    : []) {
    if (
      !bucket ||
      !finite(bucket.score, config.scale) ||
      count(bucket.count) == null
    )
      continue;
    const total = (buckets.get(bucket.score) ?? 0) + bucket.count;
    if (Number.isSafeInteger(total)) buckets.set(bucket.score, total);
  }
  return {
    source,
    ...config,
    score: row.score,
    voteCount: count(row.vote_count),
    rank: (count(row.rank) ?? 0) > 0 ? row.rank! : null,
    distribution: [...buckets]
      .sort(([a], [b]) => a - b)
      .map(([score, count]) => ({ score, count })),
    stats: {
      average: finite(row.stats?.average, config.scale)
        ? row.stats.average
        : null,
      stdev: finite(row.stats?.stdev, config.scale) ? row.stats.stdev : null,
    },
    tags: [],
    fetchedAt,
    via,
    stale,
    cached,
  };
}

/** Each original community appears once, regardless of its transport or field priority. */
export function communityRatings(
  fields: readonly SourcedField[],
  snapshot: KunRatingsSnapshot | null,
  wall: HikarinagiRatesWall | null,
): CommunityRating[] {
  const result = new Map<Source, CommunityRating>();
  const put = (rating: CommunityRating | null) => {
    if (!rating) return;
    const old = result.get(rating.source);
    const at = (v: string | null) => (v ? Date.parse(v) || 0 : 0);
    if (
      !old ||
      at(rating.fetchedAt) > at(old.fetchedAt) ||
      (at(rating.fetchedAt) === at(old.fetchedAt) &&
        ((rating.voteCount != null && old.voteCount == null) ||
          (rating.via === old.via && rating.voteCount === old.voteCount)))
    )
      result.set(rating.source, rating);
  };
  const ids = (provider: string) => [
    ...new Set(
      fields
        .filter(
          (f) => !f.manually_edited && f.provider === provider && f.remote_id,
        )
        .map((f) => f.remote_id!),
    ),
  ];
  const accept = (
    raw: unknown,
    refs: unknown[],
    at: string | null,
    stale = false,
    cached = false,
  ) => {
    if (!raw || typeof raw !== 'object') return;
    const source = (raw as SourceRating).source;
    const bound = ids(source === 'nextmoe' ? 'kun' : source);
    const linked = refs
      .filter(
        (r): r is { source: string; external_id: string } =>
          !!r &&
          typeof r === 'object' &&
          'source' in r &&
          typeof r.source === 'string' &&
          'external_id' in r &&
          typeof r.external_id === 'string',
      )
      .filter(
        (r) =>
          r.source === source &&
          (source !== 'vndb' || r.external_id.startsWith('v')),
      );
    if (
      bound.length > 1 ||
      (bound.length &&
        linked.length &&
        !linked.some((r) => bound.includes(r.external_id)))
    )
      return;
    put(normalize(raw, at, '鲲 Galgame', stale, cached));
  };
  const refsAgree = (refs: unknown[]) =>
    ['bangumi', 'vndb', 'steam'].every((provider) => {
      const bound = ids(provider);
      const linked = refs.filter(
        (r): r is { source: string; external_id: string } =>
          !!r &&
          typeof r === 'object' &&
          'source' in r &&
          r.source === provider &&
          'external_id' in r &&
          typeof r.external_id === 'string' &&
          (provider !== 'vndb' || r.external_id.startsWith('v')),
      );
      return (
        bound.length <= 1 &&
        (!bound.length ||
          !linked.length ||
          linked.some((r) => bound.includes(r.external_id)))
      );
    });
  for (const field of fields) {
    if (field.manually_edited) continue;
    if (
      field.provider === 'kun' &&
      field.field === 'source_ratings' &&
      ids('kun').length === 1
    ) {
      const refs = arrayField(
        fields.find(
          (f) =>
            f.provider === 'kun' &&
            !f.manually_edited &&
            f.remote_id === field.remote_id &&
            f.field === 'external_refs',
        ),
      );
      if (refsAgree(refs))
        for (const raw of arrayField(field))
          accept(raw, refs, field.fetched_at ?? null);
    } else if (
      ['hikarinagi', 'bangumi', 'vndb'].includes(field.provider) &&
      field.field === 'source_rating' &&
      ids(field.provider).length <= 1
    ) {
      const value = decode(field);
      if (typeof value !== 'string' || !value.trim()) continue;
      const rating = normalize(
        { source: field.provider, score: Number(value) },
        field.fetched_at ?? null,
        sources[field.provider as Source].label,
      );
      if (rating)
        rating.tags = tagsFor(fields, field.provider, field.remote_id);
      put(rating);
    }
  }
  if (
    snapshot &&
    refsAgree(snapshot.refs) &&
    (ids('kun').length === 0 ||
      (ids('kun').length === 1 && ids('kun')[0] === snapshot.remote_id))
  )
    for (const raw of snapshot.ratings)
      accept(
        raw,
        snapshot.refs,
        snapshot.fetched_at,
        snapshot.stale,
        snapshot.cached,
      );
  if (
    wall &&
    (ids('hikarinagi').length === 0 ||
      (ids('hikarinagi').length === 1 &&
        ids('hikarinagi')[0] === wall.remote_id))
  ) {
    const rating = normalize(
      {
        source: 'hikarinagi',
        score: wall.average ?? 0,
        vote_count: wall.rated_count,
        distribution: wall.distribution,
      },
      wall.fetched_at,
      'Hikarinagi',
      wall.stale,
      wall.cached,
    );
    if (rating) {
      rating.tags = wall.keywords
        .filter((k) => k.word.trim() && k.count > 0)
        .slice(0, 8);
      result.set('hikarinagi', rating);
    } else {
      // A binding or status counters must not turn an unrated source into a score card.
      result.delete('hikarinagi');
    }
  }
  return Object.keys(sources).flatMap((key) => {
    const row = result.get(key as Source);
    if (
      row &&
      !row.tags.length &&
      ['hikarinagi', 'vndb', 'bangumi'].includes(row.source)
    ) {
      const bound = ids(row.source);
      if (bound.length === 1) row.tags = tagsFor(fields, row.source, bound[0]);
    }
    return row ? [row] : [];
  });
}

/** A local reference index, weighted by each original community's published vote count. */
export function weightedCommunityRating(ratings: readonly CommunityRating[]) {
  const participants = ratings.filter(
    (r) =>
      r.score != null &&
      r.scale > 0 &&
      finite(r.score, r.scale) &&
      count(r.voteCount) != null &&
      r.voteCount! > 0,
  );
  const totalWeight = participants.reduce((sum, r) => sum + r.voteCount!, 0);
  return {
    score:
      totalWeight > 0
        ? participants.reduce(
            (sum, r) => sum + ((r.score! * 10) / r.scale) * r.voteCount!,
            0,
          ) / totalWeight
        : null,
    contributions: participants
      .map((rating) => ({ rating, share: rating.voteCount! / totalWeight }))
      .sort((a, b) => b.share - a.share),
    excludedCount:
      ratings.filter(
        (r) => r.score != null && finite(r.score, r.scale) && r.scale > 0,
      ).length - participants.length,
  };
}

/** Compare published site scores without treating vote counts as a unique-user total. */
export function communityOverview(ratings: readonly CommunityRating[]) {
  const points = ratings.flatMap((rating) =>
    rating.score != null &&
    finite(rating.score, rating.scale) &&
    rating.scale > 0
      ? [
          {
            rating,
            score: Number(((rating.score * 10) / rating.scale).toFixed(4)),
          },
        ]
      : [],
  );
  const samples = ratings
    .filter((r) => r.voteCount != null && r.voteCount > 0)
    .sort((a, b) => b.voteCount! - a.voteCount!);
  return {
    points,
    range: points.length
      ? {
          low: Math.min(...points.map((p) => p.score)),
          high: Math.max(...points.map((p) => p.score)),
        }
      : null,
    samples,
    maxVotes: samples[0]?.voteCount ?? 0,
    unknownSamples: ratings.filter(
      (r) => r.score != null && r.voteCount == null,
    ).length,
  };
}

/** Keep the source-native axis and include zero-vote bins without inventing votes. */
export function ratingBars(rating: CommunityRating) {
  if (!rating.distribution.some((row) => row.count > 0)) return [];
  const bins = new Map<number, number>();
  const step = rating.scale === 100 ? 10 : 1;
  for (
    let score = rating.scale === 100 ? 0 : 1;
    score <= rating.scale;
    score += step
  )
    bins.set(score, 0);
  for (const row of rating.distribution) {
    const score = Math.max(
      rating.scale === 100 ? 0 : 1,
      Math.round(row.score / step) * step,
    );
    bins.set(score, (bins.get(score) ?? 0) + row.count);
  }
  const peak = Math.max(1, ...bins.values());
  return [...bins].map(([score, count]) => ({
    score,
    count,
    peak: count === peak,
    height: count ? Math.max(3, (count / peak) * 100) : 0,
  }));
}

export interface KunRatesState {
  game_id: string;
  snapshot: KunRatingsSnapshot | null;
  loading: boolean;
  error: string;
}
export function createKunRatesLoader(
  state: KunRatesState,
  load: (
    game: string,
    refresh: boolean,
  ) => Promise<{ snapshot: KunRatingsSnapshot | null }>,
  message: (error: unknown) => string,
) {
  let version = 0;
  return {
    async refresh(game: string, refresh = false) {
      const token = ++version;
      if (state.game_id !== game || !refresh) state.snapshot = null;
      state.game_id = game;
      state.error = '';
      state.loading = true;
      try {
        const response = await load(game, refresh);
        if (token === version) state.snapshot = response.snapshot;
      } catch (error) {
        if (token === version) state.error = message(error);
      } finally {
        if (token === version) state.loading = false;
      }
    },
    dispose() {
      version++;
    },
  };
}
