use super::*;
use crate::{
    backend::{
        hikarifield::App,
        types::{ConfigureInstallationRequest, UpdateGameRequest},
    },
    database::prepared_import::{MetadataSnapshot, PreparedField},
    domain::{
        models::LaunchSession,
        protocol::{GameStatus, InstallSource},
    },
};

fn snapshot(title: &str, remote: &str) -> MetadataSnapshot {
    MetadataSnapshot {
        field_orders: Default::default(),
        priority: vec!["hikarinagi".into()],
        title: title.into(),
        title_zh: Some("星光咖啡馆".into()),
        title_ja: None,
        title_en: Some("Cafe Stella".into()),
        developer: None,
        release_date: None,
        description: None,
        cover_path: "covers/fixture.png".into(),
        fields: vec![PreparedField {
            provider: "hikarinagi".into(),
            remote_id: remote.into(),
            field: "title".into(),
            value_json: serde_json::to_string(title).unwrap(),
            source_url: None,
            fetched_at: backend::now(),
        }],
        aliases: vec![("Cafe Stella".into(), "en".into(), "hikarinagi".into())],
    }
}
fn app() -> App {
    serde_json::from_value(serde_json::json!({"id":7,"tag":"fixture","name":"星光咖啡馆","have":1,"released":1,"install_path":"CafeStella","exec_file":"game.exe"})).unwrap()
}
fn config(id: &str) -> ConfigureInstallationRequest {
    ConfigureInstallationRequest {
        install_id: id.into(),
        executable_path: "/local/game.exe".into(),
        arguments: vec!["--saved".into()],
        working_directory: None,
        environment: Default::default(),
        steam_app_id: None,
        main_process_name: None,
        track_after_launcher_exit: true,
        idle_timeout_minutes: None,
        use_locale_emulator: None,
        use_magpie: None,
    }
}

fn explicit_work(db: &mut Database) -> String {
    let game_id = "explicit-work";
    db.connection
        .execute(
            "INSERT INTO games(id,title,status) VALUES(?1,'星光咖啡馆','not_started')",
            [game_id],
        )
        .unwrap();
    for (provider, entity, external_id) in [
        (
            "hikarifield",
            super::super::external_ids::ExternalEntity::StoreApp,
            "7",
        ),
        (
            "steam",
            super::super::external_ids::ExternalEntity::StoreApp,
            "1829980",
        ),
        (
            "hikarinagi",
            super::super::external_ids::ExternalEntity::Work,
            "777",
        ),
    ] {
        db.confirm_external_id(
            game_id,
            provider,
            entity,
            external_id,
            super::super::external_ids::IdentityOrigin::Manual,
            None,
        )
        .unwrap();
    }
    game_id.into()
}

#[test]
fn all_storefront_and_local_import_orders_share_one_work() {
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let mut db = Database::in_memory().unwrap();
        let explicit = explicit_work(&mut db);
        for source in order {
            match source {
                0 => {
                    db.import_hf_app(10, &app(), None).unwrap();
                    db.attach_hf_installation(
                        &explicit,
                        "/HF/CafeStella",
                        "/HF/CafeStella/game.exe",
                    )
                    .unwrap();
                }
                1 => {
                    db.import_prepared_steam(
                        "/Steam/CafeStella",
                        "Cafe Stella",
                        "1829980",
                        Some(&snapshot("Cafe Stella", "777")),
                    )
                    .unwrap();
                }
                _ => {
                    db.add_local_version(&explicit, "/local", Some("/local/game.exe"), &[])
                        .unwrap();
                }
            }
        }
        assert_eq!(db.home_summary().unwrap().game_count, 1, "{order:?}");
        let game: String = db
            .connection
            .query_row("SELECT id FROM games", [], |r| r.get(0))
            .unwrap();
        let detail = db.get_game(&game).unwrap();
        assert_eq!(detail.summary.installations.len(), 3);
        assert_eq!(
            detail
                .summary
                .installations
                .iter()
                .filter(|i| i.import_origin.as_deref() == Some("hikarifield"))
                .count(),
            1
        );
        assert_eq!(
            detail
                .summary
                .installations
                .iter()
                .filter(|i| matches!(i.source, InstallSource::Steam))
                .count(),
            1
        );
        assert_eq!(db.hf_ownership(&game).unwrap().app.id, 7);
    }
}

#[test]
fn shared_catalog_id_merges_even_after_user_renames_and_preserves_preferences() {
    let mut db = Database::in_memory().unwrap();
    let game = db
        .import_prepared(
            "/local",
            "original",
            Some("/local/game.exe"),
            &[],
            Some(&snapshot("星光咖啡馆", "777")),
        )
        .unwrap();
    let game_id = game.summary.id;
    db.update_game(&UpdateGameRequest {
        game_id: game_id.clone(),
        title: "我的咖啡馆".into(),
        status: GameStatus::Completed,
        favorite: true,
        hidden: false,
        user_rating: Some(9.5),
    })
    .unwrap();
    db.put_setting(&format!("metadata.locked.{game_id}"), &true)
        .unwrap();
    let steam = db
        .import_prepared_steam(
            "/Steam/CafeStella",
            "Cafe Stella",
            "1829980",
            Some(&snapshot("Different title", "777")),
        )
        .unwrap();
    assert_eq!(steam.summary.id, game_id);
    assert_eq!(steam.summary.title, "我的咖啡馆");
    assert_eq!(steam.summary.user_rating, Some(9.5));
    assert!(steam.summary.favorite);
    assert_eq!(steam.summary.status, GameStatus::Completed);
    assert!(steam.metadata_locked);
    assert_eq!(steam.summary.installations.len(), 2);
}

#[test]
fn duplicate_windows_paths_are_rejected_across_sources_and_spellings() {
    let mut db = Database::in_memory().unwrap();
    let game = db
        .import_prepared("C:\\Games\\CafeStella", "星光咖啡馆", None, &[], None)
        .unwrap();
    assert!(db
        .import_prepared_steam(
            "\\\\?\\c:\\games\\CAFESTELLA\\",
            "星光咖啡馆",
            "1829980",
            None
        )
        .is_err());
    assert!(db
        .installation_conflict("c:/games/CafeStella/")
        .unwrap()
        .is_some());
    db.attach_hf_installation(
        &game.summary.id,
        "\\\\?\\C:\\Games\\CafeStella",
        "C:\\Games\\CafeStella\\game.exe",
    )
    .unwrap();
    assert_eq!(
        db.get_game(&game.summary.id)
            .unwrap()
            .summary
            .installations
            .len(),
        1
    );
    assert_eq!(
        super::super::import_identity::path_key("\\\\?\\UNC\\server\\games\\Cafe"),
        super::super::import_identity::path_key("\\\\server\\games\\Cafe\\")
    );
}

#[test]
fn removal_preserves_history_and_saves_and_reimport_restores_the_same_installation() {
    let mut db = Database::in_memory().unwrap();
    let game = db
        .import_prepared("/local", "星光咖啡馆", Some("/local/game.exe"), &[], None)
        .unwrap();
    let id = &game.summary.installations[0].id;
    db.save_installation(&config(id)).unwrap();
    assert_eq!(
        db.get_game(&game.summary.id)
            .unwrap()
            .summary
            .preferred_installation_id
            .as_deref(),
        Some(id.as_str())
    );
    db.begin_session(
        &LaunchSession {
            session_id: "session".into(),
            game_id: game.summary.id.clone(),
            install_id: id.clone(),
            started_at: "2026-10-01T00:00:00Z".into(),
        },
        "game.exe",
    )
    .unwrap();
    assert!(db.remove_installation(id).is_err());
    db.end_session("session", "2026-10-01T01:00:00Z", 3600, "normal_exit")
        .unwrap();
    db.connection.execute("INSERT INTO save_profiles(id,game_id,install_id,source_path,target_path) VALUES('save',?1,?2,'/save','/backup')",params![game.summary.id,id]).unwrap();
    db.connection.execute("INSERT INTO save_snapshots(id,profile_id,archive_path,sha256,size_bytes) VALUES('snapshot','save','/backup/save.zip',?1,16)", ["a".repeat(64)]).unwrap();
    db.connection.execute("INSERT INTO screenshots(id,game_id,install_id,absolute_path) VALUES('shot',?1,?2,'/screenshots/shot.png')", params![game.summary.id,id]).unwrap();
    let removed = db.remove_installation(id).unwrap();
    assert!(removed.summary.installations.is_empty());
    assert!(removed.summary.preferred_installation_id.is_none());
    assert_eq!(removed.summary.total_playtime_seconds, 3600);
    assert_eq!(db.home_summary().unwrap().game_count, 1);
    for table in ["play_sessions", "save_snapshots", "screenshots"] {
        assert_eq!(
            db.connection
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
    assert!(db.installation(id).is_err());
    assert!(db.installation_conflict("/local").unwrap().is_none());
    assert_eq!(
        db.connection
            .query_row("SELECT count(*) FROM save_profiles", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    let restored = db
        .import_prepared("/local", "星光咖啡馆", Some("/local/game.exe"), &[], None)
        .unwrap();
    assert_eq!(restored.summary.id, game.summary.id);
    assert_eq!(restored.summary.installations[0].id, *id);
    assert_eq!(db.installation(id).unwrap().arguments, vec!["--saved"]);
    assert_eq!(restored.summary.total_playtime_seconds, 3600);
}

#[test]
fn storefront_versions_cannot_be_removed_as_local() {
    let mut db = Database::in_memory().unwrap();
    let steam = db
        .import_prepared_steam("/Steam/CafeStella", "星光咖啡馆", "1829980", None)
        .unwrap();
    db.import_hf_app(10, &app(), None).unwrap();
    db.attach_hf_installation(
        &steam.summary.id,
        "/HF/CafeStella",
        "/HF/CafeStella/game.exe",
    )
    .unwrap();
    for install in db
        .get_game(&steam.summary.id)
        .unwrap()
        .summary
        .installations
    {
        assert!(db.remove_local_installation(&install.id).is_err());
    }
}

#[test]
fn all_sources_can_be_detached_without_removing_the_work_and_can_be_reimported() {
    let mut db = Database::in_memory().unwrap();
    let explicit = explicit_work(&mut db);
    let steam = db
        .import_prepared_steam("/Steam/CafeStella", "星光咖啡馆", "1829980", None)
        .unwrap();
    db.import_hf_app(10, &app(), None).unwrap();
    db.attach_hf_installation(&explicit, "/HF/CafeStella", "/HF/CafeStella/game.exe")
        .unwrap();
    let local = db
        .add_local_version(
            &explicit,
            "/local/CafeStella",
            Some("/local/CafeStella/game.exe"),
            &[],
        )
        .unwrap();
    assert_eq!(local.summary.id, steam.summary.id);
    db.connection
        .execute(
            "UPDATE game_player_state SET is_favorite=1,user_rating=9 WHERE game_id=?",
            [&steam.summary.id],
        )
        .unwrap();
    let versions = db
        .get_game(&steam.summary.id)
        .unwrap()
        .summary
        .installations;
    assert_eq!(versions.len(), 3);
    for version in versions {
        let remaining = db.remove_installation(&version.id).unwrap();
        assert_eq!(remaining.summary.id, steam.summary.id);
        assert!(remaining.summary.favorite);
        assert_eq!(remaining.summary.user_rating, Some(9.0));
    }
    let retained = db.get_game(&steam.summary.id).unwrap();
    assert!(retained.summary.installations.is_empty());
    assert_eq!(
        db.connection
            .query_row("SELECT count(*) FROM games", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        1
    );
    let restored = db
        .import_prepared_steam("/Steam/CafeStella", "星光咖啡馆", "1829980", None)
        .unwrap();
    assert_eq!(restored.summary.id, steam.summary.id);
    assert_eq!(
        restored.summary.installations[0].id,
        steam.summary.installations[0].id
    );
    assert!(restored.summary.favorite);
}

#[test]
fn different_catalog_ids_with_same_title_remain_separate() {
    let mut db = Database::in_memory().unwrap();
    let first = db
        .import_prepared(
            "/first",
            "星光咖啡馆",
            None,
            &[],
            Some(&snapshot("星光咖啡馆", "777")),
        )
        .unwrap();
    let second = db
        .import_prepared(
            "/second",
            "星光咖啡馆",
            None,
            &[],
            Some(&snapshot("星光咖啡馆", "778")),
        )
        .unwrap();
    assert_ne!(first.summary.id, second.summary.id);
    assert_eq!(db.home_summary().unwrap().game_count, 2);
    assert!(db
        .import_prepared("/ambiguous", "星光咖啡馆", None, &[], None)
        .is_err());
}

#[test]
fn establishing_cloud_identity_does_not_duplicate_local_installation() {
    let mut db = Database::in_memory().unwrap();
    let game = db
        .import_installation(
            "C:/Games/existing",
            "Existing",
            None,
            InstallSource::Manual,
            &[],
            "first",
        )
        .unwrap();
    let installation = db.get_game(&game).unwrap().summary.installations[0]
        .id
        .clone();
    db.put_setting("cloud_sync.device", &serde_json::json!({"device_id":"00000000-0000-4000-8000-000000000001","binding":"fixture"})).unwrap();
    let rescanned = db
        .import_installation(
            "C:/Games/existing",
            "Existing",
            None,
            InstallSource::Manual,
            &[],
            "second",
        )
        .unwrap();
    assert_eq!(rescanned, game);
    let detail = db.get_game(&game).unwrap();
    assert_eq!(detail.summary.installations.len(), 1);
    assert_eq!(detail.summary.installations[0].id, installation);
}
