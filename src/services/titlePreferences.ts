import { computed, reactive } from 'vue';
import { TITLE_LANGUAGES, type TitleLanguage } from '../types/settings';
import type { GameSummary, MetadataCandidate } from '../types/domain';

export const TITLE_LANGUAGE_LABELS: Record<TitleLanguage, string> = {
  japanese: '日文标题',
  chinese: '中文标题',
  english: '英文标题',
};

const TITLE_LANGUAGE_SHORT_LABELS: Record<TitleLanguage, string> = {
  japanese: '日文',
  chinese: '中文',
  english: '英文',
};

export const TITLE_LANGUAGE_OPTIONS = (
  Object.entries(TITLE_LANGUAGE_LABELS) as [TitleLanguage, string][]
).map(([value, label]) => ({
  value,
  label,
  description: `${TITLE_LANGUAGE_SHORT_LABELS[value]}原名`,
}));

interface TitleFields {
  title: string;
  title_zh: string | null;
  title_ja: string | null;
  title_en: string | null;
  hikari_field?: GameSummary['hikari_field'];
  installations?: GameSummary['installations'];
}

export interface DisplayTitles {
  title: string;
  subtitle: string;
}

const FALLBACK_ORDER: Record<TitleLanguage, TitleLanguage[]> = {
  japanese: ['japanese', 'chinese', 'english'],
  chinese: ['chinese', 'english', 'japanese'],
  english: ['english', 'chinese', 'japanese'],
};

function clean(value: string | null | undefined) {
  const text = value?.trim() ?? '';
  return text || null;
}

export function manualTitleOverride(game: {
  manual_title?: boolean;
  metadata?: { provider: string; field: string; manually_edited: boolean }[];
}) {
  return typeof game.manual_title === 'boolean'
    ? game.manual_title
    : !!game.metadata?.some(
        (field) =>
          field.provider === 'manual' &&
          field.field === 'title' &&
          field.manually_edited,
      );
}

export function titleForLanguage(
  game: TitleFields,
  language: TitleLanguage,
): string {
  const values: Record<TitleLanguage, string | null> = {
    japanese: clean(game.title_ja),
    chinese: clean(game.title_zh),
    english: clean(game.title_en),
  };
  for (const candidate of FALLBACK_ORDER[language]) {
    const title = values[candidate];
    if (title) return title;
  }
  return clean(game.title) ?? '';
}

export function displayTitles(
  game: TitleFields,
  primary: TitleLanguage,
  secondary: TitleLanguage | null,
): DisplayTitles {
  const title =
    game.hikari_field ||
    game.installations?.some((install) => install.source === 'steam')
      ? game.title
      : titleForLanguage(game, primary);
  if (!secondary) return { title, subtitle: '' };
  const subtitle = titleForLanguage(game, secondary);
  return {
    title,
    subtitle:
      subtitle && subtitle.toLocaleLowerCase() !== title.toLocaleLowerCase()
        ? subtitle
        : '',
  };
}

export const titlePreferences = reactive<{
  primary: TitleLanguage;
  secondary: TitleLanguage | null;
  loaded: boolean;
}>({
  primary: 'japanese',
  secondary: 'chinese',
  loaded: false,
});

export function applyTitlePreferences(value: {
  primary_title_language?: TitleLanguage;
  secondary_title_language?: TitleLanguage | null;
}) {
  if (
    value.primary_title_language &&
    TITLE_LANGUAGES.includes(value.primary_title_language)
  )
    titlePreferences.primary = value.primary_title_language;
  if (value.secondary_title_language === null) {
    titlePreferences.secondary = null;
  } else if (
    value.secondary_title_language !== undefined &&
    TITLE_LANGUAGES.includes(value.secondary_title_language)
  ) {
    titlePreferences.secondary = value.secondary_title_language;
  }
}

export const primaryTitleLanguage = computed(() => titlePreferences.primary);

export function metadataCandidateTitle(candidate: MetadataCandidate): string {
  return titleForLanguage(
    {
      title: candidate.title,
      title_ja: candidate.title_ja ?? null,
      title_zh: candidate.title_zh ?? null,
      title_en: candidate.title_en ?? null,
    },
    titlePreferences.primary,
  );
}
