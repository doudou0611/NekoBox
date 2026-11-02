-- Domain-owned state. Legacy columns and settings keys remain readable projections
-- only until the backup, sync and IPC layers finish their 0004 adapters.

-- Existing migrated keys are validated before any 0004 backfill. The trigger's
-- message names the exact settings key and the structural requirement, so a
-- failed transaction can be diagnosed without guessing which legacy row was bad.
CREATE TEMP TABLE migration_0004_invalid (
    reason TEXT NOT NULL CHECK (length(trim(reason)) > 0)
) STRICT;
CREATE TEMP TRIGGER migration_0004_abort_invalid
BEFORE INSERT ON migration_0004_invalid
BEGIN
    SELECT RAISE(ROLLBACK, NEW.reason);
END;

INSERT INTO migration_0004_invalid(reason)
SELECT
    '0004 metadata.locked key=' || settings.key ||
    ' expected an existing game and JSON boolean'
FROM settings
WHERE substr(key, 1, length('metadata.locked.')) = 'metadata.locked.'
  AND (
      substr(key, length('metadata.locked.') + 1) = ''
      OR NOT EXISTS (
          SELECT 1 FROM games
          WHERE games.id = substr(settings.key, length('metadata.locked.') + 1)
      )
      OR json_type(value_json, '$') NOT IN ('true', 'false')
  )
UNION ALL
SELECT
    '0004 metadata.priority key=' || settings.key ||
    ' expected an existing game and an array of unique non-empty source strings'
FROM settings
WHERE substr(key, 1, length('metadata.priority.')) = 'metadata.priority.'
  AND (
      substr(key, length('metadata.priority.') + 1) = ''
      OR NOT EXISTS (
          SELECT 1 FROM games
          WHERE games.id = substr(settings.key, length('metadata.priority.') + 1)
      )
      OR json_type(value_json, '$') <> 'array'
      OR EXISTS (
          SELECT 1
          FROM json_each(settings.value_json, '$') item
          WHERE item.type <> 'text'
             OR length(trim(item.value)) = 0
      )
      OR EXISTS (
          SELECT item.value
          FROM json_each(settings.value_json, '$') item
          GROUP BY item.value
          HAVING count(*) > 1
      )
  )
UNION ALL
SELECT
    '0004 metadata.field_orders key=' || settings.key ||
    ' expected an existing game and an object of non-empty source arrays'
FROM settings
WHERE substr(key, 1, length('metadata.field_orders.')) = 'metadata.field_orders.'
  AND (
      substr(key, length('metadata.field_orders.') + 1) = ''
      OR NOT EXISTS (
          SELECT 1 FROM games
          WHERE games.id = substr(settings.key, length('metadata.field_orders.') + 1)
      )
      OR json_type(value_json, '$') <> 'object'
      OR EXISTS (
          SELECT 1
          FROM json_each(settings.value_json, '$') field
          WHERE length(trim(field.key)) = 0
             OR field.type <> 'array'
             OR EXISTS (
                 SELECT 1
                 FROM json_each(field.value) source
                 WHERE source.type <> 'text'
                    OR length(trim(source.value)) = 0
             )
             OR EXISTS (
                 SELECT source.value
                 FROM json_each(field.value) source
                 GROUP BY source.value
                 HAVING count(*) > 1
             )
      )
  )
UNION ALL
SELECT
    '0004 metadata.override_groups key=' || settings.key ||
    ' expected an existing game and an array of unique non-empty field groups'
FROM settings
WHERE substr(key, 1, length('metadata.override_groups.')) = 'metadata.override_groups.'
  AND (
      substr(key, length('metadata.override_groups.') + 1) = ''
      OR NOT EXISTS (
          SELECT 1 FROM games
          WHERE games.id = substr(settings.key, length('metadata.override_groups.') + 1)
      )
      OR json_type(value_json, '$') <> 'array'
      OR EXISTS (
          SELECT 1
          FROM json_each(settings.value_json, '$') item
          WHERE item.type <> 'text' OR length(trim(item.value)) = 0
      )
      OR EXISTS (
          SELECT item.value
          FROM json_each(settings.value_json, '$') item
          GROUP BY item.value
          HAVING count(*) > 1
      )
  )
UNION ALL
SELECT
    '0004 metadata.generated_title key=' || settings.key ||
    ' expected an existing game and JSON boolean'
FROM settings
WHERE substr(key, 1, length('metadata.generated_title.')) = 'metadata.generated_title.'
  AND (
      substr(key, length('metadata.generated_title.') + 1) = ''
      OR NOT EXISTS (
          SELECT 1 FROM games
          WHERE games.id = substr(settings.key, length('metadata.generated_title.') + 1)
      )
      OR json_type(value_json, '$') NOT IN ('true', 'false')
  )
UNION ALL
SELECT
    '0004 launch.preferred key=' || settings.key ||
    ' expected an existing installation belonging to the key game'
FROM settings
WHERE substr(key, 1, length('launch.preferred.')) = 'launch.preferred.'
  AND (
      substr(key, length('launch.preferred.') + 1) = ''
      OR json_type(value_json, '$') <> 'text'
      OR NOT EXISTS (
          SELECT 1
          FROM game_installations installation
          WHERE installation.id = json_extract(settings.value_json, '$')
            AND installation.game_id =
                substr(settings.key, length('launch.preferred.') + 1)
      )
  )
UNION ALL
SELECT
    '0004 launch.origin key=' || settings.key ||
    ' expected an existing installation and a supported import origin'
FROM settings
WHERE substr(key, 1, length('launch.origin.')) = 'launch.origin.'
  AND (
      substr(key, length('launch.origin.') + 1) = ''
      OR NOT EXISTS (
          SELECT 1 FROM game_installations
          WHERE id = substr(settings.key, length('launch.origin.') + 1)
      )
      OR json_type(value_json, '$') <> 'text'
      OR json_extract(value_json, '$') NOT IN (
          'local_scan', 'manual', 'steam', 'hikarifield', 'imported', 'unknown'
      )
  )
UNION ALL
SELECT
    '0004 launch.idle key=' || settings.key ||
    ' expected an existing installation and null or an integer from 1 to 120'
FROM settings
WHERE substr(key, 1, length('launch.idle.')) = 'launch.idle.'
  AND (
      substr(key, length('launch.idle.') + 1) = ''
      OR NOT EXISTS (
          SELECT 1 FROM game_installations
          WHERE id = substr(settings.key, length('launch.idle.') + 1)
      )
      OR json_type(value_json, '$') NOT IN ('null', 'integer')
      OR (
          json_type(value_json, '$') = 'integer'
          AND json_extract(value_json, '$') NOT BETWEEN 1 AND 120
      )
  )
UNION ALL
SELECT
    '0004 launch.tools key=' || settings.key ||
    ' expected an existing installation and [boolean|null,boolean|null]'
FROM settings
WHERE substr(key, 1, length('launch.tools.')) = 'launch.tools.'
  AND (
      substr(key, length('launch.tools.') + 1) = ''
      OR NOT EXISTS (
          SELECT 1 FROM game_installations
          WHERE id = substr(settings.key, length('launch.tools.') + 1)
      )
      OR json_type(value_json, '$') <> 'array'
      OR json_array_length(value_json, '$') <> 2
      OR json_type(value_json, '$[0]') NOT IN ('null', 'true', 'false')
      OR json_type(value_json, '$[1]') NOT IN ('null', 'true', 'false')
  )
UNION ALL
SELECT
    '0004 playtime.corrections key=' || settings.key ||
    ' expected an existing session and an array of valid correction objects'
FROM settings
WHERE substr(key, 1, length('playtime.corrections.')) = 'playtime.corrections.'
  AND (
      substr(key, length('playtime.corrections.') + 1) = ''
      OR NOT EXISTS (
          SELECT 1 FROM play_sessions
          WHERE id = substr(settings.key, length('playtime.corrections.') + 1)
      )
      OR json_type(value_json, '$') <> 'array'
      OR EXISTS (
          SELECT 1
          FROM json_each(settings.value_json, '$') correction
          WHERE correction.type <> 'object'
             OR json_type(correction.value, '$.previous_seconds') IS NOT 'integer'
             OR json_extract(correction.value, '$.previous_seconds') < 0
             OR json_type(correction.value, '$.duration_seconds') IS NOT 'integer'
             OR json_extract(correction.value, '$.duration_seconds') < 0
             OR json_extract(correction.value, '$.duration_seconds') > 315360000
             OR json_type(correction.value, '$.reason') IS NOT 'text'
             OR length(trim(json_extract(correction.value, '$.reason'))) = 0
             OR json_type(correction.value, '$.corrected_at') IS NOT 'text'
             OR json_extract(correction.value, '$.corrected_at')
                NOT GLOB '????-??-??T??:??:??*Z'
             OR julianday(json_extract(correction.value, '$.corrected_at')) IS NULL
      )
  )
UNION ALL
SELECT
    '0004 playtime.checkpoint key=' || settings.key ||
    ' expected an existing session and a valid occurred_at/duration object'
FROM settings
WHERE substr(key, 1, length('playtime.checkpoint.')) = 'playtime.checkpoint.'
  AND (
      substr(key, length('playtime.checkpoint.') + 1) = ''
      OR NOT EXISTS (
          SELECT 1 FROM play_sessions
          WHERE id = substr(settings.key, length('playtime.checkpoint.') + 1)
      )
      OR json_type(value_json, '$') <> 'object'
      OR json_type(value_json, '$.occurred_at') IS NOT 'text'
      OR json_extract(value_json, '$.occurred_at')
         NOT GLOB '????-??-??T??:??:??*Z'
      OR julianday(json_extract(value_json, '$.occurred_at')) IS NULL
      OR json_type(value_json, '$.duration_seconds') IS NOT 'integer'
      OR json_extract(value_json, '$.duration_seconds') NOT BETWEEN 0 AND 315360000
  )
UNION ALL
SELECT
    '0004 cloud_sync.device expected a non-empty UUID device_id'
FROM settings
WHERE key = 'cloud_sync.device'
  AND (
      json_type(value_json, '$.device_id') IS NOT 'text'
      OR length(trim(json_extract(value_json, '$.device_id'))) = 0
      OR length(json_extract(value_json, '$.device_id')) <> 36
      OR json_extract(value_json, '$.device_id')
         NOT GLOB '????????-????-????-????-????????????'
  )
UNION ALL
SELECT
    '0004 manual metadata_records id=' || metadata_records.id ||
    ' field=' || metadata_records.field_name ||
    ' expected text value or null/clear marker'
FROM metadata_records
WHERE provider = 'manual'
  AND is_user_edited = 1
  AND field_name <> 'source_rating'
  AND json_type(value_json, '$') NOT IN ('text', 'null')
UNION ALL
SELECT
    '0004 manual metadata_records id=' || metadata_records.id ||
    ' field=source_rating expected null or a numeric string from 0 to 10'
FROM metadata_records
WHERE provider = 'manual'
  AND is_user_edited = 1
  AND field_name = 'source_rating'
  AND (
      json_type(value_json, '$') NOT IN ('text', 'null')
      OR (
          json_type(value_json, '$') = 'text'
          AND json_extract(value_json, '$') <> ''
          AND (
              NOT json_valid('[' || trim(json_extract(value_json, '$')) || ']')
              OR json_type(
                  '[' || trim(json_extract(value_json, '$')) || ']',
                  '$[0]'
              ) NOT IN ('integer', 'real')
              OR CAST(json_extract(value_json, '$') AS REAL) NOT BETWEEN 0 AND 10
          )
      )
  );

CREATE TABLE game_player_state (
    game_id TEXT PRIMARY KEY NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    status TEXT NOT NULL CHECK (status IN ('not_started', 'playing', 'paused', 'completed', 'dropped', 'pending_confirmation')),
    is_favorite INTEGER NOT NULL CHECK (is_favorite IN (0, 1)),
    is_hidden INTEGER NOT NULL CHECK (is_hidden IN (0, 1)),
    user_rating REAL CHECK (user_rating BETWEEN 0 AND 10),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) CHECK (updated_at GLOB '????-??-??T??:??:??*Z' AND julianday(updated_at) IS NOT NULL)
) STRICT;

INSERT INTO game_player_state(game_id, status, is_favorite, is_hidden, user_rating, updated_at)
SELECT id, status, is_favorite, is_hidden, user_rating, updated_at
FROM games;

CREATE TABLE metadata_overrides (
    game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    field_name TEXT NOT NULL CHECK (length(trim(field_name)) > 0),
    value_json TEXT NOT NULL CHECK (json_valid(value_json)),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) CHECK (updated_at GLOB '????-??-??T??:??:??*Z' AND julianday(updated_at) IS NOT NULL),
    PRIMARY KEY (game_id, field_name)
) STRICT;

-- The row's presence is the override marker. JSON null is an explicit clear.
INSERT INTO metadata_overrides(game_id, field_name, value_json, updated_at)
SELECT
    game_id,
    field_name,
    CASE
        WHEN json_type(value_json) = 'text' AND json_extract(value_json, '$') = '' THEN 'null'
        ELSE value_json
    END,
    fetched_at
FROM metadata_records
WHERE provider = 'manual' AND is_user_edited = 1;

CREATE TABLE game_metadata_policies (
    game_id TEXT PRIMARY KEY NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    is_locked INTEGER NOT NULL DEFAULT 0 CHECK (is_locked IN (0, 1)),
    source_priority_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(source_priority_json) AND json_type(source_priority_json) = 'array'),
    field_orders_json TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(field_orders_json) AND json_type(field_orders_json) = 'object'),
    override_groups_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(override_groups_json) AND json_type(override_groups_json) = 'array'),
    generated_title INTEGER NOT NULL DEFAULT 0 CHECK (generated_title IN (0, 1)),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) CHECK (updated_at GLOB '????-??-??T??:??:??*Z' AND julianday(updated_at) IS NOT NULL)
) STRICT;

INSERT INTO game_metadata_policies(
    game_id,
    is_locked,
    source_priority_json,
    field_orders_json,
    override_groups_json,
    generated_title,
    updated_at
)
SELECT
    g.id,
    COALESCE((
        SELECT CASE WHEN json_extract(s.value_json, '$') = 1 THEN 1 ELSE 0 END
        FROM settings s
        WHERE s.key = 'metadata.locked.' || g.id
    ), 0),
    COALESCE((
        SELECT s.value_json
        FROM settings s
        WHERE s.key = 'metadata.priority.' || g.id
    ), '[]'),
    COALESCE((
        SELECT s.value_json
        FROM settings s
        WHERE s.key = 'metadata.field_orders.' || g.id
    ), '{}'),
    COALESCE((
        SELECT s.value_json
        FROM settings s
        WHERE s.key = 'metadata.override_groups.' || g.id
    ), '[]'),
    EXISTS(
        SELECT 1
        FROM settings s
        WHERE s.key = 'metadata.generated_title.' || g.id
          AND json_extract(s.value_json, '$') = 1
    ),
    g.updated_at
FROM games g;

-- Every future game receives the domain rows immediately. Keeping the legacy
-- personal columns as a compatibility projection cannot create a game that has
-- no authority row, and legacy projection writes remain safe during integration.
CREATE TRIGGER games_domain_state_after_insert
AFTER INSERT ON games
BEGIN
    INSERT INTO game_player_state(
        game_id,status,is_favorite,is_hidden,user_rating,updated_at
    ) VALUES(
        NEW.id,NEW.status,NEW.is_favorite,NEW.is_hidden,NEW.user_rating,NEW.updated_at
    );
    INSERT INTO game_metadata_policies(game_id,updated_at)
    VALUES(NEW.id,NEW.updated_at);
END;

CREATE TRIGGER games_player_projection_after_update
AFTER UPDATE OF status,is_favorite,is_hidden,user_rating ON games
BEGIN
    UPDATE game_player_state
    SET status=NEW.status,
        is_favorite=NEW.is_favorite,
        is_hidden=NEW.is_hidden,
        user_rating=NEW.user_rating,
        updated_at=NEW.updated_at
    WHERE game_id=NEW.id;
END;

ALTER TABLE game_installations
    ADD COLUMN device_id TEXT NOT NULL DEFAULT 'legacy-local' CHECK (length(trim(device_id)) > 0);
ALTER TABLE game_installations
    ADD COLUMN normalized_path TEXT NOT NULL DEFAULT 'legacy-invalid' CHECK (length(trim(normalized_path)) > 0);
ALTER TABLE game_installations
    ADD COLUMN path_case_sensitive INTEGER NOT NULL DEFAULT 1 CHECK (path_case_sensitive IN (0, 1));
ALTER TABLE game_installations
    ADD COLUMN availability TEXT NOT NULL DEFAULT 'unverified' CHECK (availability IN ('available', 'missing', 'unverified'));
ALTER TABLE game_installations
    ADD COLUMN removed_at TEXT CHECK (removed_at IS NULL OR (removed_at GLOB '????-??-??T??:??:??*Z' AND julianday(removed_at) IS NOT NULL));
ALTER TABLE game_installations
    ADD COLUMN import_origin TEXT NOT NULL DEFAULT 'local_scan' CHECK (import_origin IN ('local_scan', 'manual', 'steam', 'hikarifield', 'imported', 'unknown'));
ALTER TABLE game_installations
    ADD COLUMN idle_timeout_minutes INTEGER CHECK (idle_timeout_minutes BETWEEN 1 AND 120);
ALTER TABLE game_installations
    ADD COLUMN use_locale_emulator INTEGER CHECK (use_locale_emulator IN (0, 1));
ALTER TABLE game_installations
    ADD COLUMN use_magpie INTEGER CHECK (use_magpie IN (0, 1));

-- Windows drive/UNC paths use this platform's case-insensitive lookup. POSIX
-- paths retain their exact byte spelling.
UPDATE game_installations
SET
    device_id = COALESCE((
        SELECT json_extract(value_json, '$.device_id')
        FROM settings
        WHERE key = 'cloud_sync.device'
    ), 'legacy-local'),
    normalized_path = CASE
        WHEN lower(substr(absolute_path, 1, 8)) = '\\?\unc\'
            THEN '//' || lower(replace(substr(absolute_path, 9), '\', '/'))
        WHEN substr(absolute_path, 1, 4) = '\\?\'
            THEN lower(replace(substr(absolute_path, 5), '\', '/'))
        WHEN substr(absolute_path, 2, 1) = ':'
             AND substr(absolute_path, 3, 1) IN ('\', '/')
            THEN lower(replace(absolute_path, '\', '/'))
        WHEN substr(absolute_path, 1, 2) = '\\'
            THEN lower(replace(absolute_path, '\', '/'))
        ELSE absolute_path
    END,
    path_case_sensitive = CASE
        WHEN substr(absolute_path, 2, 1) = ':'
             AND substr(absolute_path, 3, 1) IN ('\', '/')
            THEN 0
        WHEN substr(absolute_path, 1, 2) = '\\'
            THEN 0
        WHEN lower(substr(absolute_path, 1, 8)) = '\\?\unc\'
            THEN 0
        WHEN substr(absolute_path, 1, 4) = '\\?\'
            THEN 0
        ELSE 1
    END,
    removed_at = CASE
        WHEN scan_status = 'ignored' THEN updated_at
        ELSE NULL
    END,
    import_origin = CASE
        WHEN (
            SELECT json_extract(value_json, '$')
            FROM settings
            WHERE key = 'launch.origin.' || game_installations.id
        ) = 'hikarifield' THEN 'hikarifield'
        WHEN source = 'steam' THEN 'steam'
        WHEN source = 'manual' THEN 'manual'
        WHEN source = 'unknown' THEN 'unknown'
        ELSE 'local_scan'
    END,
    idle_timeout_minutes = (
        SELECT CASE
            WHEN json_type(value_json, '$') = 'integer'
                 AND json_extract(value_json, '$') BETWEEN 1 AND 120
                THEN json_extract(value_json, '$')
            ELSE NULL
        END
        FROM settings
        WHERE key = 'launch.idle.' || game_installations.id
    ),
    use_locale_emulator = (
        SELECT CASE
            WHEN json_type(value_json, '$[0]') = 'true' THEN 1
            WHEN json_type(value_json, '$[0]') = 'false' THEN 0
            ELSE NULL
        END
        FROM settings
        WHERE key = 'launch.tools.' || game_installations.id
    ),
    use_magpie = (
        SELECT CASE
            WHEN json_type(value_json, '$[1]') = 'true' THEN 1
            WHEN json_type(value_json, '$[1]') = 'false' THEN 0
            ELSE NULL
        END
        FROM settings
        WHERE key = 'launch.tools.' || game_installations.id
    );

-- Keep path normalization byte-for-byte aligned with
-- domain_state::normalize_installation_path: preserve a leading UNC pair,
-- collapse later duplicate separators, and retain a drive root's trailing '/'.
CREATE TEMP TABLE migration_0004_normalized_paths (
    installation_id TEXT PRIMARY KEY NOT NULL,
    normalized_path TEXT NOT NULL
) STRICT;
INSERT INTO migration_0004_normalized_paths(installation_id, normalized_path)
WITH RECURSIVE
characters(installation_id, remaining, normalized, previous_separator, preserve_leading_pair) AS (
    SELECT
        id,
        normalized_path,
        '',
        0,
        CASE WHEN substr(normalized_path, 1, 2) = '//' THEN 1 ELSE 0 END
    FROM game_installations
    UNION ALL
    SELECT
        installation_id,
        substr(remaining, 2),
        CASE
            WHEN substr(remaining, 1, 1) = '/'
                 AND previous_separator = 1
                 AND NOT (preserve_leading_pair = 1 AND normalized = '/')
                THEN normalized
            ELSE normalized || substr(remaining, 1, 1)
        END,
        CASE WHEN substr(remaining, 1, 1) = '/' THEN 1 ELSE 0 END,
        preserve_leading_pair
    FROM characters
    WHERE remaining <> ''
),
completed AS (
    SELECT installation_id, normalized
    FROM characters
    WHERE remaining = ''
)
SELECT
    completed.installation_id,
    CASE
        WHEN length(completed.normalized) > 1
             AND substr(completed.normalized, -1, 1) = '/'
             AND NOT (
                 installations.path_case_sensitive = 0
                 AND length(completed.normalized) = 3
                 AND substr(completed.normalized, 2, 1) = ':'
             )
            THEN substr(completed.normalized, 1, length(completed.normalized) - 1)
        ELSE completed.normalized
    END
FROM completed
JOIN game_installations installations
  ON installations.id = completed.installation_id;
UPDATE game_installations
SET normalized_path = (
    SELECT normalized_path
    FROM migration_0004_normalized_paths
    WHERE installation_id = game_installations.id
);
DROP TABLE migration_0004_normalized_paths;

INSERT INTO migration_0004_invalid(reason)
SELECT
    '0004 active installation path collision device_id=' || device_id ||
    ' normalized_path=' || normalized_path ||
    ' installation_ids=' || group_concat(id, ',')
FROM game_installations
WHERE removed_at IS NULL
GROUP BY device_id, normalized_path
HAVING count(*) > 1;

CREATE UNIQUE INDEX game_installations_device_identity_uq
    ON game_installations(id, game_id, device_id);
CREATE UNIQUE INDEX game_installations_active_normalized_path_uq
    ON game_installations(device_id, normalized_path)
    WHERE removed_at IS NULL;
CREATE INDEX game_installations_normalized_path_idx
    ON game_installations(normalized_path);

CREATE TABLE game_default_installations (
    game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    device_id TEXT NOT NULL CHECK (length(trim(device_id)) > 0),
    installation_id TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) CHECK (updated_at GLOB '????-??-??T??:??:??*Z' AND julianday(updated_at) IS NOT NULL),
    PRIMARY KEY (game_id, device_id),
    FOREIGN KEY (installation_id, game_id, device_id)
        REFERENCES game_installations(id, game_id, device_id) ON DELETE CASCADE
) STRICT;

INSERT INTO game_default_installations(game_id, device_id, installation_id, updated_at)
SELECT
    g.id,
    i.device_id,
    i.id,
    COALESCE(s.updated_at, g.updated_at)
FROM settings s
JOIN games g ON s.key = 'launch.preferred.' || g.id
JOIN game_installations i
  ON i.id = json_extract(s.value_json, '$')
 AND i.game_id = g.id
;

ALTER TABLE play_sessions
    ADD COLUMN origin_kind TEXT NOT NULL DEFAULT 'automatic' CHECK (origin_kind IN ('automatic', 'manual_entry', 'external_import'));
ALTER TABLE play_sessions
    ADD COLUMN origin_device_id TEXT NOT NULL DEFAULT 'legacy-local' CHECK (length(trim(origin_device_id)) > 0);
ALTER TABLE play_sessions
    ADD COLUMN updated_at TEXT NOT NULL DEFAULT '1970-01-01T00:00:00Z' CHECK (updated_at GLOB '????-??-??T??:??:??*Z' AND julianday(updated_at) IS NOT NULL);

UPDATE play_sessions
SET
    origin_kind = CASE
        WHEN install_id IS NULL OR end_reason = 'manual_entry' THEN 'manual_entry'
        ELSE 'automatic'
    END,
    origin_device_id = COALESCE(
        (SELECT device_id FROM game_installations WHERE id = play_sessions.install_id),
        (
            SELECT json_extract(value_json, '$.device_id')
            FROM settings
            WHERE key = 'cloud_sync.device'
              AND json_type(value_json, '$.device_id') = 'text'
        ),
        'legacy-local'
    ),
    updated_at = created_at;

CREATE TABLE play_session_corrections (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(trim(id)) > 0),
    session_id TEXT NOT NULL REFERENCES play_sessions(id) ON DELETE CASCADE,
    sequence INTEGER NOT NULL CHECK (sequence > 0),
    previous_seconds INTEGER NOT NULL CHECK (previous_seconds >= 0),
    duration_seconds INTEGER NOT NULL CHECK (duration_seconds >= 0),
    reason TEXT NOT NULL CHECK (length(trim(reason)) > 0),
    corrected_at TEXT NOT NULL CHECK (corrected_at GLOB '????-??-??T??:??:??*Z' AND julianday(corrected_at) IS NOT NULL),
    UNIQUE (session_id, sequence)
) STRICT;

INSERT INTO play_session_corrections(
    id,
    session_id,
    sequence,
    previous_seconds,
    duration_seconds,
    reason,
    corrected_at
)
SELECT
    p.id || ':correction:' || (j.key + 1),
    p.id,
    j.key + 1,
    json_extract(j.value, '$.previous_seconds'),
    json_extract(j.value, '$.duration_seconds'),
    json_extract(j.value, '$.reason'),
    json_extract(j.value, '$.corrected_at')
FROM play_sessions p
JOIN settings s ON s.key = 'playtime.corrections.' || p.id
JOIN json_each(s.value_json) j;

CREATE INDEX play_session_corrections_session_idx
    ON play_session_corrections(session_id, sequence);

CREATE TABLE play_session_runtime (
    session_id TEXT PRIMARY KEY NOT NULL REFERENCES play_sessions(id) ON DELETE CASCADE,
    occurred_at TEXT NOT NULL CHECK (occurred_at GLOB '????-??-??T??:??:??*Z' AND julianday(occurred_at) IS NOT NULL),
    duration_seconds INTEGER NOT NULL CHECK (duration_seconds >= 0),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) CHECK (updated_at GLOB '????-??-??T??:??:??*Z' AND julianday(updated_at) IS NOT NULL)
) STRICT;

INSERT INTO play_session_runtime(session_id, occurred_at, duration_seconds, updated_at)
SELECT
    p.id,
    json_extract(s.value_json, '$.occurred_at'),
    json_extract(s.value_json, '$.duration_seconds'),
    s.updated_at
FROM play_sessions p
JOIN settings s ON s.key = 'playtime.checkpoint.' || p.id
;

-- Fail the whole migration before deleting any legacy key when a backfill is
-- incomplete or active paths collide.
CREATE TEMP TABLE _migration_0004_validation (
    ok INTEGER NOT NULL CHECK (ok = 1)
) STRICT;
INSERT INTO _migration_0004_validation(ok)
SELECT
    (SELECT count(*) FROM game_player_state) = (SELECT count(*) FROM games)
    AND (SELECT count(*) FROM game_metadata_policies) = (SELECT count(*) FROM games)
    AND (SELECT count(*) FROM metadata_overrides) = (
        SELECT count(*) FROM metadata_records
        WHERE provider = 'manual' AND is_user_edited = 1
    )
    AND NOT EXISTS (
        SELECT 1
        FROM game_installations
        WHERE length(trim(normalized_path)) = 0
    )
    AND NOT EXISTS (
        SELECT 1
        FROM game_installations
        WHERE removed_at IS NULL
        GROUP BY device_id, normalized_path
        HAVING count(*) > 1
    )
    AND (SELECT count(*) FROM play_session_corrections) = COALESCE((
        SELECT sum(json_array_length(s.value_json))
        FROM play_sessions p
        JOIN settings s ON s.key = 'playtime.corrections.' || p.id
    ), 0)
    AND (SELECT count(*) FROM play_session_runtime) = (
        SELECT count(*)
        FROM play_sessions p
        JOIN settings s ON s.key = 'playtime.checkpoint.' || p.id
    );
DROP TABLE _migration_0004_validation;
DROP TABLE migration_0004_invalid;

-- These rows now have exactly one write authority in the new tables. Legacy
-- adapters reconstruct the old view on demand from the domain models.
DELETE FROM metadata_records
WHERE provider = 'manual' AND is_user_edited = 1;
DELETE FROM settings
WHERE key LIKE 'metadata.locked.%'
   OR key LIKE 'metadata.priority.%'
   OR key LIKE 'metadata.field_orders.%'
   OR key LIKE 'metadata.override_groups.%'
   OR key LIKE 'metadata.generated_title.%'
   OR key LIKE 'launch.preferred.%'
   OR key LIKE 'launch.origin.%'
   OR key LIKE 'launch.idle.%'
   OR key LIKE 'launch.tools.%'
   OR key LIKE 'playtime.corrections.%'
   OR key LIKE 'playtime.checkpoint.%';
