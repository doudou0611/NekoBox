import { computed, reactive } from 'vue';
import { appSettings, saveArtworkComposition } from './settings';
import {
  DEFAULT_COMPOSITION,
  normalizeComposition,
  type ArtworkComposition,
} from '../services/artworkComposition';

const drafts = reactive<Record<string, ArtworkComposition>>({});
export function useArtworkComposition(gameId: () => string) {
  return computed(() =>
    normalizeComposition(
      drafts[gameId()] ?? appSettings.value.artwork_compositions[gameId()],
    ),
  );
}
export function previewComposition(id: string, value: ArtworkComposition) {
  drafts[id] = normalizeComposition(value);
}
export function discardComposition(id: string) {
  delete drafts[id];
}
export async function persistComposition(
  id: string,
  value: ArtworkComposition,
) {
  const normalized = normalizeComposition(value);
  const submittedDraft = drafts[id];
  await saveArtworkComposition(
    id,
    JSON.stringify(normalized) === JSON.stringify(DEFAULT_COMPOSITION)
      ? undefined
      : normalized,
  );
  // A save may finish after navigating away and reopening this game. It must
  // not discard a newer editing session's preview.
  if (drafts[id] === submittedDraft) discardComposition(id);
}
