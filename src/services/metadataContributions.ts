import type { ExternalSource, GameDetail, SourcedField } from '../types/domain';
import {
  metadataFields,
  providerLabels,
  backgroundSourceLabels,
} from './metadataPolicy';
import type { MetadataProvider } from './metadataScraper';
import type { CommandResults } from '../types/api';
export type LandscapeArtwork = NonNullable<
  CommandResults['get_showroom_art']['image']
>;

function fieldKey(field: string) {
  const base = field.replace(/_translation$/, '');
  return (
    (
      {
        title: 'title_ja',
        title_alt: 'title_ja',
        description_zh: 'description',
        cover_path: 'cover',
        source_tags: 'tags',
        source_rating: 'rating',
      } as Record<string, string>
    )[base] ?? base
  );
}
function populated(field: SourcedField) {
  try {
    const text: unknown = JSON.parse(field.value);
    if (typeof text !== 'string' || !text.trim()) return false;
    if (['characters', 'staff'].includes(fieldKey(field.field))) {
      const people: unknown = JSON.parse(text);
      return Array.isArray(people) && people.length > 0;
    }
    return true;
  } catch {
    return false;
  }
}
export function metadataContributions(game: Partial<GameDetail> | undefined) {
  const labels = new Map<string, string>([
    ...metadataFields.flatMap((field): [string, string][] =>
      field.key === 'cover'
        ? [
            [field.key, field.label],
            ['background_art', '横版封面'],
          ]
        : [[field.key, field.label]],
    ),
    ['cover_url', '封面链接'],
    ['external_refs', '关联站点 ID'],
  ]);
  const groups = new Map<
    string,
    {
      provider: string;
      label: string;
      mark: string;
      remote: string;
      fetched: string | null;
      fields: { key: string; label: string; adopted: boolean }[];
    }
  >();
  for (const field of game?.metadata ?? []) {
    if (
      !field.remote_id ||
      field.manually_edited ||
      field.provider === 'manual'
    )
      continue;
    const identity = `${field.provider}:${field.remote_id}`;
    let group = groups.get(identity);
    if (!group) {
      group = {
        provider: field.provider,
        label:
          providerLabels[field.provider as MetadataProvider] ??
          (field.provider === 'hikarifield'
            ? 'HIKARI FIELD'
            : field.provider.toUpperCase()),
        mark:
          field.provider === 'kun'
            ? '鲲'
            : field.provider === 'ymgal'
              ? '月'
              : field.provider === 'hikarifield'
                ? 'HF'
                : field.provider.slice(0, 1).toUpperCase(),
        remote: field.remote_id,
        fetched: field.fetched_at,
        fields: [],
      };
      groups.set(identity, group);
    }
    if ((field.fetched_at ?? '') > (group.fetched ?? ''))
      group.fetched = field.fetched_at;
    const key = fieldKey(field.field);
    const label = labels.get(key);
    if (!label || !populated(field)) continue;
    const origin = game?.metadata_origins?.[key];
    const adopted =
      !!origin &&
      !origin.manually_edited &&
      origin.provider === field.provider &&
      origin.remote_id === field.remote_id;
    const existing = group.fields.find((item) => item.key === key);
    if (existing) existing.adopted ||= adopted;
    else group.fields.push({ key, label, adopted });
  }
  const order = [...labels.keys()];
  for (const group of groups.values())
    group.fields.sort((a, b) => order.indexOf(a.key) - order.indexOf(b.key));
  return [...groups.values()];
}

/** Join official pages and fetched data without conflating different works on one site. */
export function mergedMetadataSources(
  game: Partial<GameDetail> | undefined,
  links: readonly ExternalSource[] = [],
  artwork?: LandscapeArtwork | null,
) {
  const contributions = metadataContributions(game);
  type Row = (typeof contributions)[number] & { links: ExternalSource[] };
  const rows = new Map<string, Row>();
  const fetched = new Map(
    contributions.map((source) => [
      `${source.provider}:${source.remote}`,
      source,
    ]),
  );
  for (const link of links) {
    const identity = `${link.provider}:${link.remote_id || link.url}`;
    let row = rows.get(identity);
    if (!row) {
      row = {
        ...(fetched.get(identity) ?? {
          provider: link.provider,
          label:
            providerLabels[link.provider as MetadataProvider] ??
            (link.provider === 'steam'
              ? 'Steam'
              : link.provider === 'dlsite'
                ? 'DLsite'
                : link.label),
          mark: link.kind.toUpperCase(),
          remote: link.remote_id ?? '',
          fetched: null,
          fields: [],
        }),
        links: [],
      };
      rows.set(identity, row);
    }
    if (!row.links.some((existing) => existing.url === link.url))
      row.links.push(link);
  }
  for (const contribution of contributions) {
    const identity = `${contribution.provider}:${contribution.remote}`;
    if (!rows.has(identity)) rows.set(identity, { ...contribution, links: [] });
  }
  if (artwork?.path) {
    // The cache-only backend lookup has validated this file against the current
    // game's identity. Keep it separate from the portrait's metadata fields.
    const origin =
      artwork.provider === 'local' ? game?.metadata_origins?.cover : undefined;
    const provider =
      origin && !origin.manually_edited ? origin.provider : artwork.provider;
    const candidates = [...rows.values()].filter(
      (row) => row.provider === provider,
    );
    const knownIds = [
      ...new Set(candidates.map((row) => row.remote).filter(Boolean)),
    ];
    const potatoId =
      provider === 'potatovn'
        ? /^https:\/\/statics\.potatovn\.net\/banner\/(v[1-9][0-9]*)\.png$/.exec(
            artwork.source_url,
          )?.[1]
        : undefined;
    const remote =
      potatoId ??
      (origin && !origin.manually_edited
        ? (origin.remote_id ?? '')
        : knownIds.length === 1
          ? knownIds[0]!
          : '');
    const identity = `${provider}:${remote}`;
    let row = [...rows.values()].find(
      (row) => row.provider === provider && row.remote === remote,
    );
    if (!row) {
      row = {
        provider,
        remote,
        label:
          backgroundSourceLabels[
            provider as keyof typeof backgroundSourceLabels
          ] ??
          providerLabels[provider as MetadataProvider] ??
          (provider === 'steam'
            ? 'Steam'
            : provider === 'local'
              ? '本地封面'
              : provider.toUpperCase()),
        mark:
          provider === 'potatovn'
            ? 'PV'
            : provider === 'kun'
              ? '鲲'
              : provider.slice(0, 1).toUpperCase(),
        fetched: null,
        fields: [],
        links: [],
      };
      rows.set(identity, row);
    }
    if (!row.fields.some((field) => field.key === 'background_art')) {
      const coverIndex = row.fields.findIndex((field) => field.key === 'cover');
      row.fields.splice(
        coverIndex < 0 ? row.fields.length : coverIndex + 1,
        0,
        { key: 'background_art', label: '横版封面', adopted: true },
      );
    }
  }
  return [...rows.values()];
}
