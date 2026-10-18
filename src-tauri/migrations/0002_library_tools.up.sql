-- Retire unused personal notes and allow manual sessions without an installation.
DROP TABLE notes;
CREATE TABLE play_sessions_new (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(trim(id)) > 0),
    game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    install_id TEXT,
    started_at TEXT NOT NULL CHECK (started_at GLOB '????-??-??T??:??:??*Z' AND julianday(started_at) IS NOT NULL),
    ended_at TEXT CHECK (ended_at IS NULL OR (ended_at GLOB '????-??-??T??:??:??*Z' AND julianday(ended_at) IS NOT NULL)),
    duration_seconds INTEGER NOT NULL DEFAULT 0 CHECK (duration_seconds >= 0),
    process_name TEXT,
    end_reason TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) CHECK (created_at GLOB '????-??-??T??:??:??*Z' AND julianday(created_at) IS NOT NULL),
    CHECK (install_id IS NOT NULL OR (end_reason IS 'manual_entry' AND ended_at IS NOT NULL)),
    CHECK (ended_at IS NULL OR julianday(ended_at) >= julianday(started_at)),
    FOREIGN KEY (install_id, game_id) REFERENCES game_installations(id, game_id) ON DELETE CASCADE
) STRICT;
INSERT INTO play_sessions_new SELECT * FROM play_sessions;
DROP TABLE play_sessions;
ALTER TABLE play_sessions_new RENAME TO play_sessions;
CREATE INDEX play_sessions_game_started_idx ON play_sessions(game_id, started_at);
CREATE INDEX play_sessions_install_game_idx ON play_sessions(install_id, game_id);
CREATE INDEX play_sessions_open_idx ON play_sessions(started_at) WHERE ended_at IS NULL;
