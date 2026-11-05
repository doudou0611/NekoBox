use super::Database;
use crate::backend::{self, Result};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::collections::BTreeSet;
use std::path::Component;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetAvailability {
    Available,
    Missing,
    Unverified,
}

impl AssetAvailability {
    fn as_str(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Missing => "missing",
            Self::Unverified => "unverified",
        }
    }

    fn parse(value: &str) -> Result<Self> {
        match value {
            "available" => Ok(Self::Available),
            "missing" => Ok(Self::Missing),
            "unverified" => Ok(Self::Unverified),
            _ => Err(backend::invalid("资源可用状态无效。")),
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub sha256: String,
    pub managed_relative_path: String,
    pub size_bytes: u64,
    pub media_type: String,
    pub availability: AssetAvailability,
    pub created_at: String,
}

#[cfg(test)]
#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub struct AssetReferences {
    pub game_covers: u64,
    pub collection_covers: u64,
    pub metadata_covers: u64,
    pub background: u64,
    pub fonts: u64,
    pub screenshots: u64,
    pub save_snapshots: u64,
    pub supplemental_media: u64,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) enum AssetReferenceKind {
    GameCover,
    CollectionCover,
    MetadataCover,
    Background,
    Font,
    Screenshot,
    SaveSnapshot,
    SupplementalMedia,
}

#[cfg(test)]
impl AssetReferenceKind {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "game_cover" => Ok(Self::GameCover),
            "collection_cover" => Ok(Self::CollectionCover),
            "metadata_cover" => Ok(Self::MetadataCover),
            "background" => Ok(Self::Background),
            "font" => Ok(Self::Font),
            "screenshot" => Ok(Self::Screenshot),
            "save_snapshot" => Ok(Self::SaveSnapshot),
            "supplemental_media" => Ok(Self::SupplementalMedia),
            _ => Err(backend::invalid("资源引用类别无效。")),
        }
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct AssetReference {
    pub sha256: String,
    pub kind: AssetReferenceKind,
    pub entity_id: String,
    pub path: String,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum AssetEntity {
    GameCover,
    CollectionCover,
    MetadataCover,
    Screenshot,
    SaveSnapshot,
    Font,
    CustomArtwork,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct AssetCandidate {
    pub entity: AssetEntity,
    pub entity_id: String,
    pub path: String,
    pub expected_sha256: Option<String>,
}

#[cfg(test)]
impl AssetReferences {
    pub fn total(&self) -> u64 {
        self.game_covers
            .saturating_add(self.collection_covers)
            .saturating_add(self.metadata_covers)
            .saturating_add(self.background)
            .saturating_add(self.fonts)
            .saturating_add(self.screenshots)
            .saturating_add(self.save_snapshots)
            .saturating_add(self.supplemental_media)
    }
}

pub(crate) fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Apply the same component-level policy as `AssetStore::resolve` before a
/// database row can retain a relative resource path.
pub(crate) fn valid_relative_path(value: &str) -> bool {
    if value.is_empty()
        || value.len() > 4096
        || value.starts_with('/')
        || value.contains('\\')
        || value.chars().any(char::is_control)
    {
        return false;
    }
    let path = std::path::Path::new(value);
    if !path
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return false;
    }
    let parts = value.split('/').collect::<Vec<_>>();
    if parts.len() > 32 {
        return false;
    }
    parts.into_iter().all(|part| {
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        let windows_reserved = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.chars().count() == 4
            && matches!(stem.chars().nth(3), Some('1'..='9' | '¹' | '²' | '³')));
        !part.is_empty()
            && part != "."
            && part != ".."
            && part.len() <= 240
            && !part.ends_with(['.', ' '])
            && !part.chars().any(|character| "<>:\"|?*".contains(character))
            && !windows_reserved
    })
}

fn row(
    record: &rusqlite::Row<'_>,
) -> rusqlite::Result<(String, String, i64, String, String, String)> {
    Ok((
        record.get(0)?,
        record.get(1)?,
        record.get(2)?,
        record.get(3)?,
        record.get(4)?,
        record.get(5)?,
    ))
}

fn asset(raw: (String, String, i64, String, String, String)) -> Result<Asset> {
    let (sha256, managed_relative_path, size_bytes, media_type, availability, created_at) = raw;
    if size_bytes < 0 {
        return Err(backend::invalid("资源大小记录无效。"));
    }
    Ok(Asset {
        sha256,
        managed_relative_path,
        size_bytes: size_bytes as u64,
        media_type,
        availability: AssetAvailability::parse(&availability)?,
        created_at,
    })
}

impl Database {
    /// Register verified bytes without replacing the content-addressed identity.
    /// A managed path supersedes an older in-place legacy path for the same bytes.
    pub(crate) fn store_asset(
        &self,
        assets: &crate::backend::asset_store::AssetStore,
        sha256: &str,
        relative_path: &str,
        size_bytes: u64,
        media_type: &str,
        availability: AssetAvailability,
    ) -> Result<Asset> {
        if !valid_sha256(sha256) {
            return Err(backend::invalid("资源哈希必须是 64 位小写 SHA-256。"));
        }
        if media_type.len() > 255 || media_type.trim() != media_type || media_type.is_empty() {
            return Err(backend::invalid("资源媒体类型无效。"));
        }
        assets.resolve(relative_path)?;
        let size = i64::try_from(size_bytes).map_err(|_| backend::invalid("资源大小超出范围。"))?;
        self.connection.execute(
            "INSERT INTO assets(
                sha256,managed_relative_path,size_bytes,media_type,availability
             ) VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(sha256) DO UPDATE SET
                managed_relative_path=CASE
                    WHEN assets.managed_relative_path='assets/'||assets.sha256
                    THEN assets.managed_relative_path
                    ELSE excluded.managed_relative_path
                END,
                size_bytes=excluded.size_bytes,
                media_type=excluded.media_type,
                availability=excluded.availability",
            params![
                sha256,
                relative_path,
                size,
                media_type,
                availability.as_str()
            ],
        )?;
        self.get_asset(sha256)?.ok_or_else(backend::missing)
    }

    pub(crate) fn get_asset(&self, sha256: &str) -> Result<Option<Asset>> {
        self.connection
            .query_row(
                "SELECT sha256,managed_relative_path,size_bytes,media_type,availability,created_at
                 FROM assets WHERE sha256=?",
                [sha256],
                row,
            )
            .optional()?
            .map(asset)
            .transpose()
    }

    pub(crate) fn list_assets(&self) -> Result<Vec<Asset>> {
        let mut statement = self.connection.prepare(
            "SELECT sha256,managed_relative_path,size_bytes,media_type,availability,created_at
             FROM assets ORDER BY created_at,sha256",
        )?;
        let rows = statement
            .query_map([], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter().map(asset).collect()
    }

    pub(crate) fn set_asset_availability(
        &self,
        sha256: &str,
        availability: AssetAvailability,
    ) -> Result<bool> {
        if !valid_sha256(sha256) {
            return Err(backend::invalid("资源哈希无效。"));
        }
        Ok(self.connection.execute(
            "UPDATE assets SET availability=? WHERE sha256=?",
            params![availability.as_str(), sha256],
        )? != 0)
    }

    #[cfg(test)]
    pub(crate) fn asset_reference_entries(&self) -> Result<Vec<AssetReference>> {
        let mut statement = self.connection.prepare(
            "SELECT sha256,kind,entity_id,path FROM asset_refs
             ORDER BY sha256,kind,entity_id,path",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        let mut references = BTreeSet::new();
        for row in rows {
            let (sha256, kind, entity_id, path) = row?;
            if !valid_sha256(&sha256) || entity_id.is_empty() || path.is_empty() {
                continue;
            }
            references.insert(AssetReference {
                sha256,
                kind: AssetReferenceKind::parse(&kind)?,
                entity_id,
                path,
            });
        }
        Ok(references.into_iter().collect())
    }

    #[cfg(test)]
    pub(crate) fn asset_references(&self, sha256: &str) -> Result<AssetReferences> {
        if !valid_sha256(sha256) {
            return Err(backend::invalid("资源哈希无效。"));
        }
        let mut references = AssetReferences::default();
        for reference in self
            .asset_reference_entries()?
            .into_iter()
            .filter(|reference| reference.sha256 == sha256)
        {
            let count = match reference.kind {
                AssetReferenceKind::GameCover => &mut references.game_covers,
                AssetReferenceKind::CollectionCover => &mut references.collection_covers,
                AssetReferenceKind::MetadataCover => &mut references.metadata_covers,
                AssetReferenceKind::Background => &mut references.background,
                AssetReferenceKind::Font => &mut references.fonts,
                AssetReferenceKind::Screenshot => &mut references.screenshots,
                AssetReferenceKind::SaveSnapshot => &mut references.save_snapshots,
                AssetReferenceKind::SupplementalMedia => &mut references.supplemental_media,
            };
            *count = count.saturating_add(1);
        }
        Ok(references)
    }

    pub(crate) fn unregistered_asset_candidates(&self) -> Result<Vec<AssetCandidate>> {
        let mut candidates = Vec::new();
        for (entity, table, path_column, expected_column) in [
            (AssetEntity::GameCover, "games", "cover_path", "NULL"),
            (
                AssetEntity::CollectionCover,
                "collections",
                "cover_path",
                "NULL",
            ),
            (
                AssetEntity::Screenshot,
                "screenshots",
                "absolute_path",
                "NULL",
            ),
            (
                AssetEntity::SaveSnapshot,
                "save_snapshots",
                "archive_path",
                "sha256",
            ),
        ] {
            let mut statement = self.connection.prepare(&format!(
                "SELECT id,{path_column},{expected_column}
                 FROM {table}
                 WHERE {path_column} IS NOT NULL AND {path_column}<>''
                   AND {} IS NULL
                 ORDER BY id",
                match entity {
                    AssetEntity::GameCover => "cover_asset_sha256",
                    AssetEntity::CollectionCover => "cover_asset_sha256",
                    AssetEntity::Screenshot => "asset_sha256",
                    AssetEntity::SaveSnapshot => "asset_sha256",
                    _ => unreachable!(),
                }
            ))?;
            let rows = statement
                .query_map([], |row| {
                    let expected = row.get::<_, Option<String>>(2)?;
                    let path = row.get::<_, String>(1)?;
                    Ok(AssetCandidate {
                        entity,
                        entity_id: row.get(0)?,
                        expected_sha256: expected
                            .filter(|value| valid_sha256(value))
                            .or_else(|| image_hash(&path)),
                        path,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            candidates.extend(rows);
        }

        let mut metadata = self.connection.prepare(
            "SELECT id,value_json FROM metadata_records
             WHERE field_name='cover_path' AND json_valid(value_json)
             ORDER BY id",
        )?;
        let metadata_rows = metadata.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in metadata_rows {
            let (id, raw) = row?;
            let Ok(path) = serde_json::from_str::<String>(&raw) else {
                continue;
            };
            let expected_sha256 = image_hash(&path);
            if let Some(hash) = expected_sha256.as_deref() {
                if self.get_asset(hash)?.is_some() {
                    continue;
                }
            }
            candidates.push(AssetCandidate {
                entity: AssetEntity::MetadataCover,
                entity_id: id,
                path,
                expected_sha256,
            });
        }

        let setting_json = |key: &str| -> Result<Option<serde_json::Value>> {
            self.connection
                .query_row(
                    "SELECT value_json FROM settings WHERE key=?",
                    [key],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                .map(|raw| {
                    serde_json::from_str(&raw).map_err(|_| backend::invalid("资源引用设置已损坏。"))
                })
                .transpose()
        };
        if let Some(settings) = setting_json(crate::backend::app_settings::KEY)? {
            for (game_id, composition) in settings
                .get("artwork_compositions")
                .and_then(serde_json::Value::as_object)
                .into_iter()
                .flatten()
            {
                let Some(path) = composition
                    .get("image")
                    .and_then(|image| image.get("path"))
                    .and_then(serde_json::Value::as_str)
                else {
                    continue;
                };
                let expected_sha256 = image_hash(path);
                if let Some(hash) = expected_sha256.as_deref() {
                    if self.get_asset(hash)?.is_some() {
                        continue;
                    }
                }
                candidates.push(AssetCandidate {
                    entity: AssetEntity::CustomArtwork,
                    entity_id: game_id.clone(),
                    path: path.into(),
                    expected_sha256,
                });
            }
        }
        if let Some(fonts) = setting_json(crate::backend::fonts::KEY)? {
            for font in fonts.as_array().into_iter().flatten() {
                let Some(filename) = font.get("filename").and_then(serde_json::Value::as_str)
                else {
                    continue;
                };
                let expected_sha256 = sha256_stem(filename);
                if let Some(hash) = expected_sha256.as_deref() {
                    if self.get_asset(hash)?.is_some() {
                        continue;
                    }
                }
                candidates.push(AssetCandidate {
                    entity: AssetEntity::Font,
                    entity_id: font
                        .get("id")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or(filename)
                        .to_owned(),
                    path: format!("fonts/{filename}"),
                    expected_sha256,
                });
            }
        }
        Ok(candidates)
    }

    pub(crate) fn set_game_cover_asset(&self, game_id: &str, sha256: Option<&str>) -> Result<()> {
        self.set_entity_asset("games", "cover_asset_sha256", "id", game_id, sha256)
    }

    #[cfg(test)]
    pub(crate) fn get_game_cover_asset(&self, game_id: &str) -> Result<Option<String>> {
        self.connection
            .query_row(
                "SELECT cover_asset_sha256 FROM games WHERE id=?",
                [game_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    pub(crate) fn set_collection_cover_asset(
        &self,
        collection_id: &str,
        sha256: Option<&str>,
    ) -> Result<()> {
        self.set_entity_asset(
            "collections",
            "cover_asset_sha256",
            "id",
            collection_id,
            sha256,
        )
    }

    pub(crate) fn set_screenshot_asset(
        &self,
        screenshot_id: &str,
        sha256: Option<&str>,
    ) -> Result<()> {
        self.set_entity_asset("screenshots", "asset_sha256", "id", screenshot_id, sha256)
    }

    pub(crate) fn set_save_snapshot_asset(
        &self,
        snapshot_id: &str,
        sha256: Option<&str>,
    ) -> Result<()> {
        self.set_entity_asset("save_snapshots", "asset_sha256", "id", snapshot_id, sha256)
    }

    fn set_entity_asset(
        &self,
        table: &str,
        asset_column: &str,
        id_column: &str,
        id: &str,
        sha256: Option<&str>,
    ) -> Result<()> {
        if sha256.is_some_and(|value| !valid_sha256(value)) {
            return Err(backend::invalid("资源引用哈希无效。"));
        }
        let changed = self.connection.execute(
            &format!("UPDATE {table} SET {asset_column}=? WHERE {id_column}=?"),
            params![sha256, id],
        )?;
        if changed == 0 {
            return Err(backend::missing());
        }
        Ok(())
    }
}

fn image_hash(path: &str) -> Option<String> {
    let filename = std::path::Path::new(path).file_name()?.to_str()?;
    sha256_stem(filename)
}

fn sha256_stem(filename: &str) -> Option<String> {
    let (hash, extension) = filename.split_once('.')?;
    (!extension.is_empty() && valid_sha256(hash)).then(|| hash.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expected_hashes_use_only_a_lowercase_content_addressed_filename() {
        let hash = "a".repeat(64);
        assert_eq!(
            image_hash(&format!("covers/{hash}.png")),
            Some(hash.clone())
        );
        assert_eq!(image_hash(&format!("/external/{hash}.jpg")), Some(hash));
        assert_eq!(image_hash("covers/manual-card.png"), None);
        assert_eq!(
            sha256_stem(&format!("{}.PNG", "a".repeat(64))),
            Some("a".repeat(64))
        );
        assert_eq!(sha256_stem(&format!("covers/{}.png", "a".repeat(64))), None);
        assert_eq!(sha256_stem(&format!("{}.png", "A".repeat(64))), None);
    }

    #[test]
    fn relative_path_policy_rejects_escape_and_platform_aliases() {
        for invalid in [
            "",
            "../cover.png",
            "covers/../../cover.png",
            "/absolute.png",
            "covers\\cover.png",
            "C:/cover.png",
            "covers/COM1.png",
            "covers/name.",
        ] {
            assert!(!valid_relative_path(invalid), "{invalid}");
        }
        assert!(valid_relative_path("covers/cover.png"));
        assert!(valid_relative_path("save-backups/profile/snapshot.zip"));
    }
}
