DROP TRIGGER games_player_projection_after_update;
DROP TRIGGER games_domain_state_after_insert;

DROP INDEX play_session_corrections_session_idx;
DROP TABLE play_session_runtime;
DROP TABLE play_session_corrections;

ALTER TABLE play_sessions DROP COLUMN updated_at;
ALTER TABLE play_sessions DROP COLUMN origin_device_id;
ALTER TABLE play_sessions DROP COLUMN origin_kind;

DROP TABLE game_default_installations;
DROP INDEX game_installations_normalized_path_idx;
DROP INDEX game_installations_active_normalized_path_uq;
DROP INDEX game_installations_device_identity_uq;

ALTER TABLE game_installations DROP COLUMN use_magpie;
ALTER TABLE game_installations DROP COLUMN use_locale_emulator;
ALTER TABLE game_installations DROP COLUMN idle_timeout_minutes;
ALTER TABLE game_installations DROP COLUMN import_origin;
ALTER TABLE game_installations DROP COLUMN removed_at;
ALTER TABLE game_installations DROP COLUMN availability;
ALTER TABLE game_installations DROP COLUMN path_case_sensitive;
ALTER TABLE game_installations DROP COLUMN normalized_path;
ALTER TABLE game_installations DROP COLUMN device_id;

DROP TABLE game_metadata_policies;
DROP TABLE metadata_overrides;
DROP TABLE game_player_state;
