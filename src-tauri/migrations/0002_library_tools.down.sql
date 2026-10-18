-- Rollback is restricted to entirely empty databases.
DROP TABLE play_sessions;
CREATE TABLE play_sessions (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(trim(id)) > 0),
    game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    install_id TEXT NOT NULL,
    started_at TEXT NOT NULL CHECK (started_at GLOB '????-??-??T??:??:??*Z' AND julianday(started_at) IS NOT NULL),
    ended_at TEXT CHECK (ended_at IS NULL OR (ended_at GLOB '????-??-??T??:??:??*Z' AND julianday(ended_at) IS NOT NULL)),
    duration_seconds INTEGER NOT NULL DEFAULT 0 CHECK (duration_seconds >= 0),
    process_name TEXT,
    end_reason TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) CHECK (created_at GLOB '????-??-??T??:??:??*Z' AND julianday(created_at) IS NOT NULL),
    CHECK (ended_at IS NULL OR julianday(ended_at) >= julianday(started_at)),
    FOREIGN KEY (install_id, game_id) REFERENCES game_installations(id, game_id) ON DELETE CASCADE
) STRICT;
CREATE INDEX play_sessions_game_started_idx ON play_sessions(game_id, started_at);
CREATE INDEX play_sessions_install_game_idx ON play_sessions(install_id, game_id);
CREATE INDEX play_sessions_open_idx ON play_sessions(started_at) WHERE ended_at IS NULL;
CREATE TABLE notes (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(trim(id)) > 0),
    game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    title TEXT NOT NULL DEFAULT '',
    content_markdown TEXT NOT NULL DEFAULT '',
    is_spoiler INTEGER NOT NULL DEFAULT 1 CHECK (is_spoiler IN (0, 1)),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) CHECK (created_at GLOB '????-??-??T??:??:??*Z' AND julianday(created_at) IS NOT NULL),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) CHECK (updated_at GLOB '????-??-??T??:??:??*Z' AND julianday(updated_at) IS NOT NULL)
) STRICT;
CREATE INDEX notes_game_idx ON notes(game_id, updated_at);
