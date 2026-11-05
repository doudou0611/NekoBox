import type {
  CatalogStorySnapshot,
  SupplementalMediaDto,
} from '../types/catalogStory';

type Row = Record<string, unknown>;
const row = (value: unknown): Row =>
  value != null && typeof value === 'object' && !Array.isArray(value)
    ? (value as Row)
    : {};
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
const text = (value: unknown) =>
  typeof value === 'string' ? value.trim() : '';
const id = (value: unknown) =>
  /^\d{1,20}$/.test(text(value)) ? text(value) : '';

export function catalogName(value: unknown): string {
  const item = row(value);
  const localized = row(item.localized);
  for (const lang of ['zh-Hans', 'zh', 'zh-Hant']) {
    const name = text(row(localized[lang]).value);
    if (name) return name;
  }
  return text(item.display_name) || text(item.latin);
}

function libraryAssetUrl(value: unknown): string | null {
  if (typeof value !== 'string') return null;
  try {
    const url = new URL(value);
    const windows =
      url.protocol === 'http:' && url.hostname === 'libraryasset.localhost';
    const desktop =
      url.protocol === 'libraryasset:' && url.hostname === 'localhost';
    return windows || desktop ? url.href : null;
  } catch {
    return null;
  }
}

export function catalogMedia(
  media: readonly SupplementalMediaDto[] | undefined,
  slotKey: string,
): string | null {
  const item = media?.find((entry) => entry.slot_key === slotKey);
  return item?.state === 'available' && item.asset_id
    ? libraryAssetUrl(item.local_url)
    : null;
}

/**
 * Raw Catalog images are only used to enforce content classification.
 * Display URLs always come from the verified local media DTO.
 */
export function catalogImage(
  value: unknown,
  slotKey: string,
  media: readonly SupplementalMediaDto[] | undefined,
): string | null {
  const image = row(value);
  if (['explicit', 'sexual'].includes(text(image.sexual))) return null;
  return catalogMedia(media, slotKey);
}

export interface StoryCharacter {
  id: string;
  name: string;
  original: string;
  role: string;
  main: boolean;
  spoiler: boolean;
  image: string | null;
  figure: string | null;
  voices: string[];
}

export function catalogStory(snapshot: CatalogStorySnapshot | null) {
  const seen = new Set<string>();
  const characters: StoryCharacter[] = [];
  for (const value of snapshot?.characters ?? []) {
    const c = row(value);
    const key = id(c.id),
      name = catalogName(c);
    if (!key || !name || seen.has(key)) continue;
    seen.add(key);
    const roster = text(c.roster_role);
    characters.push({
      id: key,
      name,
      original: text(c.display_name),
      main: roster === 'main',
      role:
        (
          {
            main: '主要角色',
            secondary: '配角',
            appears: '客串',
            unknown: '登场角色',
          } as Record<string, string>
        )[roster] || '登场角色',
      // Treat an unknown spoiler classification conservatively.
      spoiler: c.spoiler !== 'none',
      image: catalogImage(
        c.image,
        `character:${key}:portrait`,
        snapshot?.media,
      ),
      figure: catalogImage(
        c.figure,
        `character:${key}:figure`,
        snapshot?.media,
      ),
      // Keep the actual credit names, including stage names; don't rewrite them as legal names.
      voices: [
        ...new Set(
          list(c.voices)
            .map((v) => text(row(v).display_name))
            .filter(Boolean),
        ),
      ],
    });
  }
  characters.sort(
    (a, b) =>
      Number(a.spoiler) - Number(b.spoiler) ||
      Number(b.main) - Number(a.main) ||
      Number(!!b.voices.length) - Number(!!a.voices.length),
  );
  const priority = [
    'illustration',
    'character-design',
    'scenario',
    'director',
    'music',
    'composer',
    'sd原画',
    'vocal',
  ];
  const credits = list(snapshot?.credits)
    .map((value) => {
      const group = row(value);
      return {
        key: text(group.role_key),
        label: text(group.role_name),
        names: [
          ...new Set(
            list(group.credits)
              .map((p) => text(row(p).display_name))
              .filter(Boolean),
          ),
        ],
      };
    })
    .filter(
      (g) =>
        g.label &&
        g.names.length &&
        !['voice-actor', 'other-staff', 'special-thanks', 'qa'].includes(g.key),
    )
    .sort(
      (a, b) =>
        (priority.indexOf(a.key) < 0 ? 99 : priority.indexOf(a.key)) -
        (priority.indexOf(b.key) < 0 ? 99 : priority.indexOf(b.key)),
    );
  const relationIds = new Set<string>();
  const relations = list(snapshot?.relations).flatMap((value) => {
    const r = row(value),
      w = row(r.work),
      key = id(w.id),
      name = catalogName(w);
    if (!key || !name || relationIds.has(key) || key === snapshot?.remote_id)
      return [];
    relationIds.add(key);
    return [
      {
        id: key,
        name,
        image: catalogImage(
          w.cover,
          `related-work:${key}:cover`,
          snapshot?.media,
        ),
        phrase: text(r.phrase) || '关联作品',
      },
    ];
  });
  const series = [
    ...new Set(list(snapshot?.series).map(catalogName).filter(Boolean)),
  ];
  const playtimes = list(snapshot?.playtimes).flatMap((value) => {
    const p = row(value);
    const source = (
      {
        vndb: 'VNDB',
        erogamescape: '批评空间',
        nextmoe: '鲲 Galgame',
      } as Record<string, string>
    )[text(p.source)];
    if (
      !source ||
      typeof p.minutes !== 'number' ||
      !Number.isFinite(p.minutes) ||
      p.minutes <= 0
    )
      return [];
    return [{ source, hours: Math.round((p.minutes / 60) * 10) / 10 }];
  });
  return {
    characters,
    credits,
    relations,
    series,
    playtimes,
    hasContent: !!(
      characters.length ||
      credits.length ||
      relations.length ||
      series.length ||
      playtimes.length
    ),
  };
}

export interface StoryState {
  identity: string;
  snapshot: CatalogStorySnapshot | null;
  loading: boolean;
  error: string;
}

/** Identity includes the current site bindings, so a rebind can't reuse another work's roster. */
export function createStoryLoader(
  state: StoryState,
  load: (
    game: string,
    refresh: boolean,
  ) => Promise<{ snapshot: CatalogStorySnapshot | null }>,
  message: (cause: unknown) => string,
) {
  let version = 0;
  return {
    async refresh(game: string, identity: string, refresh = false) {
      const token = ++version;
      if (identity !== state.identity) state.snapshot = null;
      state.identity = identity;
      state.loading = true;
      state.error = '';
      try {
        const result = await load(game, refresh);
        if (token === version) state.snapshot = result.snapshot;
      } catch (cause) {
        if (token === version) state.error = message(cause);
      } finally {
        if (token === version) state.loading = false;
      }
    },
    clear() {
      version++;
      state.identity = '';
      state.snapshot = null;
      state.loading = false;
      state.error = '';
    },
    dispose() {
      version++;
    },
  };
}
