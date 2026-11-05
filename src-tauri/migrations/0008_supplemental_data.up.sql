-- Public supplemental data is stored in typed snapshots. Personal account
-- material is deliberately excluded from these shared tables.
CREATE TABLE supplemental_snapshots (
    id TEXT PRIMARY KEY NOT NULL
        CHECK (length(trim(id)) > 0 AND id = trim(id)),
    provider TEXT NOT NULL
        CHECK (length(trim(provider)) > 0 AND provider = trim(provider)),
    subject_type TEXT NOT NULL CHECK (subject_type IN ('work', 'character')),
    subject_id TEXT NOT NULL
        CHECK (length(trim(subject_id)) > 0 AND subject_id = trim(subject_id)),
    kind TEXT NOT NULL CHECK (
        kind IN (
            'story',
            'character_detail',
            'community_ratings',
            'rating_wall',
            'public_reviews'
        )
    ),
    variant TEXT NOT NULL
        CHECK (length(variant) <= 512 AND variant NOT LIKE '%\r%' AND variant NOT LIKE '%\n%'),
    payload_schema_version INTEGER NOT NULL CHECK (payload_schema_version > 0),
    payload_json TEXT NOT NULL CHECK (json_valid(payload_json) AND json_type(payload_json) = 'object'),
    content_sha256 TEXT NOT NULL
        CHECK (length(content_sha256) = 64 AND content_sha256 NOT GLOB '*[^0-9a-f]*'),
    result_state TEXT NOT NULL CHECK (result_state IN ('found', 'not_found')),
    fetched_at TEXT NOT NULL
        CHECK (fetched_at GLOB '????-??-??T??:??:??*Z' AND julianday(fetched_at) IS NOT NULL),
    expires_at TEXT CHECK (
        expires_at IS NULL
        OR (
            expires_at GLOB '????-??-??T??:??:??*Z'
            AND julianday(expires_at) IS NOT NULL
            AND julianday(expires_at) >= julianday(fetched_at)
        )
    ),
    next_cursor TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        CHECK (created_at GLOB '????-??-??T??:??:??*Z' AND julianday(created_at) IS NOT NULL),
    UNIQUE (provider, subject_type, subject_id, kind, variant)
) STRICT;

CREATE INDEX supplemental_snapshots_business_key_idx
ON supplemental_snapshots(provider, subject_type, subject_id, kind, variant);

CREATE INDEX supplemental_snapshots_fetched_idx
ON supplemental_snapshots(provider, kind, fetched_at);

CREATE TABLE game_supplemental_links (
    id TEXT PRIMARY KEY NOT NULL
        CHECK (length(trim(id)) > 0 AND id = trim(id)),
    game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    snapshot_id TEXT NOT NULL
        REFERENCES supplemental_snapshots(id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (length(trim(role)) > 0 AND role = trim(role)),
    binding_fingerprint TEXT NOT NULL
        CHECK (length(trim(binding_fingerprint)) > 0 AND binding_fingerprint = trim(binding_fingerprint)),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        CHECK (updated_at GLOB '????-??-??T??:??:??*Z' AND julianday(updated_at) IS NOT NULL),
    UNIQUE (game_id, snapshot_id, role)
) STRICT;

CREATE INDEX game_supplemental_links_game_idx
ON game_supplemental_links(game_id, role);

CREATE INDEX game_supplemental_links_snapshot_idx
ON game_supplemental_links(snapshot_id);

CREATE TABLE supplemental_media_refs (
    snapshot_id TEXT NOT NULL
        REFERENCES supplemental_snapshots(id) ON DELETE CASCADE,
    content_revision TEXT NOT NULL
        CHECK (length(trim(content_revision)) > 0 AND content_revision = trim(content_revision)),
    slot_key TEXT NOT NULL
        CHECK (
            length(trim(slot_key)) > 0
            AND slot_key = trim(slot_key)
            AND slot_key NOT LIKE '%\r%'
            AND slot_key NOT LIKE '%\n%'
        ),
    semantic_role TEXT NOT NULL CHECK (
        semantic_role IN ('portrait', 'figure', 'cover', 'other')
    ),
    source_url TEXT NOT NULL CHECK (
        length(trim(source_url)) > 0
        AND source_url = trim(source_url)
        AND source_url NOT LIKE '%\r%'
        AND source_url NOT LIKE '%\n%'
        AND source_url NOT LIKE '%\0%'
    ),
    asset_sha256 TEXT REFERENCES assets(sha256) ON DELETE SET NULL,
    fetched_at TEXT CHECK (
        fetched_at IS NULL
        OR (
            fetched_at GLOB '????-??-??T??:??:??*Z'
            AND julianday(fetched_at) IS NOT NULL
        )
    ),
    PRIMARY KEY (snapshot_id, content_revision, slot_key)
) STRICT;

CREATE INDEX supplemental_media_refs_asset_idx
ON supplemental_media_refs(asset_sha256)
WHERE asset_sha256 IS NOT NULL;

CREATE INDEX supplemental_media_refs_snapshot_idx
ON supplemental_media_refs(snapshot_id, content_revision);

DROP VIEW asset_refs;

CREATE VIEW asset_refs AS
SELECT
    cover_asset_sha256 AS sha256,
    'game_cover' AS kind,
    id AS entity_id,
    COALESCE(cover_path, '') AS path
FROM games
WHERE cover_asset_sha256 IS NOT NULL
UNION ALL
SELECT
    cover_asset_sha256,
    'collection_cover',
    id,
    COALESCE(cover_path, '')
FROM collections
WHERE cover_asset_sha256 IS NOT NULL
UNION ALL
SELECT
    asset_sha256,
    'screenshot',
    id,
    absolute_path
FROM screenshots
WHERE asset_sha256 IS NOT NULL
UNION ALL
SELECT
    COALESCE(asset_sha256, sha256),
    'save_snapshot',
    id,
    archive_path
FROM save_snapshots
UNION ALL
SELECT
    COALESCE(asset.sha256, substr(json_extract(value_json, '$'), 8, 64)),
    'metadata_cover',
    id,
    json_extract(value_json, '$')
FROM metadata_records
LEFT JOIN assets AS asset
    ON asset.managed_relative_path = json_extract(metadata_records.value_json, '$')
WHERE field_name = 'cover_path'
  AND json_valid(value_json)
  AND json_type(value_json) = 'text'
  AND (
      asset.sha256 IS NOT NULL
      OR (
          substr(json_extract(value_json, '$'), 1, 7) = 'covers/'
          AND length(json_extract(value_json, '$')) >= 72
          AND substr(json_extract(value_json, '$'), 72, 1) = '.'
          AND substr(json_extract(value_json, '$'), 8, 64) NOT GLOB '*[^0-9a-f]*'
      )
  )
UNION ALL
SELECT
    substr(font.value ->> 'filename', 1, 64),
    'font',
    COALESCE(font.value ->> 'id', font.value ->> 'filename'),
    'fonts/' || (font.value ->> 'filename')
FROM settings AS setting,
     json_each(setting.value_json) AS font
WHERE setting.key = 'fonts.library'
  AND json_type(setting.value_json) = 'array'
  AND length(font.value ->> 'filename') >= 65
  AND substr(font.value ->> 'filename', 65, 1) = '.'
  AND substr(font.value ->> 'filename', 1, 64) NOT GLOB '*[^0-9a-f]*'
UNION ALL
SELECT
    COALESCE(asset.sha256, substr(json_extract(background.value, '$.image.path'), 8, 64)),
    'background',
    background.key,
    json_extract(background.value, '$.image.path')
FROM settings AS setting
CROSS JOIN json_each(json_extract(setting.value_json, '$.artwork_compositions')) AS background
LEFT JOIN assets AS asset
    ON asset.managed_relative_path = json_extract(background.value, '$.image.path')
WHERE setting.key = 'app.preferences'
  AND json_type(setting.value_json) = 'object'
  AND (
      asset.sha256 IS NOT NULL
      OR (
          substr(json_extract(background.value, '$.image.path'), 1, 7) = 'covers/'
          AND length(json_extract(background.value, '$.image.path')) >= 72
          AND substr(json_extract(background.value, '$.image.path'), 72, 1) = '.'
          AND substr(json_extract(background.value, '$.image.path'), 8, 64) NOT GLOB '*[^0-9a-f]*'
      )
  )
UNION ALL
SELECT
    media.asset_sha256,
    'supplemental_media',
    media.snapshot_id,
    slot_key
FROM supplemental_media_refs AS media
WHERE media.asset_sha256 IS NOT NULL;
