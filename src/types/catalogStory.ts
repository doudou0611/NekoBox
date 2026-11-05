export interface SupplementalMediaDto {
  slot_key: string;
  asset_id: string | null;
  local_url: string | null;
  state: 'available' | 'missing';
  source_attribution: string;
}

export interface SupplementalMediaSummary {
  total: number;
  ready: number;
  missing: number;
}

export interface CatalogStorySnapshot {
  remote_id: string;
  refs: unknown[];
  characters: unknown[];
  credits: unknown[];
  relations: unknown[];
  series: unknown[];
  playtimes: unknown[];
  fetched_at: string;
  cached: boolean;
  stale: boolean;
  message: string | null;
  media?: SupplementalMediaDto[];
  media_summary?: SupplementalMediaSummary;
}

export interface CatalogReviewsSnapshot {
  remote_id: string;
  items: unknown[];
  next_cursor: string | null;
  fetched_at: string;
  stale: boolean;
  message: string | null;
}
export interface CatalogCharacterResponse {
  character: Record<string, unknown>;
  stale: boolean;
  message: string | null;
  media?: SupplementalMediaDto[];
  media_summary?: SupplementalMediaSummary;
}
