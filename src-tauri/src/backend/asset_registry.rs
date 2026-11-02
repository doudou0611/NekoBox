//! On-demand registration for legacy in-place resources.

use super::{asset_store::AssetRecord, invalid, Backend, Result};
use crate::database::assets::{valid_sha256, AssetAvailability, AssetCandidate, AssetEntity};
use crate::domain::protocol::ErrorCode;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub(crate) struct RegistrationReport {
    pub registered: usize,
    pub verified: usize,
    pub missing: usize,
    pub unverified: usize,
    pub failed: usize,
}

pub(crate) fn media_type(path: &str) -> &'static str {
    match Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "zip" => "application/zip",
        "js" | "json" => "application/json",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

/// Record verified bytes before an entity reference is known. This is useful
/// for shared cover caches prepared before a final game ID exists.
pub(crate) fn record_verified_asset(
    backend: &Backend,
    relative_path: &str,
    sha256: &str,
    size_bytes: u64,
) -> Result<AssetRecord> {
    if !valid_sha256(sha256) {
        return Err(invalid("资源哈希必须是 64 位小写 SHA-256。"));
    }
    backend.database()?.store_asset(
        &backend.assets,
        sha256,
        relative_path,
        size_bytes,
        media_type(relative_path),
        AssetAvailability::Available,
    )?;
    Ok(AssetRecord {
        relative_path: relative_path.into(),
        sha256: sha256.into(),
        size_bytes,
        published: false,
    })
}

/// Record bytes that the producer has already written and verified. Producers
/// should use this immediately after publication, before committing their
/// domain row, so the vault never claims success for unchecked bytes.
pub(crate) fn record_verified(
    backend: &Backend,
    entity: AssetEntity,
    entity_id: &str,
    relative_path: &str,
    sha256: &str,
    size_bytes: u64,
) -> Result<AssetRecord> {
    if entity_id.is_empty() {
        return Err(invalid("资源实体标识无效。"));
    }
    let record = record_verified_asset(backend, relative_path, sha256, size_bytes)?;
    connect_entity(
        backend,
        &AssetCandidate {
            entity,
            entity_id: entity_id.into(),
            path: relative_path.into(),
            expected_sha256: Some(sha256.into()),
        },
        sha256,
    )?;
    Ok(record)
}

/// Verify a producer path now and bind its resulting content identity. Paths
/// outside the data root are copied into `assets/`; in-root legacy paths remain
/// in place. This is the general post-write hook for screenshots and archives.
pub(crate) fn register_written_path(
    backend: &Backend,
    entity: AssetEntity,
    entity_id: &str,
    path: &str,
    expected_sha256: Option<&str>,
) -> Result<AssetRecord> {
    if entity_id.is_empty() {
        return Err(invalid("资源实体标识无效。"));
    }
    if expected_sha256.is_some_and(|hash| !valid_sha256(hash)) {
        return Err(invalid("资源预期哈希无效。"));
    }
    let candidate = AssetCandidate {
        entity,
        entity_id: entity_id.into(),
        path: path.into(),
        expected_sha256: expected_sha256.map(str::to_owned),
    };
    let record = observed(backend, &candidate)?;
    backend.database()?.store_asset(
        &backend.assets,
        &record.sha256,
        &record.relative_path,
        record.size_bytes,
        media_type(path),
        AssetAvailability::Available,
    )?;
    connect_entity(backend, &candidate, &record.sha256)?;
    Ok(record)
}

fn unavailable_availability(error: &crate::backend::ServiceError) -> Option<AssetAvailability> {
    match error.0 {
        ErrorCode::NotFound => Some(AssetAvailability::Missing),
        ErrorCode::Conflict | ErrorCode::InvalidResponse => Some(AssetAvailability::Unverified),
        _ => None,
    }
}

fn relative_below_root(root: &Path, raw: &str) -> Option<PathBuf> {
    let path = Path::new(raw);
    let relative = path.strip_prefix(root).ok()?;
    if relative.as_os_str().is_empty() {
        return None;
    }
    Some(relative.to_path_buf())
}

fn observed(backend: &Backend, candidate: &AssetCandidate) -> Result<AssetRecord> {
    let path = Path::new(&candidate.path);
    if path.is_absolute() {
        let relative = relative_below_root(&backend.data_directory, &candidate.path)
            .and_then(|path| path.to_str().map(str::to_owned));
        if let Some(relative) = relative {
            backend
                .assets
                .register_existing(&relative, candidate.expected_sha256.as_deref())
        } else {
            backend.assets.import_file(path)
        }
    } else if crate::database::assets::valid_relative_path(&candidate.path) {
        backend
            .assets
            .register_existing(&candidate.path, candidate.expected_sha256.as_deref())
    } else {
        Err(invalid("旧资源相对路径无效。"))
    }
}

fn remember_unavailable(
    backend: &Backend,
    candidate: &AssetCandidate,
    availability: AssetAvailability,
) -> Result<()> {
    let Some(hash) = candidate.expected_sha256.as_deref() else {
        return Ok(());
    };
    if !valid_sha256(hash) || !crate::database::assets::valid_relative_path(&candidate.path) {
        return Ok(());
    }
    backend.database()?.store_asset(
        &backend.assets,
        hash,
        &candidate.path,
        0,
        media_type(&candidate.path),
        availability,
    )?;
    Ok(())
}

fn connect_entity(backend: &Backend, candidate: &AssetCandidate, hash: &str) -> Result<()> {
    let database = backend.database()?;
    match candidate.entity {
        AssetEntity::GameCover => database.set_game_cover_asset(&candidate.entity_id, Some(hash)),
        AssetEntity::CollectionCover => {
            database.set_collection_cover_asset(&candidate.entity_id, Some(hash))
        }
        AssetEntity::MetadataCover => Ok(()),
        AssetEntity::Screenshot => database.set_screenshot_asset(&candidate.entity_id, Some(hash)),
        AssetEntity::SaveSnapshot => {
            database.set_save_snapshot_asset(&candidate.entity_id, Some(hash))
        }
        AssetEntity::Font | AssetEntity::CustomArtwork => Ok(()),
    }
}

fn register(backend: &Backend) -> Result<RegistrationReport> {
    let candidates = {
        let database = backend.database()?;
        database.unregistered_asset_candidates()?
    };
    let mut report = RegistrationReport::default();
    for candidate in candidates {
        let absolute_source = Path::new(&candidate.path);
        if absolute_source.is_absolute()
            && matches!(
                std::fs::symlink_metadata(absolute_source),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound
            )
        {
            remember_unavailable(backend, &candidate, AssetAvailability::Missing)?;
            report.missing = report.missing.saturating_add(1);
            continue;
        }
        let registration = observed(backend, &candidate);
        let record = match registration {
            Ok(record) => record,
            Err(error) => match unavailable_availability(&error) {
                Some(availability) => {
                    remember_unavailable(backend, &candidate, availability)?;
                    match availability {
                        AssetAvailability::Missing => {
                            report.missing = report.missing.saturating_add(1);
                        }
                        AssetAvailability::Unverified => {
                            report.unverified = report.unverified.saturating_add(1);
                        }
                        AssetAvailability::Available => unreachable!(),
                    }
                    continue;
                }
                None => {
                    report.failed = report.failed.saturating_add(1);
                    continue;
                }
            },
        };
        backend.database()?.store_asset(
            &backend.assets,
            &record.sha256,
            &record.relative_path,
            record.size_bytes,
            media_type(&candidate.path),
            AssetAvailability::Available,
        )?;
        connect_entity(backend, &candidate, &record.sha256)?;
        report.registered = report.registered.saturating_add(1);
    }
    Ok(report)
}

fn verify_registered(
    backend: &Backend,
    report: &mut RegistrationReport,
    only: &std::collections::BTreeSet<String>,
) -> Result<()> {
    let assets = {
        let database = backend.database()?;
        database.list_assets()?
    };
    for asset in assets {
        if !only.contains(&asset.sha256) {
            continue;
        }
        let managed = super::asset_store::AssetStore::managed_relative_path(&asset.sha256)
            .ok()
            .is_some_and(|path| path == asset.managed_relative_path);
        let result = if managed {
            backend.assets.verify_managed(&asset.sha256)
        } else {
            backend
                .assets
                .register_existing(&asset.managed_relative_path, Some(&asset.sha256))
                .map(|record| super::asset_store::AssetStamp {
                    sha256: record.sha256,
                    size_bytes: record.size_bytes,
                })
        };
        match result {
            Ok(stamp) if stamp.size_bytes == asset.size_bytes => {
                backend
                    .database()?
                    .set_asset_availability(&asset.sha256, AssetAvailability::Available)?;
                report.verified = report.verified.saturating_add(1);
            }
            Ok(_) => {
                backend
                    .database()?
                    .set_asset_availability(&asset.sha256, AssetAvailability::Unverified)?;
                report.unverified = report.unverified.saturating_add(1);
            }
            Err(error) => match unavailable_availability(&error) {
                Some(availability) => {
                    backend
                        .database()?
                        .set_asset_availability(&asset.sha256, availability)?;
                    match availability {
                        AssetAvailability::Missing => {
                            report.missing = report.missing.saturating_add(1);
                        }
                        AssetAvailability::Unverified => {
                            report.unverified = report.unverified.saturating_add(1);
                        }
                        AssetAvailability::Available => unreachable!(),
                    }
                }
                None => {
                    report.failed = report.failed.saturating_add(1);
                }
            },
        }
    }
    Ok(())
}

/// Enumeration for backup closure and deletion decisions. The result includes
/// explicit entity references and settings-backed font/background references.
#[cfg(test)]
pub(crate) fn referenced_assets(
    backend: &Backend,
) -> Result<Vec<crate::database::assets::AssetReference>> {
    backend.database()?.asset_reference_entries()
}

/// Full backup owns a fresh verification pass because resources may have
/// changed after the one-time inventory completed.
pub(crate) fn verify_legacy_assets(backend: &Backend) -> Result<RegistrationReport> {
    let existing = {
        let database = backend.database()?;
        database.list_assets()?
    }
    .into_iter()
    .map(|asset| asset.sha256)
    .collect::<std::collections::BTreeSet<_>>();
    let mut report = register(backend)?;
    verify_registered(backend, &mut report, &existing)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::application_backup::Data;
    use sha2::{Digest, Sha256};
    use std::{
        collections::BTreeMap,
        fs,
        sync::atomic::{AtomicU64, Ordering},
    };

    static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(1);

    struct Fixture(PathBuf);

    impl Fixture {
        fn new(name: &str) -> Self {
            let sequence = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "nekobox-asset-registry-{}-{sequence}-{name}",
                std::process::id()
            ));
            fs::create_dir_all(&root).unwrap();
            Self(root.canonicalize().unwrap())
        }

        fn backend(&self) -> Backend {
            Backend::open(self.0.join("data")).unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn insert_cover(backend: &Backend, game: &str, cover: &str) {
        let mut row = BTreeMap::new();
        row.insert("id".into(), serde_json::json!(game));
        row.insert("title".into(), serde_json::json!(game));
        row.insert("cover_path".into(), serde_json::json!(cover));
        let mut tables = BTreeMap::new();
        tables.insert("games".into(), vec![row]);
        backend
            .database()
            .unwrap()
            .restore_application_data(
                &Data {
                    tables,
                    ..Default::default()
                },
                &["covers".into()],
            )
            .unwrap();
    }

    #[test]
    fn content_addressed_and_legacy_cover_paths_register_without_invalid_hashes() {
        let fixture = Fixture::new("covers");
        let backend = fixture.backend();
        fs::create_dir(backend.data_directory.join("covers")).unwrap();

        let normal = b"normal cover";
        let normal_hash = format!("{:x}", Sha256::digest(normal));
        let normal_relative = format!("covers/{normal_hash}.png");
        fs::write(backend.data_directory.join(&normal_relative), normal).unwrap();

        let legacy = b"legacy cover";
        let legacy_hash = format!("{:x}", Sha256::digest(legacy));
        fs::write(
            backend.data_directory.join("covers/legacy-card.png"),
            legacy,
        )
        .unwrap();
        let mut tables = BTreeMap::new();
        tables.insert(
            "games".into(),
            vec![
                BTreeMap::from([
                    ("id".into(), serde_json::json!("normal")),
                    ("title".into(), serde_json::json!("normal")),
                    ("cover_path".into(), serde_json::json!(normal_relative)),
                ]),
                BTreeMap::from([
                    ("id".into(), serde_json::json!("legacy")),
                    ("title".into(), serde_json::json!("legacy")),
                    (
                        "cover_path".into(),
                        serde_json::json!("covers/legacy-card.png"),
                    ),
                ]),
            ],
        );
        backend
            .database()
            .unwrap()
            .restore_application_data(
                &Data {
                    tables,
                    ..Default::default()
                },
                &["covers".into()],
            )
            .unwrap();

        let report = verify_legacy_assets(&backend).unwrap();
        assert_eq!(report.failed, 0);
        let database = backend.database().unwrap();
        assert_eq!(
            database
                .get_asset(&normal_hash)
                .unwrap()
                .unwrap()
                .availability,
            AssetAvailability::Available
        );
        assert_eq!(
            database
                .get_asset(&legacy_hash)
                .unwrap()
                .unwrap()
                .availability,
            AssetAvailability::Available
        );
        assert_eq!(
            database.get_game_cover_asset("normal").unwrap().as_deref(),
            Some(normal_hash.as_str())
        );
        assert_eq!(
            database.get_game_cover_asset("legacy").unwrap().as_deref(),
            Some(legacy_hash.as_str())
        );
    }

    #[test]
    fn startup_does_not_rehash_a_registered_font() {
        let fixture = Fixture::new("font-restart");
        let backend = fixture.backend();
        let bytes = b"font fixture";
        let hash = format!("{:x}", Sha256::digest(bytes));
        let filename = format!("{hash}.ttf");
        fs::create_dir(backend.data_directory.join("fonts")).unwrap();
        fs::write(backend.data_directory.join("fonts").join(&filename), bytes).unwrap();
        backend
            .database()
            .unwrap()
            .put_setting(
                super::super::fonts::KEY,
                &vec![super::super::fonts::FontEntry {
                    id: hash.clone(),
                    name: "Fixture".into(),
                    family: "Fixture".into(),
                    filename: filename.clone(),
                    format: "TTF".into(),
                    weight: 400,
                    weight_range: None,
                    size_bytes: bytes.len() as u64,
                    imported_at: super::super::now(),
                }],
            )
            .unwrap();
        assert_eq!(verify_legacy_assets(&backend).unwrap().registered, 1);
        drop(backend);

        fs::write(
            fixture.0.join("data/fonts").join(filename),
            b"changed after registration",
        )
        .unwrap();
        let reopened = fixture.backend();
        assert_eq!(
            reopened
                .database()
                .unwrap()
                .get_asset(&hash)
                .unwrap()
                .unwrap()
                .availability,
            AssetAvailability::Available
        );
    }

    #[test]
    fn permission_and_io_errors_remain_failures() {
        assert_eq!(
            super::super::permission("denied").0,
            ErrorCode::PermissionDenied
        );
        assert!(unavailable_availability(&super::super::permission("denied")).is_none());
        assert_eq!(
            unavailable_availability(&crate::backend::ServiceError(
                ErrorCode::NotFound,
                "missing",
            )),
            Some(AssetAvailability::Missing)
        );
        assert_eq!(
            unavailable_availability(&crate::backend::ServiceError(
                ErrorCode::Conflict,
                "corrupt",
            )),
            Some(AssetAvailability::Unverified)
        );
    }

    #[test]
    fn verified_producers_are_connected_and_fonts_backgrounds_are_enumerated() {
        let fixture = Fixture::new("references");
        let backend = fixture.backend();
        fs::create_dir_all(backend.data_directory.join("covers")).unwrap();
        fs::create_dir_all(backend.data_directory.join("fonts")).unwrap();

        let cover = b"registered cover";
        let cover_hash = format!("{:x}", Sha256::digest(cover));
        let cover_path = format!("covers/{cover_hash}.png");
        fs::write(backend.data_directory.join(&cover_path), cover).unwrap();
        insert_cover(&backend, "game-reference", &cover_path);
        record_verified(
            &backend,
            AssetEntity::GameCover,
            "game-reference",
            &cover_path,
            &cover_hash,
            cover.len() as u64,
        )
        .unwrap();

        let background = b"registered background";
        let background_hash = format!("{:x}", Sha256::digest(background));
        let background_path = format!("covers/{background_hash}.png");
        fs::write(backend.data_directory.join(&background_path), background).unwrap();
        let mut settings = super::super::app_settings::Settings::default();
        settings.artwork_compositions.insert(
            "game-reference".into(),
            super::super::app_settings::ArtworkComposition {
                image: Some(super::super::app_settings::CustomArtwork {
                    path: background_path.clone(),
                    aspect: 16.0 / 9.0,
                }),
                ..Default::default()
            },
        );
        backend
            .database()
            .unwrap()
            .put_setting(super::super::app_settings::KEY, &settings)
            .unwrap();
        record_verified(
            &backend,
            AssetEntity::CustomArtwork,
            "game-reference",
            &background_path,
            &background_hash,
            background.len() as u64,
        )
        .unwrap();

        let font = b"registered font";
        let font_hash = format!("{:x}", Sha256::digest(font));
        let filename = format!("{font_hash}.ttf");
        let font_path = format!("fonts/{filename}");
        fs::write(backend.data_directory.join(&font_path), font).unwrap();
        backend
            .database()
            .unwrap()
            .put_setting(
                super::super::fonts::KEY,
                &vec![super::super::fonts::FontEntry {
                    id: font_hash.clone(),
                    name: "Reference".into(),
                    family: "Reference".into(),
                    filename,
                    format: "TTF".into(),
                    weight: 400,
                    weight_range: None,
                    size_bytes: font.len() as u64,
                    imported_at: super::super::now(),
                }],
            )
            .unwrap();
        record_verified(
            &backend,
            AssetEntity::Font,
            &font_hash,
            &font_path,
            &font_hash,
            font.len() as u64,
        )
        .unwrap();

        assert_eq!(
            backend
                .database()
                .unwrap()
                .get_game_cover_asset("game-reference")
                .unwrap()
                .as_deref(),
            Some(cover_hash.as_str())
        );
        let references = referenced_assets(&backend).unwrap();
        assert!(references.iter().any(|reference| {
            reference.sha256 == cover_hash
                && reference.kind == crate::database::assets::AssetReferenceKind::GameCover
        }));
        assert!(references.iter().any(|reference| {
            reference.sha256 == background_hash
                && reference.kind == crate::database::assets::AssetReferenceKind::Background
        }));
        assert!(references.iter().any(|reference| {
            reference.sha256 == font_hash
                && reference.kind == crate::database::assets::AssetReferenceKind::Font
        }));
        let counts = backend
            .database()
            .unwrap()
            .asset_references(&font_hash)
            .unwrap();
        assert_eq!(counts.fonts, 1);
        assert!(counts.total() > 0);
    }
}
