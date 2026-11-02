use crate::{
    backend::{detail_metadata::EditRequest, types::ConfigureInstallationRequest},
    database::{
        external_ids::{ExternalEntity, IdentityResolution},
        Database,
    },
    domain::{
        models::{CollectionKind, SaveCollectionRequest},
        protocol::{GameStatus, InstallSource},
    },
};
use rusqlite::{params, Connection};
use serde_json::json;

fn import_game(db: &mut Database, title: &str) -> String {
    db.import_installation(
        &format!("/fixtures/{title}"),
        title,
        None,
        InstallSource::Manual,
        &[],
        "fixture",
    )
    .unwrap()
}

#[test]
fn player_state_authority_updates_the_games_projection_in_one_call() {
    let mut db = Database::in_memory().unwrap();
    let game = import_game(&mut db, "player-state");
    let current = db.get_game(&game).unwrap();
    db.update_game(&crate::backend::types::UpdateGameRequest {
        game_id: game.clone(),
        title: current.summary.title,
        status: GameStatus::Completed,
        favorite: true,
        hidden: false,
        user_rating: Some(9.0),
    })
    .unwrap();

    let authority: (String, bool, bool, Option<f64>) = db
        .connection
        .query_row(
            "SELECT status,is_favorite,is_hidden,user_rating
             FROM game_player_state WHERE game_id=?1",
            [&game],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    let projection: (String, bool, bool, Option<f64>) = db
        .connection
        .query_row(
            "SELECT status,is_favorite,is_hidden,user_rating
             FROM games WHERE id=?1",
            [&game],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(authority, projection);
    assert_eq!(authority, ("completed".into(), true, false, Some(9.0)));
}

#[test]
fn metadata_overrides_distinguish_no_override_from_an_explicit_clear() {
    let mut db = Database::in_memory().unwrap();
    let game = import_game(&mut db, "override-clear");
    assert_eq!(
        db.connection
            .query_row(
                "SELECT count(*) FROM metadata_overrides
                 WHERE game_id=?1 AND field_name='description'",
                [&game],
                |row| row.get::<_, u32>(0),
            )
            .unwrap(),
        0
    );
    db.edit_metadata(&EditRequest {
        game_id: game.clone(),
        changes: [("description".into(), json!(null))].into_iter().collect(),
        expected: [("description".into(), json!(null))].into_iter().collect(),
    })
    .unwrap();
    assert_eq!(
        db.connection
            .query_row(
                "SELECT value_json FROM metadata_overrides
                 WHERE game_id=?1 AND field_name='description'",
                [&game],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "null"
    );
    assert_eq!(db.get_game(&game).unwrap().description, None);
}

#[test]
fn generic_setting_adapters_write_domain_authorities_without_legacy_keys() {
    let mut db = Database::in_memory().unwrap();
    let game = import_game(&mut db, "setting-adapter");
    let installation = db.get_game(&game).unwrap().summary.installations[0]
        .id
        .clone();

    db.put_setting(&format!("metadata.locked.{game}"), &true)
        .unwrap();
    db.put_setting(
        &format!("metadata.priority.{game}"),
        &vec!["vndb".to_owned()],
    )
    .unwrap();
    db.put_setting(
        &format!("metadata.field_orders.{game}"),
        &std::collections::BTreeMap::from([("title".to_owned(), vec!["vndb".to_owned()])]),
    )
    .unwrap();
    db.put_setting(
        &format!("metadata.override_groups.{game}"),
        &vec!["title".to_owned()],
    )
    .unwrap();
    db.put_setting(&format!("metadata.generated_title.{game}"), &true)
        .unwrap();
    db.put_setting(&format!("launch.preferred.{game}"), &installation)
        .unwrap();
    db.put_setting(&format!("launch.origin.{installation}"), &"steam")
        .unwrap();
    db.put_setting(&format!("launch.idle.{installation}"), &15u16)
        .unwrap();
    db.put_setting(
        &format!("launch.tools.{installation}"),
        &[Some(true), Some(false)],
    )
    .unwrap();

    assert!(db.metadata_locked(&game).unwrap());
    assert_eq!(
        db.setting::<Vec<String>>(&format!("metadata.priority.{game}"))
            .unwrap(),
        Some(vec!["vndb".into()])
    );
    let details = db.installation(&installation).unwrap();
    assert_eq!(details.import_origin.as_deref(), Some("steam"));
    assert_eq!(details.idle_timeout_minutes, Some(15));
    assert_eq!(details.use_locale_emulator, Some(true));
    assert_eq!(details.use_magpie, Some(false));
    assert_eq!(
        db.setting::<String>(&format!("launch.preferred.{game}"))
            .unwrap(),
        Some(installation.clone())
    );

    db.delete_setting(&format!("metadata.locked.{game}"))
        .unwrap();
    db.delete_setting(&format!("metadata.override_groups.{game}"))
        .unwrap();
    db.delete_setting(&format!("launch.tools.{installation}"))
        .unwrap();
    assert!(!db.metadata_locked(&game).unwrap());
    assert_eq!(
        db.setting::<Vec<String>>(&format!("metadata.override_groups.{game}"))
            .unwrap(),
        Some(vec![])
    );
    let details = db.installation(&installation).unwrap();
    assert_eq!(details.use_locale_emulator, None);
    assert_eq!(details.use_magpie, None);
    assert_eq!(
        db.connection
            .query_row(
                "SELECT count(*) FROM settings
                 WHERE key LIKE 'metadata.%' OR key LIKE 'launch.%'
                    OR key LIKE 'playtime.%'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        0
    );
}

#[test]
fn legacy_default_installation_projection_uses_only_the_current_device() {
    let mut db = Database::in_memory().unwrap();
    db.put_setting("cloud_sync.device", &json!({"device_id": "current-device"}))
        .unwrap();
    let game = import_game(&mut db, "default-per-device");
    let current = db.get_game(&game).unwrap().summary.installations[0]
        .id
        .clone();
    db.connection
        .execute(
            "INSERT INTO game_installations(
                 id,game_id,absolute_path,folder_name,device_id,normalized_path,
                 path_case_sensitive,import_origin
             ) VALUES('other-device-install',?1,'D:/Games/PerDevice','PerDevice',
                      'other-device','d:/games/perdevice',0,'manual')",
            [&game],
        )
        .unwrap();
    db.connection
        .execute_batch(&format!(
            "INSERT INTO game_default_installations(
                 game_id,device_id,installation_id,updated_at
             ) VALUES
                 ('{game}','current-device','{current}','2026-01-01T00:00:00Z'),
                 ('{game}','other-device','other-device-install','2026-01-01T00:00:00Z');"
        ))
        .unwrap();

    let key = format!("launch.preferred.{game}");
    let preferred = db
        .domain_state()
        .legacy_business_settings()
        .unwrap()
        .into_iter()
        .filter(|row| row.key == key)
        .collect::<Vec<_>>();
    assert_eq!(preferred.len(), 1);
    assert_eq!(
        serde_json::from_str::<String>(&preferred[0].value_json).unwrap(),
        current
    );
}

#[test]
fn installation_configuration_records_steam_identity_in_the_same_transaction() {
    let mut db = Database::in_memory().unwrap();
    let first = import_game(&mut db, "steam-first");
    let first_install = db.get_game(&first).unwrap().summary.installations[0]
        .id
        .clone();
    db.save_installation(&ConfigureInstallationRequest {
        install_id: first_install,
        executable_path: "/fixtures/steam-first/game.exe".into(),
        arguments: vec![],
        working_directory: None,
        environment: Default::default(),
        steam_app_id: Some("1829980".into()),
        main_process_name: None,
        track_after_launcher_exit: true,
        idle_timeout_minutes: None,
        use_locale_emulator: None,
        use_magpie: None,
    })
    .unwrap();
    assert_eq!(
        db.resolve_external_id("steam", ExternalEntity::StoreApp, "1829980",)
            .unwrap(),
        IdentityResolution::Confirmed(first.clone())
    );

    let second = import_game(&mut db, "steam-second");
    let second_install = db.get_game(&second).unwrap().summary.installations[0]
        .id
        .clone();
    let error = db
        .save_installation(&ConfigureInstallationRequest {
            install_id: second_install,
            executable_path: "/fixtures/steam-second/game.exe".into(),
            arguments: vec![],
            working_directory: None,
            environment: Default::default(),
            steam_app_id: Some("1829980".into()),
            main_process_name: None,
            track_after_launcher_exit: true,
            idle_timeout_minutes: None,
            use_locale_emulator: None,
            use_magpie: None,
        })
        .unwrap_err();
    assert_eq!(error.0, crate::domain::protocol::ErrorCode::Conflict);
    assert_eq!(
        db.installation(&db.get_game(&second).unwrap().summary.installations[0].id)
            .unwrap()
            .steam_app_id,
        None
    );
}

#[test]
fn installation_rescan_promotes_an_existing_legacy_steam_projection_to_identity() {
    let mut db = Database::in_memory().unwrap();
    let game = import_game(&mut db, "steam-rescan");
    let install = db.get_game(&game).unwrap().summary.installations[0]
        .id
        .clone();
    db.connection
        .execute(
            "UPDATE game_installations
             SET source='steam',steam_app_id=1829980
             WHERE id=?",
            [&install],
        )
        .unwrap();
    db.import_installation(
        "/fixtures/steam-rescan",
        "steam-rescan",
        Some(&game),
        InstallSource::Steam,
        &[],
        "new-fingerprint",
    )
    .unwrap();
    assert_eq!(
        db.resolve_external_id("steam", ExternalEntity::StoreApp, "1829980",)
            .unwrap(),
        IdentityResolution::Confirmed(game)
    );
}

#[test]
fn remote_metadata_confirmation_and_unbinding_use_identity_authority() {
    let mut db = Database::in_memory().unwrap();
    let first = import_game(&mut db, "metadata-first");
    db.apply_remote_fields(
        &first,
        "BANGUMI",
        "123",
        &[("title".into(), "First title".into())],
        &[],
        &crate::backend::now(),
        false,
    )
    .unwrap();
    assert_eq!(
        db.resolve_external_id("bangumi", ExternalEntity::Work, "123")
            .unwrap(),
        IdentityResolution::Confirmed(first.clone())
    );

    let second = import_game(&mut db, "metadata-second");
    let error = db
        .apply_remote_fields(
            &second,
            "bangumi",
            "123",
            &[("title".into(), "Wrong title".into())],
            &[],
            &crate::backend::now(),
            false,
        )
        .unwrap_err();
    assert_eq!(error.0, crate::domain::protocol::ErrorCode::Conflict);
    assert!(!db
        .get_game(&second)
        .unwrap()
        .metadata
        .iter()
        .any(|field| field.provider == "bangumi"));

    db.apply_remote_fields(
        &second,
        "bangumi",
        "123",
        &[("title".into(), "Confirmed title".into())],
        &[],
        &crate::backend::now(),
        true,
    )
    .unwrap();
    assert_eq!(
        db.resolve_external_id("bangumi", ExternalEntity::Work, "123")
            .unwrap(),
        IdentityResolution::Confirmed(second.clone())
    );
    db.unbind_metadata(&second, "BANGUMI").unwrap();
    assert!(db
        .external_ids_for_game(&second)
        .unwrap()
        .iter()
        .all(|identity| { identity.provider != "bangumi" || identity.external_id != "123" }));

    db.apply_remote_fields(
        &second,
        "bangumi",
        "456",
        &[("title".into(), "Replacement".into())],
        &[],
        &crate::backend::now(),
        false,
    )
    .unwrap();
    db.apply_remote_fields(
        &second,
        "bangumi",
        "789",
        &[("title".into(), "Explicit replacement".into())],
        &[],
        &crate::backend::now(),
        true,
    )
    .unwrap();
    assert_eq!(
        db.resolve_external_id("bangumi", ExternalEntity::Work, "456")
            .unwrap(),
        IdentityResolution::Unbound
    );
    assert_eq!(
        db.resolve_external_id("bangumi", ExternalEntity::Work, "789")
            .unwrap(),
        IdentityResolution::Confirmed(second)
    );
}

#[test]
fn cover_path_changes_invalidate_game_and_collection_asset_hashes() {
    let mut db = Database::in_memory().unwrap();
    let game = import_game(&mut db, "cover-invariant");
    let first_hash = "a".repeat(64);
    let second_hash = "b".repeat(64);
    let collection_hash = "c".repeat(64);
    for (hash, path) in [
        (&first_hash, "assets/first"),
        (&second_hash, "assets/second"),
        (&collection_hash, "assets/collection"),
    ] {
        db.connection
            .execute(
                "INSERT INTO assets(
                    sha256,managed_relative_path,size_bytes,media_type
                 ) VALUES(?1,?2,1,'image/png')",
                params![hash, path],
            )
            .unwrap();
    }

    db.apply_remote_fields(
        &game,
        "vndb",
        "v1",
        &[("cover_path".into(), "covers/first.png".into())],
        &[],
        &crate::backend::now(),
        true,
    )
    .unwrap();
    db.connection
        .execute(
            "UPDATE games SET cover_asset_sha256=? WHERE id=?",
            params![first_hash, game],
        )
        .unwrap();
    db.apply_remote_fields(
        &game,
        "vndb",
        "v1",
        &[("cover_path".into(), "covers/second.png".into())],
        &[],
        &crate::backend::now(),
        true,
    )
    .unwrap();
    assert_eq!(
        db.connection
            .query_row(
                "SELECT cover_path,cover_asset_sha256 FROM games WHERE id=?",
                [&game],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .unwrap(),
        ("covers/second.png".into(), None)
    );

    db.connection
        .execute(
            "UPDATE games SET cover_path='covers/manual-old.png',
                              cover_asset_sha256=?1
             WHERE id=?2",
            params![second_hash, game],
        )
        .unwrap();
    db.edit_metadata(&EditRequest {
        game_id: game.clone(),
        changes: [(
            "cover_path".into(),
            serde_json::json!("covers/manual-new.png"),
        )]
        .into_iter()
        .collect(),
        expected: [(
            "cover_path".into(),
            serde_json::json!("covers/manual-old.png"),
        )]
        .into_iter()
        .collect(),
    })
    .unwrap();
    assert_eq!(
        db.connection
            .query_row(
                "SELECT cover_asset_sha256 FROM games WHERE id=?",
                [&game],
                |row| row.get::<_, Option<String>>(0),
            )
            .unwrap(),
        None
    );
    db.connection
        .execute(
            "INSERT INTO games(id,title,cover_path,status)
             VALUES('cover-source','Cover source','covers/first.png','not_started')",
            [],
        )
        .unwrap();

    let mut collection = db
        .save_collection(&SaveCollectionRequest {
            id: None,
            name: "Cover".into(),
            kind: CollectionKind::Normal,
            icon: None,
            color: None,
            cover_url: Some("covers/manual-new.png".into()),
            position: 0,
            hidden: false,
            query: None,
            member_ids: Some(vec![]),
        })
        .unwrap();
    db.connection
        .execute(
            "UPDATE collections SET cover_asset_sha256=? WHERE id=?",
            params![collection_hash, collection.summary.id],
        )
        .unwrap();
    let collection_id = collection.summary.id.clone();
    collection = db
        .save_collection(&SaveCollectionRequest {
            id: Some(collection_id),
            name: "Cover".into(),
            kind: CollectionKind::Normal,
            icon: None,
            color: None,
            cover_url: Some("covers/manual-new.png".into()),
            position: 0,
            hidden: false,
            query: None,
            member_ids: Some(vec![]),
        })
        .unwrap();
    assert_eq!(
        db.connection
            .query_row(
                "SELECT cover_asset_sha256 FROM collections WHERE id=?",
                [&collection.summary.id],
                |row| row.get::<_, Option<String>>(0),
            )
            .unwrap(),
        Some(collection_hash)
    );
    db.save_collection(&SaveCollectionRequest {
        id: Some(collection.summary.id.clone()),
        name: "Cover".into(),
        kind: CollectionKind::Normal,
        icon: None,
        color: None,
        cover_url: Some("covers/first.png".into()),
        position: 0,
        hidden: false,
        query: None,
        member_ids: Some(vec![]),
    })
    .unwrap();
    assert_eq!(
        db.connection
            .query_row(
                "SELECT cover_asset_sha256 FROM collections WHERE id=?",
                [&collection.summary.id],
                |row| row.get::<_, Option<String>>(0),
            )
            .unwrap(),
        None
    );
}

#[test]
fn migration_aborts_on_an_existing_wrongly_typed_priority_key_before_backfill() {
    let connection = Connection::open_in_memory().unwrap();
    connection.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
    connection
        .execute_batch(include_str!("../../../migrations/0001_initial.up.sql"))
        .unwrap();
    connection
        .execute_batch(include_str!(
            "../../../migrations/0002_library_tools.up.sql"
        ))
        .unwrap();
    connection
        .execute_batch(include_str!("../../../migrations/0003_identity.up.sql"))
        .unwrap();
    connection
        .execute_batch(
            "INSERT INTO games(id,title) VALUES('game','Game');
             INSERT INTO settings(id,key,value_json)
             VALUES('bad-priority','metadata.priority.game','{}');",
        )
        .unwrap();

    let error = connection
        .execute_batch(&format!(
            "BEGIN;\n{}\nCOMMIT;",
            include_str!("../../../migrations/0004_domain_state.up.sql")
        ))
        .unwrap_err()
        .to_string();
    assert!(error.contains("metadata.priority.game"), "{error}");
    assert!(
        error.contains("array of unique non-empty source strings"),
        "{error}"
    );
    assert_eq!(
        connection
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name='game_player_state'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        0
    );
    assert_eq!(
        connection
            .query_row(
                "SELECT count(*) FROM settings WHERE key='metadata.priority.game'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        1
    );
}

#[test]
fn migration_preflight_checks_every_metadata_policy_and_timing_key_shape() {
    for (key, value, expected) in [
        ("metadata.locked.game", "\"true\"", "JSON boolean"),
        (
            "metadata.priority.game",
            "{}",
            "array of unique non-empty source strings",
        ),
        (
            "metadata.field_orders.game",
            "[]",
            "object of non-empty source arrays",
        ),
        (
            "metadata.override_groups.game",
            "{}",
            "array of unique non-empty field groups",
        ),
        ("metadata.generated_title.game", "1", "JSON boolean"),
        (
            "launch.idle.missing-install",
            "0",
            "existing installation and null or an integer",
        ),
        (
            "playtime.corrections.missing-session",
            "[]",
            "existing session and an array",
        ),
        (
            "playtime.checkpoint.missing-session",
            "{}",
            "existing session and a valid occurred_at/duration object",
        ),
    ] {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        connection
            .execute_batch(include_str!("../../../migrations/0001_initial.up.sql"))
            .unwrap();
        connection
            .execute_batch(include_str!(
                "../../../migrations/0002_library_tools.up.sql"
            ))
            .unwrap();
        connection
            .execute_batch(include_str!("../../../migrations/0003_identity.up.sql"))
            .unwrap();
        connection
            .execute_batch("INSERT INTO games(id,title) VALUES('game','Game');")
            .unwrap();
        connection
            .execute(
                "INSERT INTO settings(id,key,value_json) VALUES('bad',?1,?2)",
                params![key, value],
            )
            .unwrap();

        let error = connection
            .execute_batch(&format!(
                "BEGIN;\n{}\nCOMMIT;",
                include_str!("../../../migrations/0004_domain_state.up.sql")
            ))
            .unwrap_err()
            .to_string();
        assert!(error.contains(key), "{key}: {error}");
        assert!(error.contains(expected), "{key}: {error}");
        assert_eq!(
            connection
                .query_row(
                    "SELECT count(*) FROM sqlite_schema WHERE name='game_player_state'",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap(),
            0,
            "{key} should roll back every 0004 object"
        );
    }
}

#[test]
fn migration_path_backfill_matches_runtime_unc_and_drive_root_normalization() {
    let connection = Connection::open_in_memory().unwrap();
    connection.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
    connection
        .execute_batch(include_str!("../../../migrations/0001_initial.up.sql"))
        .unwrap();
    connection
        .execute_batch(include_str!(
            "../../../migrations/0002_library_tools.up.sql"
        ))
        .unwrap();
    connection
        .execute_batch(include_str!("../../../migrations/0003_identity.up.sql"))
        .unwrap();
    connection
        .execute_batch(
            r#"
            INSERT INTO games(id,title) VALUES('game','Game');
            INSERT INTO game_installations(
                id,game_id,absolute_path,folder_name,scan_status
            ) VALUES
                ('drive-back','game','C:\','drive-back','ignored'),
                ('drive-forward','game','C:/','drive-forward','ignored'),
                ('drive-game','game','C:\Games\NekoBox\','drive-game','ignored'),
                ('unc','game','\\Server\Share','unc','ignored'),
                ('extended-unc','game','\\?\UNC\Server\Share\','extended-unc','ignored'),
                ('posix','game','/Games/NekoBox/','posix','ignored');
            "#,
        )
        .unwrap();
    connection
        .execute_batch(&format!(
            "BEGIN;\n{}\nCOMMIT;",
            include_str!("../../../migrations/0004_domain_state.up.sql")
        ))
        .unwrap();

    let rows = connection
        .prepare(
            "SELECT id,absolute_path,normalized_path,path_case_sensitive
             FROM game_installations ORDER BY id",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, bool>(3)?,
            ))
        })
        .unwrap()
        .collect::<std::result::Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(
        rows,
        vec![
            ("drive-back".into(), r"C:\".into(), "c:/".into(), false),
            ("drive-forward".into(), "C:/".into(), "c:/".into(), false),
            (
                "drive-game".into(),
                r"C:\Games\NekoBox\".into(),
                "c:/games/nekobox".into(),
                false
            ),
            (
                "extended-unc".into(),
                r"\\?\UNC\Server\Share\".into(),
                "//server/share".into(),
                false
            ),
            (
                "posix".into(),
                "/Games/NekoBox/".into(),
                "/Games/NekoBox".into(),
                true
            ),
            (
                "unc".into(),
                r"\\Server\Share".into(),
                "//server/share".into(),
                false
            ),
        ]
    );
}

#[test]
fn migration_aborts_on_active_normalized_path_collision_without_deleting_installations() {
    let connection = Connection::open_in_memory().unwrap();
    connection.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
    connection
        .execute_batch(include_str!("../../../migrations/0001_initial.up.sql"))
        .unwrap();
    connection
        .execute_batch(include_str!(
            "../../../migrations/0002_library_tools.up.sql"
        ))
        .unwrap();
    connection
        .execute_batch(include_str!("../../../migrations/0003_identity.up.sql"))
        .unwrap();
    connection
        .execute_batch(
            r#"
            INSERT INTO games(id,title) VALUES('game','Game');
            INSERT INTO game_installations(
                id,game_id,absolute_path,folder_name
            ) VALUES
                ('one','game','C:\Games\Same','one'),
                ('two','game','c:/games/same/','two');
            "#,
        )
        .unwrap();

    let error = connection
        .execute_batch(&format!(
            "BEGIN;\n{}\nCOMMIT;",
            include_str!("../../../migrations/0004_domain_state.up.sql")
        ))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("active installation path collision"),
        "{error}"
    );
    assert!(error.contains("normalized_path=c:/games/same"), "{error}");
    assert!(error.contains("installation_ids=one,two"), "{error}");
    assert_eq!(
        connection
            .query_row(
                "SELECT group_concat(id,',') FROM (
                     SELECT id FROM game_installations ORDER BY id
                 )",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "one,two"
    );
    assert_eq!(
        connection
            .query_row(
                "SELECT count(*) FROM sqlite_schema
                 WHERE type='table' AND name='game_player_state'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        0
    );
}

#[test]
fn empty_0004_rollback_removes_domain_objects_and_columns() {
    let connection = Connection::open_in_memory().unwrap();
    connection.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
    connection
        .execute_batch(include_str!("../../../migrations/0001_initial.up.sql"))
        .unwrap();
    connection
        .execute_batch(include_str!(
            "../../../migrations/0002_library_tools.up.sql"
        ))
        .unwrap();
    connection
        .execute_batch(include_str!("../../../migrations/0003_identity.up.sql"))
        .unwrap();
    connection
        .execute_batch(include_str!("../../../migrations/0004_domain_state.up.sql"))
        .unwrap();
    connection
        .execute_batch(include_str!(
            "../../../migrations/0004_domain_state.down.sql"
        ))
        .unwrap();

    let domain_tables: i64 = connection
        .query_row(
            "SELECT count(*) FROM sqlite_schema
             WHERE type='table' AND name IN (
                 'game_player_state','metadata_overrides',
                 'game_metadata_policies','game_default_installations',
                 'play_session_corrections','play_session_runtime'
             )",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let domain_columns: i64 = connection
        .query_row(
            "SELECT count(*) FROM pragma_table_info('game_installations')
             WHERE name IN (
                 'device_id','normalized_path','path_case_sensitive',
                 'availability','removed_at','import_origin',
                 'idle_timeout_minutes','use_locale_emulator','use_magpie'
             )",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let domain_triggers: i64 = connection
        .query_row(
            "SELECT count(*) FROM sqlite_schema
             WHERE type='trigger' AND name LIKE 'games_%domain%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(domain_tables, 0);
    assert_eq!(domain_columns, 0);
    assert_eq!(domain_triggers, 0);
    connection
        .execute_batch("PRAGMA foreign_key_check;")
        .unwrap();
}
