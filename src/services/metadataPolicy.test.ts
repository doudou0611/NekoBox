import { expect, it } from 'vitest';
import { normalizeBackgroundArt } from './metadataPolicy';
it('defaults to PotatoVN and upgrades only the previous built-in order', () => {
  const expected = ['potatovn', 'steam', 'kun'];
  expect(normalizeBackgroundArt().sources).toEqual(expected);
  expect(normalizeBackgroundArt({ sources: ['steam', 'kun'] }).sources).toEqual(
    expected,
  );
  expect(
    normalizeBackgroundArt({ version: 2, sources: ['steam', 'kun'] }).sources,
  ).toEqual(['steam', 'kun']);
  expect(normalizeBackgroundArt({ sources: ['kun', 'steam'] }).sources).toEqual(
    ['kun', 'steam'],
  );
  expect(normalizeBackgroundArt({ sources: ['potatovn'] }).sources).toEqual([
    'potatovn',
  ]);
  expect(
    normalizeBackgroundArt({ sources: [], cache_on_scrape: false }),
  ).toEqual({ version: 2, sources: [], cache_on_scrape: false });
});
