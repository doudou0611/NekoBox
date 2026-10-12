import type { GameDetail } from './domain';
export type TranslationField = 'title' | 'description' | 'source_tags';
export interface TranslateGameMetadata {
  game_id: string;
  fields: TranslationField[];
}
export interface TranslateGameResult {
  game: GameDetail;
  translated_fields: TranslationField[];
  message: string;
}
export interface TranslationSettings {
  enabled: boolean;
  languages: ('en' | 'ja' | 'all')[];
  fields: TranslationField[];
  endpoint: string;
  model: string;
  has_api_key: boolean;
}
export interface SaveTranslationSettings {
  enabled: boolean;
  languages: ('en' | 'ja' | 'all')[];
  fields: TranslationField[];
  endpoint: string;
  model: string;
  api_key: string | null;
  clear_api_key: boolean;
}
