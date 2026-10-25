import { expect, it } from 'vitest';
import { ARTWORK_FITS, normalizeComposition } from './artworkComposition';
it('defaults legacy games to right aligned, centered, height fit', () => {
  expect(normalizeComposition()).toEqual({
    x: 100,
    y: 50,
    zoom: 1,
    fit: 'height',
  });
});
it('bounds unsafe geometry and rejects non-finite values', () => {
  expect(normalizeComposition({ x: -20, y: 130, zoom: 3 })).toEqual({
    x: 0,
    y: 100,
    zoom: 2,
    fit: 'height',
  });
  expect(normalizeComposition({ x: NaN, y: Infinity, zoom: -1 })).toEqual({
    x: 100,
    y: 50,
    zoom: 1,
    fit: 'height',
  });
});
it('retains all supported image fits and falls back safely for older or invalid preferences', () => {
  for (const fit of ARTWORK_FITS)
    expect(normalizeComposition({ fit }).fit).toBe(fit);
  expect(normalizeComposition({ x: 25, y: 75, zoom: 1.3 })).toEqual({
    x: 25,
    y: 75,
    zoom: 1.3,
    fit: 'height',
  });
  expect(normalizeComposition(JSON.parse('{"fit":"unsupported"}')).fit).toBe(
    'height',
  );
});
