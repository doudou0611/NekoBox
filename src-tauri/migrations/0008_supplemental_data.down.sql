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
  );

DROP INDEX supplemental_media_refs_snapshot_idx;
DROP INDEX supplemental_media_refs_asset_idx;
DROP TABLE supplemental_media_refs;
DROP INDEX game_supplemental_links_snapshot_idx;
DROP INDEX game_supplemental_links_game_idx;
DROP TABLE game_supplemental_links;
DROP INDEX supplemental_snapshots_fetched_idx;
DROP INDEX supplemental_snapshots_business_key_idx;
DROP TABLE supplemental_snapshots;
