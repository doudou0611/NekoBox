-- Content-addressed resources. Legacy paths remain valid during the migration
-- window; managed imports use assets/<sha256>.
CREATE TABLE assets (
    sha256 TEXT PRIMARY KEY NOT NULL
        CHECK (length(sha256) = 64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
    managed_relative_path TEXT NOT NULL UNIQUE
        CHECK (
            length(trim(managed_relative_path)) > 0
            AND managed_relative_path = trim(managed_relative_path)
            AND managed_relative_path NOT LIKE '/%'
            AND instr(managed_relative_path, char(92)) = 0
        ),
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    media_type TEXT NOT NULL
        CHECK (
            length(trim(media_type)) > 0
            AND media_type = trim(media_type)
        ),
    availability TEXT NOT NULL DEFAULT 'unverified'
        CHECK (availability IN ('available', 'missing', 'unverified')),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        CHECK (
            created_at GLOB '????-??-??T??:??:??*Z'
            AND julianday(created_at) IS NOT NULL
        )
) STRICT;

-- Existing path columns stay authoritative for compatibility. These nullable
-- references are filled only after the corresponding bytes have been verified.
ALTER TABLE games
    ADD COLUMN cover_asset_sha256 TEXT
    REFERENCES assets(sha256) ON DELETE SET NULL;

ALTER TABLE collections
    ADD COLUMN cover_asset_sha256 TEXT
    REFERENCES assets(sha256) ON DELETE SET NULL;

ALTER TABLE screenshots
    ADD COLUMN asset_sha256 TEXT
    REFERENCES assets(sha256) ON DELETE SET NULL;

ALTER TABLE save_snapshots
    ADD COLUMN asset_sha256 TEXT
    REFERENCES assets(sha256) ON DELETE SET NULL;

CREATE INDEX games_cover_asset_sha256_idx
ON games(cover_asset_sha256)
WHERE cover_asset_sha256 IS NOT NULL;

CREATE INDEX collections_cover_asset_sha256_idx
ON collections(cover_asset_sha256)
WHERE cover_asset_sha256 IS NOT NULL;

CREATE INDEX screenshots_asset_sha256_idx
ON screenshots(asset_sha256)
WHERE asset_sha256 IS NOT NULL;

CREATE INDEX save_snapshots_asset_sha256_idx
ON save_snapshots(asset_sha256)
WHERE asset_sha256 IS NOT NULL;

CREATE INDEX assets_availability_idx
ON assets(availability, created_at);


-- Every retained path or explicit reference is visible through one typed view.
-- Legacy paths contribute their content-address filename when it is a valid
-- lowercase SHA-256; settings-backed fonts and backgrounds are included so a
-- shared object is not mistaken for an orphan.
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
  );

-- A changed retained path invalidates its old explicit asset identity. If the
-- new path is content-addressed and already registered, the trigger can point
-- at that verified row immediately.
CREATE TRIGGER games_cover_asset_reconcile_after_insert
AFTER INSERT ON games
WHEN substr(NEW.cover_path, 1, 7) = 'covers/'
 AND length(NEW.cover_path) >= 72
 AND substr(NEW.cover_path, 72, 1) = '.'
 AND substr(NEW.cover_path, 8, 64) NOT GLOB '*[^0-9a-f]*'
BEGIN
    UPDATE games
    SET cover_asset_sha256 = substr(NEW.cover_path, 8, 64)
    WHERE id = NEW.id
      AND EXISTS (SELECT 1 FROM assets WHERE sha256 = substr(NEW.cover_path, 8, 64));
END;

CREATE TRIGGER games_cover_asset_reconcile_after_update
AFTER UPDATE OF cover_path ON games
WHEN NEW.cover_path IS NOT OLD.cover_path
BEGIN
    UPDATE games
    SET cover_asset_sha256 = CASE
        WHEN substr(NEW.cover_path, 1, 7) = 'covers/'
         AND length(NEW.cover_path) >= 72
         AND substr(NEW.cover_path, 72, 1) = '.'
         AND substr(NEW.cover_path, 8, 64) NOT GLOB '*[^0-9a-f]*'
         AND EXISTS (SELECT 1 FROM assets WHERE sha256 = substr(NEW.cover_path, 8, 64))
        THEN substr(NEW.cover_path, 8, 64)
        ELSE NULL
    END
    WHERE id = NEW.id;
END;

CREATE TRIGGER collections_cover_asset_reconcile_after_insert
AFTER INSERT ON collections
WHEN substr(NEW.cover_path, 1, 7) = 'covers/'
 AND length(NEW.cover_path) >= 72
 AND substr(NEW.cover_path, 72, 1) = '.'
 AND substr(NEW.cover_path, 8, 64) NOT GLOB '*[^0-9a-f]*'
BEGIN
    UPDATE collections
    SET cover_asset_sha256 = substr(NEW.cover_path, 8, 64)
    WHERE id = NEW.id
      AND EXISTS (SELECT 1 FROM assets WHERE sha256 = substr(NEW.cover_path, 8, 64));
END;

CREATE TRIGGER collections_cover_asset_reconcile_after_update
AFTER UPDATE OF cover_path ON collections
WHEN NEW.cover_path IS NOT OLD.cover_path
BEGIN
    UPDATE collections
    SET cover_asset_sha256 = CASE
        WHEN substr(NEW.cover_path, 1, 7) = 'covers/'
         AND length(NEW.cover_path) >= 72
         AND substr(NEW.cover_path, 72, 1) = '.'
         AND substr(NEW.cover_path, 8, 64) NOT GLOB '*[^0-9a-f]*'
         AND EXISTS (SELECT 1 FROM assets WHERE sha256 = substr(NEW.cover_path, 8, 64))
        THEN substr(NEW.cover_path, 8, 64)
        ELSE NULL
    END
    WHERE id = NEW.id;
END;

CREATE TRIGGER screenshots_asset_clear_after_path_update
AFTER UPDATE OF absolute_path ON screenshots
WHEN NEW.absolute_path IS NOT OLD.absolute_path
BEGIN
    UPDATE screenshots SET asset_sha256 = NULL WHERE id = NEW.id;
END;

CREATE TRIGGER save_snapshots_asset_reconcile_after_insert
AFTER INSERT ON save_snapshots
WHEN EXISTS (SELECT 1 FROM assets WHERE sha256 = NEW.sha256)
BEGIN
    UPDATE save_snapshots SET asset_sha256 = NEW.sha256 WHERE id = NEW.id;
END;

CREATE TRIGGER save_snapshots_asset_reconcile_after_update
AFTER UPDATE OF sha256, archive_path ON save_snapshots
WHEN NEW.sha256 IS NOT OLD.sha256 OR NEW.archive_path IS NOT OLD.archive_path
BEGIN
    UPDATE save_snapshots
    SET asset_sha256 = CASE
        WHEN EXISTS (SELECT 1 FROM assets WHERE sha256 = NEW.sha256)
        THEN NEW.sha256
        ELSE NULL
    END
    WHERE id = NEW.id;
END;
