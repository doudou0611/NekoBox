export const ARTWORK_FITS = [
  'height',
  'width',
  'contain',
  'cover',
  'stretch',
] as const;
export type ArtworkFit = (typeof ARTWORK_FITS)[number];
export interface ArtworkComposition {
  x: number;
  y: number;
  zoom: number;
  fit?: ArtworkFit;
  image?: { path: string; aspect: number };
}

export const DEFAULT_COMPOSITION: ArtworkComposition = {
  x: 100,
  y: 50,
  zoom: 1,
  fit: 'height',
};

export function normalizeComposition(
  value?: Partial<ArtworkComposition>,
): ArtworkComposition {
  const bounded = (
    value: unknown,
    fallback: number,
    min: number,
    max: number,
  ) =>
    typeof value === 'number' && Number.isFinite(value)
      ? Math.min(max, Math.max(min, value))
      : fallback;
  return {
    x: bounded(value?.x, 100, 0, 100),
    y: bounded(value?.y, 50, 0, 100),
    zoom: bounded(value?.zoom, 1, 1, 2),
    fit: ARTWORK_FITS.includes(value?.fit as ArtworkFit)
      ? value!.fit
      : 'height',
    ...(value?.image &&
    typeof value.image.path === 'string' &&
    value.image.path &&
    Number.isFinite(value.image.aspect) &&
    value.image.aspect >= 0.1 &&
    value.image.aspect <= 10
      ? { image: { path: value.image.path, aspect: value.image.aspect } }
      : {}),
  };
}
