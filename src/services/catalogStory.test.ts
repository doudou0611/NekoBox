import { describe, expect, it } from 'vitest';
import live from '../../src-tauri/src/backend/fixtures/kun-517-story.json';
import type { CatalogStorySnapshot } from '../types/catalogStory';
import {
  catalogImage,
  catalogMedia,
  catalogStory,
  createStoryLoader,
  type StoryState,
} from './catalogStory';
const snapshot = (): CatalogStorySnapshot => ({
  remote_id: live.id,
  refs: live.refs,
  characters: live.characters,
  credits: live.credits,
  relations: live.relations,
  series: live.series,
  playtimes: live.playtimes,
  fetched_at: '2026-10-18T00:00:00Z',
  cached: true,
  stale: false,
  message: null,
});
const state = (): StoryState => ({
  identity: '',
  snapshot: null,
  loading: false,
  error: '',
});
describe('Catalog story information', () => {
  it('reads the live roster, keeps voice credit aliases and prioritizes leading voiced characters', () => {
    const story = catalogStory(snapshot());
    expect(story.characters).toHaveLength(35);
    expect(story.characters.filter((c) => c.main)).toHaveLength(5);
    expect(
      story.characters.slice(0, 4).every((c) => c.main && c.voices.length),
    ).toBe(true);
    expect(story.characters[0]?.voices).toEqual(['山岡ゆり', '游木 凛々']);
    expect(story.credits[0]).toMatchObject({ key: 'illustration' });
    expect(story.credits.find((c) => c.key === 'scenario')?.names).toEqual([
      '龍岳来',
    ]);
    expect(story.playtimes).toEqual([
      { source: 'VNDB', hours: 31.3 },
      { source: '批评空间', hours: 23 },
    ]);
    expect(story.series).toEqual(['甜蜜女友']);
    expect(story.relations[0]).toMatchObject({ name: '甜蜜女友2' });
  });
  it('deduplicates characters and hides missing or unknown spoiler classifications by default', () => {
    const data = snapshot();
    data.characters = [
      live.characters[1],
      live.characters[1],
      { ...live.characters[2], spoiler: 'major' },
      { ...live.characters[3], spoiler: undefined },
      null,
      { id: 'bogus', display_name: 'Wrong' },
    ];
    const story = catalogStory(data);
    expect(story.characters).toHaveLength(3);
    expect(story.characters.filter((c) => !c.spoiler)).toHaveLength(1);
    expect(story.characters.filter((c) => c.spoiler)).toHaveLength(2);
    expect(catalogStory(null).hasContent).toBe(false);
  });
  it('uses only verified libraryasset URLs and never falls back to the source image', () => {
    const slot = 'character:181856:portrait';
    const hash = 'a'.repeat(64);
    const local = `libraryasset://localhost/${hash}`;
    const media = [
      {
        slot_key: slot,
        asset_id: hash,
        local_url: local,
        state: 'available' as const,
        source_attribution: '鲲 Galgame Catalog',
      },
    ];
    const source = 'https://image.kungal.iloveren.link/a.webp';
    expect(catalogImage({ url: source, sexual: 'safe' }, slot, media)).toBe(
      local,
    );
    expect(catalogImage({ url: source }, slot, undefined)).toBeNull();
    expect(
      catalogImage({ url: source, sexual: 'explicit' }, slot, media),
    ).toBeNull();
    expect(catalogMedia([{ ...media[0]!, state: 'missing' }], slot)).toBeNull();
    expect(
      catalogMedia(
        [{ ...media[0]!, local_url: 'https://image.kungal.iloveren.link/a' }],
        slot,
      ),
    ).toBeNull();
  });
  it('projects local story slots without unbounded source URLs', () => {
    const data = snapshot();
    data.characters = [
      {
        id: '181856',
        display_name: '角色',
        spoiler: 'none',
        image: {
          url: 'https://image.kungal.iloveren.link/a.png',
          sexual: 'safe',
        },
      },
    ];
    const hash = 'b'.repeat(64);
    data.media = [
      {
        slot_key: 'character:181856:portrait',
        asset_id: hash,
        local_url: `libraryasset://localhost/${hash}`,
        state: 'available',
        source_attribution: '鲲 Galgame Catalog',
      },
    ];
    expect(catalogStory(data).characters[0]?.image).toBe(
      `libraryasset://localhost/${hash}`,
    );
  });
  it('omits invalid durations and handles sparse catalog records without invented content', () => {
    const data = snapshot();
    data.characters = [];
    data.credits = [];
    data.relations = [];
    data.series = [];
    data.playtimes = [
      { source: 'vndb', minutes: NaN },
      { source: 'vndb', minutes: 0 },
      { source: 'vndb', minutes: -10 },
      { source: 'unknown', minutes: 60 },
    ];
    expect(catalogStory(data).hasContent).toBe(false);
  });
  it('retains the last snapshot during explicit refresh and errors', async () => {
    const current = state();
    const loader = createStoryLoader(
      current,
      async (_, refresh) => {
        if (refresh) throw Error('offline');
        return { snapshot: snapshot() };
      },
      String,
    );
    await loader.refresh('game', 'game:vndb:v31813');
    await loader.refresh('game', 'game:vndb:v31813', true);
    expect(current.snapshot?.remote_id).toBe('517');
    expect(current.error).toContain('offline');
    expect(current.loading).toBe(false);
  });
  it('discards old responses on work changes, rebinds and disposal', async () => {
    const current = state();
    const pending: ((result: {
      snapshot: CatalogStorySnapshot | null;
    }) => void)[] = [];
    const loader = createStoryLoader(
      current,
      () => new Promise((resolve) => pending.push(resolve)),
      String,
    );
    const first = loader.refresh('game', 'old');
    const second = loader.refresh('game', 'new');
    pending[1]!({ snapshot: null });
    await second;
    pending[0]!({ snapshot: snapshot() });
    await first;
    expect(current.snapshot).toBeNull();
    const third = loader.refresh('game', 'new');
    loader.clear();
    pending[2]!({ snapshot: snapshot() });
    await third;
    expect(current.snapshot).toBeNull();
    const fourth = loader.refresh('game', 'new');
    loader.dispose();
    pending[3]!({ snapshot: snapshot() });
    await fourth;
    expect(current.snapshot).toBeNull();
  });
});
