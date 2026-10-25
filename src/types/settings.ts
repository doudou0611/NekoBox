import type { PaletteId } from '../preview/palettes';
import type { ArtworkComposition } from '../services/artworkComposition';
import { DEFAULT_TYPOGRAPHY, type Typography } from './fonts';
export const TITLE_LANGUAGES = ['japanese', 'chinese', 'english'] as const;
export type TitleLanguage = (typeof TITLE_LANGUAGES)[number];
export interface AppSettings {
  theme: 'light' | 'dark';
  palette: PaletteId;
  primary_title_language: TitleLanguage;
  secondary_title_language: TitleLanguage | null;
  glass_enabled: boolean;
  startup_page: 'home' | 'games' | 'immersive' | 'showroom';
  detail_layout: 'poster' | 'cover';
  artwork_compositions: Record<string, ArtworkComposition>;
  close_behavior: 'ask' | 'tray' | 'exit';
  typography: Typography;
  gallery_columns: number;
  bangumi_cover_source: 'original' | 'hikarinagi';
  vndb_cover_source: 'original' | 'hikarinagi';
  tag_limit: number;
  launch_wait_seconds: number;
  ui_refresh_seconds: number;
  locale_emulator_path: string;
  magpie_path: string;
  default_locale_emulator: boolean;
  default_magpie: boolean;
  proxy_enabled: boolean;
  proxy_mode: 'system' | 'manual';
  proxy_url: string;
  gallery_sort: Record<string, string>;
  sidebar_game_order: Record<string, string[]>;
}
export const DEFAULT_SETTINGS: AppSettings = {
  theme: 'light',
  palette: 'wisteria',
  primary_title_language: 'japanese',
  secondary_title_language: 'chinese',
  glass_enabled: true,
  startup_page: 'home',
  detail_layout: 'poster',
  artwork_compositions: {},
  close_behavior: 'ask',
  typography: { ...DEFAULT_TYPOGRAPHY },
  gallery_columns: 5,
  bangumi_cover_source: 'hikarinagi',
  vndb_cover_source: 'hikarinagi',
  tag_limit: 10,
  launch_wait_seconds: 15,
  ui_refresh_seconds: 15,
  locale_emulator_path: '',
  magpie_path: '',
  default_locale_emulator: false,
  default_magpie: false,
  proxy_enabled: false,
  proxy_mode: 'system',
  proxy_url: '',
  gallery_sort: {},
  sidebar_game_order: {},
};
