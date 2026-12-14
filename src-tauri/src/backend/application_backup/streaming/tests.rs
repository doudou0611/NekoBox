use super::*;
use crate::backend::backup_archive;
use crate::database::assets::AssetEntity;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("gm-streaming-backup-{}", id()));
        fs::create_dir(&root).unwrap();
        Self {
            root: root.canonicalize().unwrap(),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(width, height)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

#[test]
#[ignore = "Run the iOS repository scripts/test-backup-interop.sh with NEKOBOX_BACKUP_INTEROP_DIR"]
fn restore_real_ios_backup_and_export_for_ios() {
    let directory = PathBuf::from(
        std::env::var_os("NEKOBOX_BACKUP_INTEROP_DIR").expect("interop directory required"),
    );
    let fixture = Fixture::new();
    let target = Backend::open(fixture.root.join("target")).unwrap();
    let before =
        rusqlite::Connection::open(target.data_directory.join("galgame-manager.sqlite3")).unwrap();
    before
        .execute(
            "INSERT INTO games(id,title) VALUES('previous-library','旧资料库')",
            [],
        )
        .unwrap();
    let preferences =
        serde_json::to_string(&super::super::super::metadata_sources::Config::default()).unwrap();
    before
        .execute(
            "INSERT INTO settings(id,key,value_json) VALUES('keep-prefs','metadata.sources',?1)",
            [&preferences],
        )
        .unwrap();
    drop(before);
    let archive = directory.join("ios.gmbak");
    let mut prepared = preflight_disk(&target, &archive, DiskBackupPolicy::default()).unwrap();
    let categories = prepared.manifest.categories.clone();
    restore_assets_from_disk(&target, &mut prepared, &categories).unwrap();
    target
        .database()
        .unwrap()
        .restore_application_data(&prepared.data, &categories)
        .unwrap();
    let connection =
        rusqlite::Connection::open(target.data_directory.join("galgame-manager.sqlite3")).unwrap();
    assert_eq!(
        connection
            .query_row(
                "SELECT user_rating FROM game_player_state WHERE game_id='interop-game'",
                [],
                |r| r.get::<_, f64>(0)
            )
            .unwrap(),
        8.5
    );
    assert_eq!(
        connection
            .query_row(
                "SELECT duration_seconds FROM play_sessions WHERE id='interop-session'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1800
    );
    assert_eq!(connection.query_row("SELECT duration_seconds FROM play_session_corrections WHERE session_id='interop-session'", [], |r| r.get::<_,i64>(0)).unwrap(), 2400);
    let cover: String = connection
        .query_row(
            "SELECT cover_path FROM games WHERE id='interop-game'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(target.data_directory.join(cover).is_file());
    assert_eq!(
        connection
            .query_row(
                "SELECT COUNT(*) FROM games WHERE id='previous-library'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    assert_eq!(
        connection
            .query_row(
                "SELECT value_json FROM settings WHERE key='metadata.sources'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        preferences
    );
    for table in [
        "save_snapshots",
        "screenshots",
        "game_custom_field_values",
        "game_supplemental_links",
        "collection_members",
        "game_tags",
    ] {
        assert_eq!(
            connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            1,
            "{table}"
        );
    }
    connection
        .execute(
            "UPDATE game_player_state SET user_rating=7.75 WHERE game_id='interop-game'",
            [],
        )
        .unwrap();
    drop(connection);
    let package = capture_disk(
        &target,
        &categories,
        "manual",
        BackupMode::LibraryExport,
        DiskBackupPolicy::default(),
    )
    .unwrap();
    write_disk_package(
        &target,
        package,
        &directory.join("pc.gmbak"),
        DiskBackupPolicy::default(),
    )
    .unwrap();
    // Also exercise the default Windows full backup, including a real current-save
    // tree. iOS retains its history but must never apply these Windows paths.
    let game_root = fixture.root.join("windows-game");
    let save_root = fixture.root.join("windows-save");
    fs::create_dir(&game_root).unwrap();
    fs::create_dir(&save_root).unwrap();
    fs::write(save_root.join("slot.dat"), b"current-windows-save").unwrap();
    let connection =
        rusqlite::Connection::open(target.data_directory.join("galgame-manager.sqlite3")).unwrap();
    connection.execute("UPDATE game_installations SET absolute_path=?1,normalized_path=?1,device_id='windows-source',availability='available' WHERE id='interop-install'", [game_root.to_str().unwrap()]).unwrap();
    connection.execute("UPDATE save_profiles SET source_path=?1 WHERE id='11111111-1111-4111-8111-111111111111'", [save_root.to_str().unwrap()]).unwrap();
    connection
        .execute("DELETE FROM settings WHERE key='metadata.sources'", [])
        .unwrap();
    drop(connection);
    let full_categories = super::super::FULL_BACKUP_CATEGORIES
        .iter()
        .map(|s| s.to_string())
        .collect::<Vec<_>>();
    let package = capture_disk(
        &target,
        &full_categories,
        "manual",
        BackupMode::FullBackup,
        DiskBackupPolicy::default(),
    )
    .unwrap();
    write_disk_package(
        &target,
        package,
        &directory.join("pc-full.gmbak"),
        DiskBackupPolicy::default(),
    )
    .unwrap();
}

#[test]
#[ignore = "Run after the iOS roundtrip export in scripts/test-backup-interop.sh"]
fn restore_returned_ios_backup_in_pc() {
    let directory = PathBuf::from(
        std::env::var_os("NEKOBOX_BACKUP_INTEROP_DIR").expect("interop directory required"),
    );
    let fixture = Fixture::new();
    let target = Backend::open(fixture.root.join("target")).unwrap();
    let mut prepared = preflight_disk(
        &target,
        &directory.join("ios-return.gmbak"),
        DiskBackupPolicy::default(),
    )
    .unwrap();
    let categories = prepared.manifest.categories.clone();
    restore_assets_from_disk(&target, &mut prepared, &categories).unwrap();
    target
        .database()
        .unwrap()
        .restore_application_data(&prepared.data, &categories)
        .unwrap();
    let connection =
        rusqlite::Connection::open(target.data_directory.join("galgame-manager.sqlite3")).unwrap();
    assert_eq!(
        connection
            .query_row(
                "SELECT user_rating FROM game_player_state WHERE game_id='interop-game'",
                [],
                |r| r.get::<_, f64>(0)
            )
            .unwrap(),
        7.75
    );
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM play_session_corrections", [], |r| r
                .get::<_, i64>(
                0
            ))
            .unwrap(),
        1
    );
}

fn rewrite_manifest_version(path: &Path, version: u32) {
    let mut archive = ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    let mut entries = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let name = entry.name().to_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        entries.push((name, bytes));
    }
    let temporary = path.with_extension("rewrite");
    let mut writer = ZipWriter::new(fs::File::create(&temporary).unwrap());
    let options = SimpleFileOptions::default();
    for (name, mut bytes) in entries {
        if name == MANIFEST_NAME {
            let mut manifest: Manifest = serde_json::from_slice(&bytes).unwrap();
            manifest.version = version;
            bytes = serde_json::to_vec(&manifest).unwrap();
        }
        writer.start_file(name, options).unwrap();
        writer.write_all(&bytes).unwrap();
    }
    writer.finish().unwrap();
    fs::remove_file(path).unwrap();
    fs::rename(temporary, path).unwrap();
}

#[test]
fn disk_v3_roundtrip_streams_images_fonts_history_and_large_current_save() {
    let fixture = Fixture::new();
    let game_root = fixture.root.join("game");
    let save_root = fixture.root.join("save");
    fs::create_dir(&game_root).unwrap();
    fs::create_dir(&save_root).unwrap();
    fs::write(save_root.join("slot.dat"), vec![0x5a; 32 * 1024 * 1024]).unwrap();

    let backend = Backend::open(fixture.root.join("data")).unwrap();
    let game = backend
        .database()
        .unwrap()
        .import_installation(
            game_root.to_str().unwrap(),
            "Disk backup fixture",
            None,
            crate::domain::protocol::InstallSource::Manual,
            &[],
            "fixture",
        )
        .unwrap();
    let install = backend
        .database()
        .unwrap()
        .get_game(&game)
        .unwrap()
        .summary
        .installations[0]
        .id
        .clone();

    let cover = png_bytes(8, 8);
    let cover_hash = format!("{:x}", Sha256::digest(&cover));
    let cover_dir = backend.data_directory.join("covers");
    fs::create_dir(&cover_dir).unwrap();
    fs::write(cover_dir.join(format!("{cover_hash}.png")), &cover).unwrap();
    let connection =
        rusqlite::Connection::open(backend.data_directory.join("galgame-manager.sqlite3")).unwrap();
    connection
        .execute(
            "UPDATE games SET cover_path=?1 WHERE id=?2",
            rusqlite::params![format!("covers/{cover_hash}.png"), game],
        )
        .unwrap();
    drop(connection);

    let screenshot = game_root.join("shot.png");
    fs::write(&screenshot, png_bytes(5, 5)).unwrap();
    backend
        .database()
        .unwrap()
        .upsert_screenshot(&game, &install, screenshot.to_str().unwrap(), None)
        .unwrap();

    let font_source = fixture.root.join("font.ttf");
    fs::write(
        &font_source,
        include_bytes!("../../fonts/tests/fixtures/demo.ttf"),
    )
    .unwrap();
    super::super::super::fonts::import(
        &backend,
        super::super::super::fonts::ImportFontRequest {
            path: font_source.to_string_lossy().into_owned(),
        },
    )
    .unwrap();

    let profile = backend
        .configure_save_profile(super::super::super::saves::types::ConfigureProfile {
            id: None,
            install_id: install,
            source_path: save_root.to_string_lossy().into_owned(),
            backup_before_launch: false,
            backup_after_exit: false,
            retention_count: 10,
        })
        .unwrap();
    backend
        .create_save_snapshot(
            super::super::super::saves::types::CreateSnapshot {
                profile_id: profile.id.clone(),
                label: Some("history".into()),
                note: None,
            },
            "fixture",
            None,
        )
        .unwrap();

    let categories = BackupMode::FullBackup.categories();
    let package = capture_disk(
        &backend,
        &categories,
        "manual",
        BackupMode::FullBackup,
        DiskBackupPolicy::default(),
    )
    .unwrap();
    assert_eq!(package.manifest.version, FORMAT_VERSION);
    assert!(package
        .attachments
        .keys()
        .any(|name| name.starts_with("current-saves/")));
    assert!(package
        .attachments
        .keys()
        .any(|name| name.starts_with("save-backups/")));
    assert!(package
        .attachments
        .keys()
        .any(|name| name.starts_with("fonts/")));

    let archive = fixture.root.join("backup.gmbak");
    let created =
        write_disk_package(&backend, package, &archive, DiskBackupPolicy::default()).unwrap();
    assert_eq!(created.size_bytes, fs::metadata(&archive).unwrap().len());
    let target = Backend::open(fixture.root.join("target")).unwrap();
    let downloaded =
        preflight_downloaded_disk(&target, &archive, DiskBackupPolicy::default()).unwrap();
    assert_eq!(downloaded.backup.sha256, created.sha256);
    assert_eq!(downloaded.backup.backup_id, created.backup_id);
    let mut prepared = preflight_disk(&target, &archive, DiskBackupPolicy::default()).unwrap();
    assert_eq!(prepared.manifest.version, FORMAT_VERSION);
    assert!(prepared.stage.path().is_dir());
    assert!(prepared
        .attachments
        .keys()
        .any(|name| name.starts_with(SCREENSHOT_PREFIX)));
    restore_assets_from_disk(&target, &mut prepared, &categories).unwrap();
    assert!(target
        .data_directory
        .join(format!("covers/{cover_hash}.png"))
        .is_file());
    assert!(target.data_directory.join("fonts").is_dir());
    assert!(target.data_directory.join(SCREENSHOT_PREFIX).is_dir());
    assert!(target.data_directory.join(SAVE_PREFIX).is_dir());
    let restored_save = fixture.root.join("restored-current");
    fs::create_dir(&restored_save).unwrap();
    stage_current_save(&prepared, &profile.id, &restored_save).unwrap();
    assert_eq!(
        fs::metadata(restored_save.join("slot.dat")).unwrap().len(),
        32 * 1024 * 1024
    );
    let stage = prepared.stage.path().to_owned();
    drop(prepared);
    assert!(!stage.exists());
    drop(target);
}

#[test]
fn missing_referenced_file_fails_before_publishing() {
    let fixture = Fixture::new();
    let backend = Backend::open(fixture.root.join("data")).unwrap();
    let game = backend
        .database()
        .unwrap()
        .import_installation(
            fixture.root.join("missing-game").to_str().unwrap(),
            "Missing cover",
            None,
            crate::domain::protocol::InstallSource::Manual,
            &[],
            "fixture",
        )
        .unwrap();
    let connection =
        rusqlite::Connection::open(backend.data_directory.join("galgame-manager.sqlite3")).unwrap();
    connection
        .execute(
            "UPDATE games SET cover_path='covers/missing.png' WHERE id=?1",
            [&game],
        )
        .unwrap();
    drop(connection);

    let archive = fixture.root.join("missing.gmbak");
    let result = capture_disk(
        &backend,
        BackupMode::LibraryExport.categories().as_slice(),
        "manual",
        BackupMode::LibraryExport,
        DiskBackupPolicy::default(),
    )
    .and_then(|package| {
        write_disk_package(&backend, package, &archive, DiskBackupPolicy::default())
    });
    assert!(result.is_err());
    assert!(!archive.exists());
}

#[test]
fn truncated_archive_never_leaves_a_prepared_stage() {
    let fixture = Fixture::new();
    let backend = Backend::open(fixture.root.join("data")).unwrap();
    let valid = fixture.root.join("valid.gmbak");
    let package = capture_disk(
        &backend,
        BackupMode::LibraryExport.categories().as_slice(),
        "manual",
        BackupMode::LibraryExport,
        DiskBackupPolicy::default(),
    )
    .unwrap();
    write_disk_package(&backend, package, &valid, DiskBackupPolicy::default()).unwrap();
    let broken = fixture.root.join("broken.gmbak");
    let bytes = fs::read(&valid).unwrap();
    fs::write(&broken, &bytes[..bytes.len() / 2]).unwrap();
    let before = fs::read_dir(backend.data_directory.join(STAGE_DIRECTORY))
        .map(|entries| entries.count())
        .unwrap_or(0);
    assert!(preflight_disk(&backend, &broken, DiskBackupPolicy::default()).is_err());
    let after = fs::read_dir(backend.data_directory.join(STAGE_DIRECTORY))
        .map(|entries| entries.count())
        .unwrap_or(0);
    assert_eq!(after, before);
}

#[test]
fn policy_accepts_declared_limits_above_the_old_two_gib_boundary() {
    const OLD_LIMIT: u64 = 2 * 1024 * 1024 * 1024;
    let policy = DiskBackupPolicy::new(
        backup_archive::Limits::new(10, OLD_LIMIT + 1, OLD_LIMIT + 1),
        OLD_LIMIT + 1,
        1024 * 1024,
    );
    assert!(policy.validate().is_ok());
    assert!(DiskBackupPolicy::default().archive.max_total_bytes > OLD_LIMIT);
}

#[test]
fn changed_current_save_never_publishes_formal_archive_or_staging_file() {
    let fixture = Fixture::new();
    let game_root = fixture.root.join("game");
    let save_root = fixture.root.join("save");
    fs::create_dir(&game_root).unwrap();
    fs::create_dir(&save_root).unwrap();
    fs::write(save_root.join("slot.dat"), b"before").unwrap();
    let backend = Backend::open(fixture.root.join("data")).unwrap();
    let game = backend
        .database()
        .unwrap()
        .import_installation(
            game_root.to_str().unwrap(),
            "Save guard",
            None,
            crate::domain::protocol::InstallSource::Manual,
            &[],
            "fixture",
        )
        .unwrap();
    let install = backend
        .database()
        .unwrap()
        .get_game(&game)
        .unwrap()
        .summary
        .installations[0]
        .id
        .clone();
    backend
        .configure_save_profile(super::super::super::saves::types::ConfigureProfile {
            id: None,
            install_id: install,
            source_path: save_root.to_string_lossy().into_owned(),
            backup_before_launch: false,
            backup_after_exit: false,
            retention_count: 10,
        })
        .unwrap();
    let categories = vec!["metadata".into(), "current_saves".into()];
    let package = capture_disk(
        &backend,
        &categories,
        "manual",
        BackupMode::FullBackup,
        DiskBackupPolicy::default(),
    )
    .unwrap();
    fs::write(save_root.join("slot.dat"), b"after").unwrap();
    let archive = fixture.root.join("changed.gmbak");
    assert!(write_disk_package(&backend, package, &archive, DiskBackupPolicy::default()).is_err());
    assert!(!archive.exists());
    assert!(!fs::read_dir(&fixture.root).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".nekobox-gmbak-staging-")
    }));
}

#[test]
fn library_export_keeps_only_assets_referenced_by_selected_entities() {
    let fixture = Fixture::new();
    let backend = Backend::open(fixture.root.join("data")).unwrap();
    let game = backend
        .database()
        .unwrap()
        .import_installation(
            fixture.root.join("asset-game").to_str().unwrap(),
            "Asset closure",
            None,
            crate::domain::protocol::InstallSource::Manual,
            &[],
            "fixture",
        )
        .unwrap();
    let assets = backend.data_directory.join("assets");
    fs::create_dir(&assets).unwrap();
    let referenced = png_bytes(7, 7);
    let unreferenced = png_bytes(9, 9);
    let referenced_hash = format!("{:x}", Sha256::digest(&referenced));
    let unreferenced_hash = format!("{:x}", Sha256::digest(&unreferenced));
    fs::write(assets.join(&referenced_hash), &referenced).unwrap();
    fs::write(assets.join(&unreferenced_hash), &unreferenced).unwrap();
    let connection =
        rusqlite::Connection::open(backend.data_directory.join("galgame-manager.sqlite3")).unwrap();
    for (hash, bytes) in [
        (&referenced_hash, &referenced),
        (&unreferenced_hash, &unreferenced),
    ] {
        let size_bytes = i64::try_from(bytes.len()).unwrap();
        connection
            .execute(
                "INSERT INTO assets(sha256,managed_relative_path,size_bytes,media_type,availability)
                 VALUES(?1,?2,?3,'image/png','available')",
                rusqlite::params![hash, format!("assets/{hash}"), size_bytes],
            )
            .unwrap();
    }
    connection
        .execute(
            "UPDATE games SET cover_path=?1,cover_asset_sha256=?2 WHERE id=?3",
            rusqlite::params![format!("assets/{referenced_hash}"), referenced_hash, game],
        )
        .unwrap();
    drop(connection);

    let package = capture_disk(
        &backend,
        BackupMode::LibraryExport.categories().as_slice(),
        "manual",
        BackupMode::LibraryExport,
        DiskBackupPolicy::default(),
    )
    .unwrap();
    let asset_rows = package.data.tables.get("assets").unwrap();
    assert_eq!(asset_rows.len(), 1);
    assert_eq!(
        asset_rows[0].get("sha256").and_then(Value::as_str),
        Some(referenced_hash.as_str())
    );
    assert_eq!(
        package.attachments.keys().cloned().collect::<Vec<_>>(),
        vec![format!("assets/{referenced_hash}")]
    );
}

#[test]
fn supplemental_backup_includes_media_without_generic_assets_category() {
    let fixture = Fixture::new();
    let backend = Backend::open(fixture.root.join("data")).unwrap();
    let game = backend
        .database()
        .unwrap()
        .import_installation(
            fixture.root.join("game").to_str().unwrap(),
            "Supplemental closure",
            None,
            crate::domain::protocol::InstallSource::Manual,
            &[],
            "fixture",
        )
        .unwrap();
    let image = png_bytes(6, 6);
    let hash = format!("{:x}", Sha256::digest(&image));
    let assets = backend.data_directory.join("assets");
    fs::create_dir(&assets).unwrap();
    fs::write(assets.join(&hash), &image).unwrap();
    let connection =
        rusqlite::Connection::open(backend.data_directory.join("galgame-manager.sqlite3")).unwrap();
    connection
        .execute(
            "INSERT INTO assets(sha256,managed_relative_path,size_bytes,media_type,availability)
             VALUES(?1,?2,?3,'image/png','available')",
            rusqlite::params![
                hash,
                format!("assets/{hash}"),
                i64::try_from(image.len()).unwrap()
            ],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO supplemental_snapshots(
                id,provider,subject_type,subject_id,kind,variant,
                payload_schema_version,payload_json,content_sha256,result_state,fetched_at
             ) VALUES('supplemental-story','kun','work','517','story','',1,'{}',
                      '0000000000000000000000000000000000000000000000000000000000000000',
                      'found','2026-11-02T00:00:00Z')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO game_supplemental_links(
                id,game_id,snapshot_id,role,binding_fingerprint
             ) VALUES('story-link',?1,'supplemental-story','story','kun:work:517:v1')",
            [game],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO supplemental_media_refs(
                snapshot_id,content_revision,slot_key,semantic_role,source_url,asset_sha256
             ) VALUES('supplemental-story','r1','character:517:portrait','portrait',
                      'https://example.invalid/portrait.png',?1)",
            [&hash],
        )
        .unwrap();
    drop(connection);

    let categories = vec!["supplemental_data".to_string()];
    let package = capture_disk(
        &backend,
        &categories,
        "manual",
        BackupMode::FullBackup,
        DiskBackupPolicy::default(),
    )
    .unwrap();
    assert_eq!(
        package.attachments.keys().cloned().collect::<Vec<_>>(),
        vec![format!("assets/{hash}")]
    );
}

#[test]
fn missing_supplemental_media_is_explicitly_incomplete_and_readable() {
    let fixture = Fixture::new();
    let backend = Backend::open(fixture.root.join("data")).unwrap();
    let game = backend
        .database()
        .unwrap()
        .import_installation(
            fixture.root.join("game").to_str().unwrap(),
            "Incomplete supplemental",
            None,
            crate::domain::protocol::InstallSource::Manual,
            &[],
            "fixture",
        )
        .unwrap();
    let hash = "33f011ed3a865f8c5e8526378f0c9a4d9895720e0c7406e6d885cc7dba610d83";
    let relative = format!("assets/{hash}");
    let connection =
        rusqlite::Connection::open(backend.data_directory.join("galgame-manager.sqlite3")).unwrap();
    connection
        .execute(
            "INSERT INTO assets(sha256,managed_relative_path,size_bytes,media_type,availability)
             VALUES(?1,?2,8,'image/png','available')",
            rusqlite::params![hash, relative],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO supplemental_snapshots(
                id,provider,subject_type,subject_id,kind,variant,
                payload_schema_version,payload_json,content_sha256,result_state,fetched_at
             ) VALUES('supplemental-story','kun','work','517','story','',1,'{}',?1,
                      'found','2026-11-02T00:00:00Z')",
            ["0".repeat(64)],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO game_supplemental_links(
                id,game_id,snapshot_id,role,binding_fingerprint
             ) VALUES('story-link',?1,'supplemental-story','story','kun:work:517:v1')",
            [game],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO supplemental_media_refs(
                snapshot_id,content_revision,slot_key,semantic_role,source_url,asset_sha256
             ) VALUES('supplemental-story','r1','character:517:portrait','portrait',
                      'https://example.invalid/portrait.png',?1)",
            [hash],
        )
        .unwrap();
    drop(connection);

    let categories = vec!["supplemental_data".to_string()];
    let package = capture_disk(
        &backend,
        &categories,
        "manual",
        BackupMode::LibraryExport,
        DiskBackupPolicy::default(),
    )
    .unwrap();
    assert!(!package.manifest.complete);
    assert!(package
        .manifest
        .missing_items
        .iter()
        .any(|item| item.contains(hash) && item.contains("character:517:portrait")));
    assert!(!package.attachments.contains_key(&format!("assets/{hash}")));

    let archive = fixture.root.join("incomplete.gmbak");
    write_disk_package(&backend, package, &archive, DiskBackupPolicy::default()).unwrap();
    let target = Backend::open(fixture.root.join("target")).unwrap();
    let prepared = preflight_disk(&target, &archive, DiskBackupPolicy::default()).unwrap();
    assert!(!prepared.manifest.complete);
    assert!(prepared
        .manifest
        .missing_items
        .iter()
        .any(|item| item.contains(hash)));
}

#[test]
fn disk_v2_packages_remain_readable_after_v3_is_written() {
    let fixture = Fixture::new();
    let backend = Backend::open(fixture.root.join("data")).unwrap();
    let archive = fixture.root.join("v2.gmbak");
    let categories = vec!["metadata".to_string()];
    let package = capture_disk(
        &backend,
        &categories,
        "manual",
        BackupMode::LibraryExport,
        DiskBackupPolicy::default(),
    )
    .unwrap();
    assert_eq!(package.manifest.version, FORMAT_VERSION);
    write_disk_package(&backend, package, &archive, DiskBackupPolicy::default()).unwrap();
    rewrite_manifest_version(&archive, 2);

    let target = Backend::open(fixture.root.join("target")).unwrap();
    let prepared = preflight_disk(&target, &archive, DiskBackupPolicy::default()).unwrap();
    assert_eq!(prepared.manifest.version, 2);
    assert_eq!(prepared.manifest.categories, categories);
}

#[test]
fn managed_screenshot_roundtrip_survives_removed_external_original() {
    let fixture = Fixture::new();
    let game_root = fixture.root.join("managed-game");
    fs::create_dir(&game_root).unwrap();
    let backend = Backend::open(fixture.root.join("data")).unwrap();
    let game = backend
        .database()
        .unwrap()
        .import_installation(
            game_root.to_str().unwrap(),
            "Managed screenshot",
            None,
            crate::domain::protocol::InstallSource::Manual,
            &[],
            "fixture",
        )
        .unwrap();
    let install = backend
        .database()
        .unwrap()
        .get_game(&game)
        .unwrap()
        .summary
        .installations[0]
        .id
        .clone();
    let screenshot = game_root.join("original.png");
    let bytes = png_bytes(6, 6);
    fs::write(&screenshot, &bytes).unwrap();
    let screenshot_id = backend
        .database()
        .unwrap()
        .upsert_screenshot(&game, &install, screenshot.to_str().unwrap(), None)
        .unwrap();
    let sha256 = format!("{:x}", Sha256::digest(&bytes));
    let record = crate::backend::asset_registry::register_written_path(
        &backend,
        AssetEntity::Screenshot,
        &screenshot_id,
        screenshot.to_str().unwrap(),
        Some(&sha256),
    )
    .unwrap();
    assert_eq!(record.sha256, sha256);
    fs::remove_file(&screenshot).unwrap();

    let categories = BackupMode::FullBackup.categories();
    let package = capture_disk(
        &backend,
        &categories,
        "manual",
        BackupMode::FullBackup,
        DiskBackupPolicy::default(),
    )
    .unwrap();
    let screenshot_name = format!("{SCREENSHOT_PREFIX}{sha256}.png");
    assert!(package.attachments.contains_key(&screenshot_name));
    assert!(package
        .attachments
        .contains_key(&format!("assets/{sha256}")));
    let captured = package
        .data
        .tables
        .get("screenshots")
        .unwrap()
        .iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(&screenshot_id))
        .unwrap();
    assert_eq!(
        captured.get("absolute_path").and_then(Value::as_str),
        Some(screenshot_name.as_str())
    );
    assert_eq!(
        captured.get("asset_sha256").and_then(Value::as_str),
        Some(sha256.as_str())
    );

    let archive = fixture.root.join("managed.gmbak");
    write_disk_package(&backend, package, &archive, DiskBackupPolicy::default()).unwrap();
    let target = Backend::open(fixture.root.join("target")).unwrap();
    let mut prepared = preflight_disk(&target, &archive, DiskBackupPolicy::default()).unwrap();
    restore_assets_from_disk(&target, &mut prepared, &categories).unwrap();
    let restored = target.data_directory.join(&screenshot_name);
    assert_eq!(files::digest(&restored, u64::MAX).unwrap().sha256, sha256);
    let managed = target.assets.verify_managed(&sha256).unwrap();
    assert_eq!(managed.sha256, sha256);
    let restored_row = prepared
        .data
        .tables
        .get("screenshots")
        .unwrap()
        .iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(&screenshot_id))
        .unwrap();
    assert_eq!(
        restored_row.get("asset_sha256").and_then(Value::as_str),
        Some(sha256.as_str())
    );
}

#[test]
fn bound_corrupt_screenshot_never_falls_back_to_external_original() {
    let fixture = Fixture::new();
    let game_root = fixture.root.join("corrupt-game");
    fs::create_dir(&game_root).unwrap();
    let backend = Backend::open(fixture.root.join("data")).unwrap();
    let game = backend
        .database()
        .unwrap()
        .import_installation(
            game_root.to_str().unwrap(),
            "Corrupt managed screenshot",
            None,
            crate::domain::protocol::InstallSource::Manual,
            &[],
            "fixture",
        )
        .unwrap();
    let install = backend
        .database()
        .unwrap()
        .get_game(&game)
        .unwrap()
        .summary
        .installations[0]
        .id
        .clone();
    let screenshot = game_root.join("bound.png");
    let bytes = png_bytes(4, 4);
    fs::write(&screenshot, &bytes).unwrap();
    let screenshot_id = backend
        .database()
        .unwrap()
        .upsert_screenshot(&game, &install, screenshot.to_str().unwrap(), None)
        .unwrap();
    let sha256 = format!("{:x}", Sha256::digest(&bytes));
    let record = crate::backend::asset_registry::register_written_path(
        &backend,
        AssetEntity::Screenshot,
        &screenshot_id,
        screenshot.to_str().unwrap(),
        Some(&sha256),
    )
    .unwrap();
    assert_eq!(record.sha256, sha256);
    let managed = backend.assets.resolve(&record.relative_path).unwrap();
    fs::write(managed, png_bytes(12, 12)).unwrap();
    fs::write(&screenshot, png_bytes(13, 13)).unwrap();

    let result = capture_disk(
        &backend,
        BackupMode::FullBackup.categories().as_slice(),
        "manual",
        BackupMode::FullBackup,
        DiskBackupPolicy::default(),
    );
    assert!(result.is_err());
}

#[test]
fn managed_save_snapshot_archive_is_used_after_original_zip_is_removed() {
    let fixture = Fixture::new();
    let game_root = fixture.root.join("archive-game");
    let save_root = fixture.root.join("archive-save");
    fs::create_dir(&game_root).unwrap();
    fs::create_dir(&save_root).unwrap();
    fs::write(save_root.join("slot.dat"), b"managed history").unwrap();
    let backend = Backend::open(fixture.root.join("data")).unwrap();
    let game = backend
        .database()
        .unwrap()
        .import_installation(
            game_root.to_str().unwrap(),
            "Managed history",
            None,
            crate::domain::protocol::InstallSource::Manual,
            &[],
            "fixture",
        )
        .unwrap();
    let install = backend
        .database()
        .unwrap()
        .get_game(&game)
        .unwrap()
        .summary
        .installations[0]
        .id
        .clone();
    let profile = backend
        .configure_save_profile(super::super::super::saves::types::ConfigureProfile {
            id: None,
            install_id: install,
            source_path: save_root.to_string_lossy().into_owned(),
            backup_before_launch: false,
            backup_after_exit: false,
            retention_count: 10,
        })
        .unwrap();
    backend
        .create_save_snapshot(
            super::super::super::saves::types::CreateSnapshot {
                profile_id: profile.id.clone(),
                label: Some("managed".into()),
                note: None,
            },
            "fixture",
            None,
        )
        .unwrap();
    let connection =
        rusqlite::Connection::open(backend.data_directory.join("galgame-manager.sqlite3")).unwrap();
    let (snapshot_id, archive_path, sha256): (String, String, String) = connection
        .query_row(
            "SELECT id,archive_path,sha256 FROM save_snapshots WHERE profile_id=?1",
            [&profile.id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    drop(connection);
    let archive_file = if Path::new(&archive_path).is_absolute() {
        PathBuf::from(&archive_path)
    } else {
        backend.data_directory.join(&archive_path)
    };
    let external_copy = fixture.root.join("external-history.zip");
    fs::copy(&archive_file, &external_copy).unwrap();
    crate::backend::asset_registry::register_written_path(
        &backend,
        AssetEntity::SaveSnapshot,
        &snapshot_id,
        external_copy.to_str().unwrap(),
        Some(&sha256),
    )
    .unwrap();
    fs::remove_file(archive_file).unwrap();
    fs::remove_file(external_copy).unwrap();

    let package = capture_disk(
        &backend,
        &["save_archives".into()],
        "manual",
        BackupMode::FullBackup,
        DiskBackupPolicy::default(),
    )
    .unwrap();
    let name = format!("{SAVE_PREFIX}{}/{snapshot_id}.zip", profile.id);
    assert!(package.attachments.contains_key(&name));
    assert!(package
        .attachments
        .contains_key(&format!("assets/{sha256}")));
    let row = package
        .data
        .tables
        .get("save_snapshots")
        .unwrap()
        .iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(&snapshot_id))
        .unwrap();
    assert_eq!(
        row.get("sha256").and_then(Value::as_str),
        Some(sha256.as_str())
    );
    assert_eq!(
        row.get("asset_sha256").and_then(Value::as_str),
        Some(sha256.as_str())
    );
}

#[test]
fn snapshot_freezes_running_session_at_checkpoint_and_omits_uncheckpointed_session() {
    let fixture = Fixture::new();
    let backend = Backend::open(fixture.root.join("data")).unwrap();
    let game = backend
        .database()
        .unwrap()
        .import_installation(
            fixture.root.join("session-game").to_str().unwrap(),
            "Session snapshot",
            None,
            crate::domain::protocol::InstallSource::Manual,
            &[],
            "fixture",
        )
        .unwrap();
    let install = backend
        .database()
        .unwrap()
        .get_game(&game)
        .unwrap()
        .summary
        .installations[0]
        .id
        .clone();
    let started_at = "2026-11-02T00:00:00.000Z";
    let checkpoint_at = "2026-11-02T00:12:34.000Z";
    {
        let mut database = backend.database().unwrap();
        database
            .begin_session(
                &crate::domain::models::LaunchSession {
                    session_id: "checked-session".into(),
                    game_id: game.clone(),
                    install_id: install.clone(),
                    started_at: started_at.into(),
                },
                "fixture.exe",
            )
            .unwrap();
        database
            .checkpoint_session("checked-session", checkpoint_at, 754)
            .unwrap();
        database
            .begin_session(
                &crate::domain::models::LaunchSession {
                    session_id: "omitted-session".into(),
                    game_id: game,
                    install_id: install,
                    started_at: started_at.into(),
                },
                "fixture.exe",
            )
            .unwrap();
    }

    let categories = vec!["playtime".into()];
    let package = capture_disk(
        &backend,
        &categories,
        "manual",
        BackupMode::FullBackup,
        DiskBackupPolicy::default(),
    )
    .unwrap();
    let sessions = package.data.tables.get("play_sessions").unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(
        sessions[0].get("ended_at").and_then(Value::as_str),
        Some(checkpoint_at)
    );
    assert_eq!(
        sessions[0].get("duration_seconds").and_then(Value::as_u64),
        Some(754)
    );
    assert_eq!(
        sessions[0].get("end_reason").and_then(Value::as_str),
        Some("app_interrupted")
    );

    drop(package);
    let source =
        rusqlite::Connection::open(backend.data_directory.join("galgame-manager.sqlite3")).unwrap();
    let open_count: i64 = source
        .query_row(
            "SELECT count(*) FROM play_sessions WHERE ended_at IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(open_count, 2);
    drop(source);
    drop(backend);
}
