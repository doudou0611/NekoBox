export interface SourceRating {
  source: string;
  score: number;
  vote_count?: number;
  rank?: number | null;
  distribution?: { score: number; count: number }[];
  stats?: { average?: number | null; stdev?: number | null };
}

export interface KunRatingsSnapshot {
  remote_id: string;
  ratings: SourceRating[];
  refs: { source: string; external_id: string }[];
  fetched_at: string | null;
  cached: boolean;
  stale: boolean;
  message: string | null;
}
