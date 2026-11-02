-- Stable cross-provider identities. A confirmed tuple belongs to one work;
-- conflicting tuples remain as evidence until the user resolves them.
CREATE TABLE game_external_ids (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(trim(id)) > 0),
    game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    provider TEXT NOT NULL CHECK (
        length(trim(provider)) > 0 AND provider = trim(provider)
    ),
    entity_type TEXT NOT NULL CHECK (entity_type IN ('work', 'release', 'store_app')),
    external_id TEXT NOT NULL CHECK (
        length(trim(external_id)) > 0 AND external_id = trim(external_id)
    ),
    binding_status TEXT NOT NULL CHECK (binding_status IN ('confirmed', 'conflict')),
    origin TEXT NOT NULL CHECK (
        origin IN ('manual', 'import', 'mapping', 'account_sync', 'legacy_migration')
    ),
    source_url TEXT CHECK (source_url IS NULL OR length(trim(source_url)) > 0),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        CHECK (created_at GLOB '????-??-??T??:??:??*Z' AND julianday(created_at) IS NOT NULL),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        CHECK (updated_at GLOB '????-??-??T??:??:??*Z' AND julianday(updated_at) IS NOT NULL),
    UNIQUE (game_id, provider, entity_type, external_id),
    UNIQUE (id, game_id),
    UNIQUE (id, game_id, provider, external_id)
) STRICT;

CREATE UNIQUE INDEX game_external_ids_confirmed_uidx
ON game_external_ids(provider, entity_type, external_id)
WHERE binding_status = 'confirmed';

CREATE INDEX game_external_ids_game_idx
ON game_external_ids(game_id, provider, entity_type);

CREATE INDEX game_external_ids_lookup_idx
ON game_external_ids(provider, entity_type, external_id, binding_status);

-- The complete storefront App object is retained as JSON. One row exists per
-- owning account; a NULL account represents a legacy ownerless App record.
CREATE TABLE game_store_ownerships (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(trim(id)) > 0),
    game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    external_id_id TEXT NOT NULL,
    provider TEXT NOT NULL CHECK (
        length(trim(provider)) > 0 AND provider = trim(provider)
    ),
    store_app_id TEXT NOT NULL CHECK (
        length(trim(store_app_id)) > 0 AND store_app_id = trim(store_app_id)
    ),
    account_id TEXT CHECK (
        account_id IS NULL OR (
            length(trim(account_id)) > 0 AND account_id = trim(account_id)
        )
    ),
    owner_order INTEGER NOT NULL DEFAULT 0 CHECK (owner_order >= 0),
    ownership_status TEXT NOT NULL CHECK (
        ownership_status IN ('owned', 'not_owned', 'unknown')
    ),
    app_json TEXT NOT NULL CHECK (
        json_valid(app_json)
        AND json_type(app_json) = 'object'
        AND json_type(app_json, '$.id') = 'integer'
        AND json_extract(app_json, '$.id') BETWEEN 1 AND 9223372036854775807
        AND CAST(json_extract(app_json, '$.id') AS TEXT) = store_app_id
    ),
    metadata_restored INTEGER NOT NULL DEFAULT 0 CHECK (metadata_restored IN (0, 1)),
    last_synced_at TEXT NOT NULL CHECK (
        last_synced_at GLOB '????-??-??T??:??:??*Z'
        AND julianday(last_synced_at) IS NOT NULL
    ),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        CHECK (created_at GLOB '????-??-??T??:??:??*Z' AND julianday(created_at) IS NOT NULL),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        CHECK (updated_at GLOB '????-??-??T??:??:??*Z' AND julianday(updated_at) IS NOT NULL),
    UNIQUE (external_id_id, account_id),
    UNIQUE (external_id_id, owner_order),
    FOREIGN KEY (external_id_id, game_id)
        REFERENCES game_external_ids(id, game_id) ON DELETE CASCADE,
    FOREIGN KEY (external_id_id, game_id, provider, store_app_id)
        REFERENCES game_external_ids(id, game_id, provider, external_id) ON DELETE CASCADE
) STRICT;

CREATE UNIQUE INDEX game_store_ownerships_ownerless_uidx
ON game_store_ownerships(external_id_id)
WHERE account_id IS NULL;

CREATE INDEX game_store_ownerships_game_idx
ON game_store_ownerships(game_id, provider);

-- Abort before backfill if a legacy HikariField ownership payload cannot be
-- represented without dropping data. The migration transaction then rolls back.
CREATE TEMP TABLE migration_0003_identity_guard (
    ok INTEGER NOT NULL CHECK (ok = 1)
) STRICT;

INSERT INTO migration_0003_identity_guard(ok)
SELECT CASE WHEN EXISTS (
    SELECT 1
    FROM settings
    WHERE substr(key, 1, length('hikarifield.game.')) = 'hikarifield.game.'
      AND (
          substr(key, length('hikarifield.game.') + 1) = ''
          OR NOT EXISTS (
              SELECT 1 FROM games
              WHERE games.id = substr(settings.key, length('hikarifield.game.') + 1)
          )
          OR json_type(value_json, '$.app') IS NOT 'object'
          OR json_type(value_json, '$.app.id') IS NOT 'integer'
          OR json_extract(value_json, '$.app.id') NOT BETWEEN 1 AND 9223372036854775807
          OR json_type(value_json, '$.owners') IS NOT 'array'
          OR EXISTS (
              SELECT 1
              FROM json_each(settings.value_json, '$.owners') AS owner
              WHERE owner.type IS NOT 'integer'
                 OR owner.value NOT BETWEEN 1 AND 9223372036854775807
          )
      )
) THEN 0 ELSE 1 END;

DROP TABLE migration_0003_identity_guard;

-- Backfill all identities already present in v1/v2 representations. A tuple
-- seen on multiple games is retained for every game as a conflict.
WITH candidates AS (
    SELECT
        game_id,
        lower(trim(provider)) AS provider,
        CASE
            WHEN lower(trim(provider)) IN ('steam', 'hikarifield') THEN 'store_app'
            WHEN lower(trim(provider)) = 'dlsite' THEN 'release'
            ELSE 'work'
        END AS entity_type,
        CASE
            WHEN lower(trim(provider)) = 'vndb' THEN lower(trim(remote_id))
            WHEN lower(trim(provider)) IN (
                    'steam', 'hikarifield', 'bangumi', 'hikarinagi', 'ymgal'
                 )
                 AND trim(remote_id) NOT GLOB '*[^0-9]*'
                 AND length(ltrim(trim(remote_id), '0')) BETWEEN 1 AND 19
                 AND CAST(trim(remote_id) AS INTEGER)
                     BETWEEN 1 AND 9223372036854775807
                THEN CAST(CAST(trim(remote_id) AS INTEGER) AS TEXT)
            ELSE trim(remote_id)
        END AS external_id,
        CASE WHEN is_user_edited = 1 THEN 'manual' ELSE 'import' END AS origin,
        NULLIF(trim(source_url), '') AS source_url,
        fetched_at AS observed_at
    FROM metadata_records
    WHERE remote_id IS NOT NULL AND trim(remote_id) <> ''

    UNION ALL

    SELECT
        game_id,
        'steam',
        'store_app',
        CAST(steam_app_id AS TEXT),
        'import',
        NULL,
        created_at
    FROM game_installations
    WHERE steam_app_id IS NOT NULL

    UNION ALL

    SELECT
        substr(key, length('hikarifield.game.') + 1),
        'hikarifield',
        'store_app',
        CAST(json_extract(value_json, '$.app.id') AS TEXT),
        'account_sync',
        'https://store.hikarifield.co.jp/',
        updated_at
    FROM settings
    WHERE substr(key, 1, length('hikarifield.game.')) = 'hikarifield.game.'
),
tuple_counts AS (
    SELECT provider, entity_type, external_id, count(DISTINCT game_id) AS game_count
    FROM candidates
    GROUP BY provider, entity_type, external_id
),
distinct_candidates AS (
    SELECT
        game_id,
        provider,
        entity_type,
        external_id,
        min(CASE origin
            WHEN 'manual' THEN 0
            WHEN 'mapping' THEN 1
            WHEN 'account_sync' THEN 2
            WHEN 'import' THEN 3
            ELSE 4
        END) AS origin_rank,
        min(source_url) AS source_url,
        min(observed_at) AS first_observed_at,
        max(observed_at) AS last_observed_at
    FROM candidates
    GROUP BY game_id, provider, entity_type, external_id
)
INSERT INTO game_external_ids(
    id, game_id, provider, entity_type, external_id, binding_status,
    origin, source_url, created_at, updated_at
)
SELECT
    'external:' || json_array(
        candidate.game_id,
        candidate.provider,
        candidate.entity_type,
        candidate.external_id
    ),
    candidate.game_id,
    candidate.provider,
    candidate.entity_type,
    candidate.external_id,
    CASE WHEN tuple_counts.game_count > 1 THEN 'conflict' ELSE 'confirmed' END,
    CASE candidate.origin_rank
        WHEN 0 THEN 'manual'
        WHEN 1 THEN 'mapping'
        WHEN 2 THEN 'account_sync'
        WHEN 3 THEN 'import'
        ELSE 'legacy_migration'
    END,
    candidate.source_url,
    candidate.first_observed_at,
    candidate.last_observed_at
FROM distinct_candidates AS candidate
JOIN tuple_counts
  ON tuple_counts.provider = candidate.provider
 AND tuple_counts.entity_type = candidate.entity_type
 AND tuple_counts.external_id = candidate.external_id;

-- Preserve each HikariField owner separately and retain the complete App JSON.
WITH legacy AS (
    SELECT
        substr(key, length('hikarifield.game.') + 1) AS game_id,
        value_json,
        updated_at
    FROM settings
    WHERE substr(key, 1, length('hikarifield.game.')) = 'hikarifield.game.'
),
legacy_accounts AS (
    SELECT DISTINCT
        legacy.game_id,
        legacy.value_json,
        legacy.updated_at,
        CAST(owner.value AS TEXT) AS account_id
    FROM legacy
    JOIN json_each(legacy.value_json, '$.owners') AS owner
),
owned_rows AS (
    SELECT
        account.game_id,
        CAST(account.value_json -> '$.app.id' AS TEXT) AS store_app_id,
        json_extract(account.value_json, '$.app') AS app_json,
        account.account_id,
        row_number() OVER (
            PARTITION BY
                account.game_id,
                CAST(account.value_json -> '$.app.id' AS TEXT)
            ORDER BY CAST(account.account_id AS INTEGER), account.account_id
        ) - 1 AS owner_order,
        CASE
            WHEN json_type(account.value_json, '$.app.have') = 'integer'
             AND json_extract(account.value_json, '$.app.have') = 1
            THEN 'owned'
            WHEN json_type(account.value_json, '$.app.have') = 'integer'
            THEN 'not_owned'
            ELSE 'unknown'
        END AS ownership_status,
        CASE
            WHEN json_extract(account.value_json, '$.metadata_restored') = 1 THEN 1
            ELSE 0
        END AS metadata_restored,
        account.updated_at
    FROM legacy_accounts AS account
),
ownership_rows AS (
    SELECT
        game_id,
        store_app_id,
        app_json,
        account_id,
        owner_order,
        ownership_status,
        metadata_restored,
        updated_at
    FROM owned_rows

    UNION ALL

    SELECT
        legacy.game_id,
        CAST(legacy.value_json -> '$.app.id' AS TEXT),
        json_extract(legacy.value_json, '$.app'),
        NULL,
        0,
        CASE
            WHEN json_type(legacy.value_json, '$.app.have') = 'integer'
             AND json_extract(legacy.value_json, '$.app.have') = 1
            THEN 'owned'
            WHEN json_type(legacy.value_json, '$.app.have') = 'integer'
            THEN 'not_owned'
            ELSE 'unknown'
        END,
        CASE
            WHEN json_extract(legacy.value_json, '$.metadata_restored') = 1 THEN 1
            ELSE 0
        END,
        legacy.updated_at
    FROM legacy
    WHERE json_array_length(legacy.value_json, '$.owners') = 0
)
INSERT INTO game_store_ownerships(
    id, game_id, external_id_id, provider, store_app_id, account_id,
    owner_order, ownership_status, app_json, metadata_restored,
    last_synced_at, created_at, updated_at
)
SELECT
    'ownership:' || json_array(
        ownership.game_id,
        'hikarifield',
        ownership.account_id,
        ownership.store_app_id
    ),
    ownership.game_id,
    external.id,
    'hikarifield',
    ownership.store_app_id,
    ownership.account_id,
    ownership.owner_order,
    ownership.ownership_status,
    ownership.app_json,
    ownership.metadata_restored,
    ownership.updated_at,
    ownership.updated_at,
    ownership.updated_at
FROM ownership_rows AS ownership
JOIN game_external_ids AS external
  ON external.game_id = ownership.game_id
 AND external.provider = 'hikarifield'
 AND external.entity_type = 'store_app'
 AND external.external_id = ownership.store_app_id;
