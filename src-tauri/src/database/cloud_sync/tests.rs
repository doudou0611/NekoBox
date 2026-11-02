use super::*;
use crate::database::Database;
use crate::domain::models::{GameFilters, GameQuery, GameSort, SortDirection};
use rusqlite::params;
use std::collections::BTreeMap;

const SCOPE_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SCOPE_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const DEVICE_A: &str = "11111111-1111-4111-8111-111111111111";
const DEVICE_B: &str = "22222222-2222-4222-8222-222222222222";
const GAME: &str = "33333333-3333-4333-8333-333333333333";
const TAG: &str = "44444444-4444-4444-8444-444444444444";
const COLLECTION: &str = "55555555-5555-4555-8555-555555555555";
const SESSION: &str = "66666666-6666-4666-8666-666666666666";
const DEFINITION: &str = "77777777-7777-4777-8777-777777777777";
const OPTION: &str = "88888888-8888-4888-8888-888888888888";
const COVER: &str = "covers/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.png";

fn save_preferences(db: &mut Database, settings: &crate::backend::app_settings::Settings) {
    let previous = db
        .setting(crate::backend::app_settings::KEY)
        .unwrap()
        .unwrap_or_default();
    super::preferences::record_changes(db, &previous, settings).unwrap();
}

#[test]
fn current_object_supersedes_legacy_object_for_the_same_device() {
    let current = Snapshot::empty(DEVICE_A, "A");
    let mut legacy = current.clone();
    legacy.schema_version = 2;
    let selected = super::select_current_remote_objects(vec![legacy.clone(), current.clone()]);
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].schema_version, 3);
    let legacy_only = super::select_current_remote_objects(vec![legacy]);
    assert_eq!(legacy_only.len(), 1);
    super::validate_remote_objects(&legacy_only).unwrap();

    let mut conflicting = current.clone();
    conflicting.device_name = "Different A".into();
    assert!(super::validate_remote_objects(&[current, conflicting]).is_err());
}

#[test]
fn portable_preferences_restore_without_overwriting_device_settings_or_fresh_defaults() {
    use crate::backend::app_settings::Settings;
    let mut a = database();
    let mut b = database();
    let mut source = Settings {
        theme: "dark".into(),
        palette: "sea".into(),
        locale_emulator_path: "/private/device-a/LE.exe".into(),
        proxy_url: "http://device-a.local:8080".into(),
        ..Settings::default()
    };
    source.typography.text_scale = 120;
    source.typography.body_font_id = Some("a".repeat(64));
    a.put_setting(
        crate::backend::fonts::KEY,
        &vec![crate::backend::fonts::FontEntry {
            id: "a".repeat(64),
            name: "同步测试字体".into(),
            family: "Test Font".into(),
            filename: format!("{}.ttf", "a".repeat(64)),
            format: "TTF".into(),
            weight: 400,
            weight_range: None,
            size_bytes: 100,
            imported_at: backend::now(),
        }],
    )
    .unwrap();
    save_preferences(&mut a, &source);
    let local = Settings {
        locale_emulator_path: "/local/device-b/LE.exe".into(),
        proxy_url: "http://device-b.local:7890".into(),
        close_behavior: "tray".into(),
        ..Settings::default()
    };
    b.put_setting(crate::backend::app_settings::KEY, &local)
        .unwrap();
    let remote = a.cloud_sync_snapshot(SCOPE_A, DEVICE_A, "A").unwrap();
    let json = serde_json::to_string(&remote).unwrap();
    assert!(!json.contains("device-a.local"));
    assert!(!json.contains("/private/device-a"));
    assert!(json.contains("同步测试字体"));
    let merged = b
        .cloud_sync_merge(SCOPE_A, DEVICE_B, "B", vec![remote])
        .unwrap();
    let restored: Settings = b
        .setting(crate::backend::app_settings::KEY)
        .unwrap()
        .unwrap();
    assert_eq!(restored.theme, "dark");
    assert_eq!(restored.palette, "sea");
    assert_eq!(restored.typography.text_scale, 120);
    assert_eq!(restored.locale_emulator_path, local.locale_emulator_path);
    assert_eq!(restored.proxy_url, local.proxy_url);
    assert_eq!(restored.close_behavior, "tray");
    assert!(restored.validate().is_ok());
    let missing = super::preferences::missing_fonts(&b).unwrap();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].name, "同步测试字体");
    let repeated = b
        .cloud_sync_merge(SCOPE_A, DEVICE_B, "B", vec![merged.snapshot])
        .unwrap();
    assert_eq!(repeated.records, merged.records);
}

#[test]
fn preference_conflicts_use_modified_time_and_independent_fields_converge() {
    use crate::backend::app_settings::Settings;
    let mut a = database();
    let mut b = database();
    let mut sa = Settings {
        theme: "dark".into(),
        ..Settings::default()
    };
    save_preferences(&mut a, &sa);
    a.put_setting(
        "app.preferences.sync_stamps",
        &serde_json::json!({"theme":"2026-10-01T00:00:00Z"}),
    )
    .unwrap();
    let initial = a.cloud_sync_snapshot(SCOPE_A, DEVICE_A, "A").unwrap();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "B", vec![initial.clone()])
        .unwrap();
    // An older wall-clock edit with a much larger logical version cannot win.
    let mut older = initial;
    for record in older.records.values_mut() {
        for field in record.fields.values_mut() {
            field.version.counter += 100;
        }
    }
    let mut sb: Settings = b
        .setting(crate::backend::app_settings::KEY)
        .unwrap()
        .unwrap();
    sb.theme = "light".into();
    sb.palette = "sea".into();
    save_preferences(&mut b, &sb);
    b.put_setting(
        "app.preferences.sync_stamps",
        &serde_json::json!({
            "theme":"2026-10-02T00:00:00Z", "palette":"2026-10-02T00:00:00Z"
        }),
    )
    .unwrap();
    let later = b.cloud_sync_snapshot(SCOPE_A, DEVICE_B, "B").unwrap();
    sa.gallery_columns = 7;
    save_preferences(&mut a, &sa);
    let result = a
        .cloud_sync_merge(SCOPE_A, DEVICE_A, "A", vec![later, older])
        .unwrap();
    let actual: Settings = a
        .setting(crate::backend::app_settings::KEY)
        .unwrap()
        .unwrap();
    assert_eq!(actual.theme, "light");
    assert_eq!(actual.palette, "sea");
    assert_eq!(actual.gallery_columns, 7);
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "B", vec![result.snapshot])
        .unwrap();
    let actual: Settings = b
        .setting(crate::backend::app_settings::KEY)
        .unwrap()
        .unwrap();
    assert_eq!(actual.theme, "light");
    assert_eq!(actual.gallery_columns, 7);
}

#[test]
fn custom_artwork_is_an_original_asset_and_unsupported_preferences_do_not_apply() {
    use crate::backend::app_settings::{ArtworkComposition, CustomArtwork, Settings};
    let mut a = database();
    let mut b = database();
    let mut settings = Settings::default();
    settings.artwork_compositions.insert(
        GAME.into(),
        ArtworkComposition {
            image: Some(CustomArtwork {
                path: COVER.into(),
                aspect: 1.7,
            }),
            ..Default::default()
        },
    );
    save_preferences(&mut a, &settings);
    let mut snapshot = a.cloud_sync_snapshot(SCOPE_A, DEVICE_A, "A").unwrap();
    assert!(snapshot.cover_paths().contains(COVER));
    for record in snapshot.records.values_mut() {
        if record.kind == RecordKind::Setting {
            record.fields.get_mut("value_json").unwrap().value["schema_version"] =
                serde_json::json!(999);
        }
    }
    let error = b
        .cloud_sync_merge(SCOPE_A, DEVICE_B, "B", vec![snapshot])
        .unwrap_err();
    assert!(error.1.contains("版本不兼容"));
    assert!(b
        .setting::<Settings>(crate::backend::app_settings::KEY)
        .unwrap()
        .is_none());
}

#[test]
fn v1_local_state_upgrades_without_resetting_versions_or_tombstones() {
    let mut db = database();
    seed_library(&db);
    let first = db.cloud_sync_snapshot(SCOPE_A, DEVICE_A, "A").unwrap();
    db.connection
        .execute("DELETE FROM play_sessions WHERE id=?", [SESSION])
        .unwrap();
    let second = db.cloud_sync_snapshot(SCOPE_A, DEVICE_A, "A").unwrap();
    let current_key = super::project::state_key(SCOPE_A);
    let mut state: serde_json::Value = db.setting(&current_key).unwrap().unwrap();
    state["schema_version"] = serde_json::json!(1);
    state["snapshot"]["schema_version"] = serde_json::json!(1);
    let records = state["snapshot"]["records"].as_object_mut().unwrap();
    let player_state = records
        .remove(&super::model::record_key(RecordKind::GamePlayerState, GAME))
        .unwrap()["fields"]
        .clone();
    let game = records
        .get_mut(&super::model::record_key(RecordKind::Game, GAME))
        .unwrap();
    for field in ["status", "is_favorite", "is_hidden", "user_rating"] {
        game["fields"][field] = player_state[field].clone();
    }
    let session_key = super::model::record_key(RecordKind::PlaySession, SESSION);
    if let Some(fields) = records[&session_key]["fields"].as_object_mut() {
        fields.remove("origin_kind");
        fields.remove("origin_device_id");
        fields.remove("updated_at");
    }
    records.retain(|_, record| {
        matches!(
            record["kind"].as_str(),
            Some(
                "game"
                    | "metadata"
                    | "alias"
                    | "tag"
                    | "game_tag"
                    | "smart_filter"
                    | "collection"
                    | "collection_member"
                    | "play_session"
                    | "setting"
            )
        )
    });
    db.connection
        .execute("DELETE FROM settings WHERE key=?", [&current_key])
        .unwrap();
    db.put_setting(&format!("cloud_sync.v1.{SCOPE_A}.state"), &state)
        .unwrap();
    let upgraded = db.cloud_sync_snapshot(SCOPE_A, DEVICE_A, "A").unwrap();
    assert_eq!(upgraded.schema_version, 3);
    assert!(upgraded.max_counter() >= first.max_counter());
    assert_eq!(
        upgraded.records[&session_key].tombstone,
        second.records[&session_key].tombstone
    );
}

#[test]
fn v2_legacy_package_adapts_business_settings_before_v3_validation() {
    let version = Version {
        counter: 1,
        device_id: DEVICE_A.into(),
    };
    let field = |value: serde_json::Value| VersionedValue {
        version: version.clone(),
        value,
    };
    let records = [
        (
            RecordKind::Game,
            GAME.to_owned(),
            BTreeMap::from([
                ("created_at".into(), field("2020-01-02T03:04:05Z".into())),
                ("title".into(), field("Legacy game".into())),
                ("status".into(), field("playing".into())),
                ("is_favorite".into(), field(true.into())),
                ("is_hidden".into(), field(false.into())),
            ]),
        ),
        (
            RecordKind::Metadata,
            "legacy-manual".into(),
            BTreeMap::from([
                ("game_id".into(), field(GAME.into())),
                ("provider".into(), field("manual".into())),
                ("field_name".into(), field("source_rating".into())),
                ("value_json".into(), field("8.5".into())),
                ("is_user_edited".into(), field(true.into())),
                ("fetched_at".into(), field("2026-10-01T00:00:00Z".into())),
            ]),
        ),
        (
            RecordKind::Metadata,
            "legacy-vndb".into(),
            BTreeMap::from([
                ("game_id".into(), field(GAME.into())),
                ("provider".into(), field("vndb".into())),
                ("remote_id".into(), field("v9".into())),
                ("field_name".into(), field("title".into())),
                ("value_json".into(), field("Legacy game".into())),
                ("is_user_edited".into(), field(false.into())),
                ("fetched_at".into(), field("2026-10-01T00:00:00Z".into())),
            ]),
        ),
        (
            RecordKind::PlaySession,
            SESSION.into(),
            BTreeMap::from([
                ("game_id".into(), field(GAME.into())),
                ("started_at".into(), field("2026-10-01T00:00:00Z".into())),
                ("ended_at".into(), field("2026-10-01T01:00:00Z".into())),
                ("duration_seconds".into(), field(3600.into())),
                ("created_at".into(), field("2026-10-01T01:00:00Z".into())),
            ]),
        ),
        (
            RecordKind::Setting,
            "legacy-lock-setting".into(),
            BTreeMap::from([
                (
                    "key".into(),
                    field(format!("metadata.locked.{GAME}").into()),
                ),
                ("value_json".into(), field(true.into())),
            ]),
        ),
        (
            RecordKind::Setting,
            "legacy-correction-setting".into(),
            BTreeMap::from([
                (
                    "key".into(),
                    field(format!("playtime.corrections.{SESSION}").into()),
                ),
                (
                    "value_json".into(),
                    field(serde_json::json!([{
                        "previous_seconds": 120,
                        "duration_seconds": 3600,
                        "reason": "补记",
                        "corrected_at": "2026-10-02T00:00:00Z"
                    }])),
                ),
            ]),
        ),
        (
            RecordKind::Setting,
            "legacy-hikarifield-setting".into(),
            BTreeMap::from([
                (
                    "key".into(),
                    field(format!("hikarifield.game.{GAME}").into()),
                ),
                (
                    "value_json".into(),
                    field(serde_json::json!({
                        "owners": [456, 789],
                        "app": {
                            "id": 123,
                            "tag": "game",
                            "name": "Store title",
                            "have": 1,
                            "install_path": "C:\\Games\\private",
                            "exec_file": "private.exe"
                        },
                        "metadata_restored": true
                    })),
                ),
            ]),
        ),
    ];
    let mut legacy = Snapshot::empty(DEVICE_A, "Legacy device");
    legacy.schema_version = 2;
    for (kind, id, fields) in records {
        legacy.records.insert(
            super::model::record_key(kind, &id),
            SyncRecord {
                kind,
                id,
                fields,
                tombstone: None,
            },
        );
    }
    let normalized = super::model::normalize_snapshot(legacy).unwrap();
    assert_eq!(normalized.schema_version, 3);
    assert!(normalized.records.values().any(|record| {
        record.kind == RecordKind::GamePlayerState
            && record.value("status").and_then(serde_json::Value::as_str) == Some("playing")
    }));
    assert!(normalized.records.values().any(|record| {
        record.kind == RecordKind::MetadataOverride
            && record.value("value_json") == Some(&serde_json::json!(8.5))
    }));
    assert!(normalized
        .records
        .values()
        .any(|record| record.kind == RecordKind::MetadataPolicy));
    assert!(normalized.records.values().any(|record| {
        record.kind == RecordKind::GameExternalId
            && record.value("provider").and_then(serde_json::Value::as_str) == Some("vndb")
    }));
    assert!(normalized.records.values().any(|record| {
        record.kind == RecordKind::PlaySessionCorrection
            && record.value("sequence") == Some(&serde_json::json!(1))
    }));
    let hikarifield_external =
        super::model::external_record_id(GAME, "hikarifield", "store_app", "123").unwrap();
    assert!(normalized.records.values().any(|record| {
        record.kind == RecordKind::GameExternalId
            && record.id == hikarifield_external
            && record.value("origin").and_then(serde_json::Value::as_str) == Some("account_sync")
    }));
    for (account_id, owner_order) in [("456", 0), ("789", 1)] {
        let ownership =
            super::model::ownership_record_id(GAME, "hikarifield", Some(account_id), "123")
                .unwrap();
        assert!(normalized.records.values().any(|record| {
            record.kind == RecordKind::GameStoreOwnership
                && record.id == ownership
                && record.value("account_id") == Some(&serde_json::Value::String(account_id.into()))
                && record.value("owner_order") == Some(&serde_json::json!(owner_order))
                && record
                    .value("app_json")
                    .and_then(serde_json::Value::as_object)
                    .is_some_and(|app| {
                        !app.contains_key("install_path") && !app.contains_key("exec_file")
                    })
        }));
    }
    assert!(normalized.records.values().any(|record| {
        record.kind == RecordKind::PlaySession
            && record
                .value("origin_kind")
                .and_then(serde_json::Value::as_str)
                == Some("external_import")
    }));
    assert!(!normalized
        .records
        .values()
        .any(|record| record.kind == RecordKind::Setting));
}

fn database() -> Database {
    Database::in_memory().unwrap()
}

fn seed_library(db: &Database) {
    db.connection
        .execute(
            "INSERT INTO games(
                id,title,title_zh,description,developer,status,is_favorite,
                user_rating,cover_path,created_at
             ) VALUES(?1,'Shared title','共享标题','Description','Studio',
                      'playing',0,8.0,?2,'2020-01-02T03:04:05Z')",
            params![GAME, COVER],
        )
        .unwrap();
    db.connection
        .execute(
            "UPDATE game_player_state
             SET status='playing',is_favorite=0,is_hidden=0,user_rating=8.0,
                 updated_at='2020-01-02T03:04:05Z'
             WHERE game_id=?1",
            [GAME],
        )
        .unwrap();
    db.connection
        .execute(
            "UPDATE game_metadata_policies
             SET is_locked=1,source_priority_json='[\"vndb\",\"bangumi\"]',
                 field_orders_json='{}',override_groups_json='[]',
                 generated_title=0,updated_at='2026-10-01T00:00:00Z'
             WHERE game_id=?1",
            [GAME],
        )
        .unwrap();
    let vndb_external = super::model::external_record_id(GAME, "vndb", "work", "v123").unwrap();
    db.connection
        .execute(
            "INSERT INTO game_external_ids(
                id,game_id,provider,entity_type,external_id,binding_status,
                origin,source_url,created_at,updated_at
             ) VALUES(
                ?1,?2,'vndb','work','v123','confirmed','import',
                'https://vndb.org/v123','2026-10-01T00:00:00Z',
                '2026-10-01T00:00:00Z'
             )",
            params![vndb_external, GAME],
        )
        .unwrap();
    let store_external =
        super::model::external_record_id(GAME, "hikarifield", "store_app", "123").unwrap();
    db.connection
        .execute(
            "INSERT INTO game_external_ids(
                id,game_id,provider,entity_type,external_id,binding_status,
                origin,source_url,created_at,updated_at
             ) VALUES(
                ?1,?2,'hikarifield','store_app','123','confirmed','account_sync',
                'https://store.hikarifield.co.jp/','2026-10-01T00:00:00Z',
                '2026-10-01T00:00:00Z'
             )",
            params![store_external, GAME],
        )
        .unwrap();
    let ownership =
        super::model::ownership_record_id(GAME, "hikarifield", Some("456"), "123").unwrap();
    db.connection
        .execute(
            "INSERT INTO game_store_ownerships(
                id,game_id,external_id_id,provider,store_app_id,account_id,
                owner_order,ownership_status,app_json,metadata_restored,
                last_synced_at,created_at,updated_at
             ) VALUES(
                ?1,?2,?3,'hikarifield','123','456',0,'owned',
                '{\"id\":123,\"tag\":\"fixture\",\"name\":\"Stored title\",\"install_path\":\"C:/private/game\",\"exec_file\":\"private.exe\"}',0,
                '2026-10-01T00:00:00Z','2026-10-01T00:00:00Z',
                '2026-10-01T00:00:00Z'
             )",
            params![ownership, GAME, store_external],
        )
        .unwrap();
    db.connection
        .execute(
            "INSERT INTO metadata_records(
                id,game_id,provider,remote_id,field_name,value_json,source_url,
                is_user_edited,fetched_at
             ) VALUES(
                'metadata-id',?1,'vndb','v123','cover_path',?2,
                'https://vndb.org/v123',0,'2026-10-01T00:00:00Z'
             )",
            params![GAME, serde_json::to_string(COVER).unwrap()],
        )
        .unwrap();
    db.connection
        .execute(
            "INSERT INTO aliases(id,game_id,alias,language,provider)
             VALUES('alias-id',?1,'Shared alias','en','vndb')",
            [GAME],
        )
        .unwrap();
    db.connection
        .execute(
            "INSERT INTO tags(id,name,color) VALUES(?1,'同步标签','#123456')",
            [TAG],
        )
        .unwrap();
    db.connection
        .execute(
            "INSERT INTO game_tags(id,game_id,tag_id)
             VALUES('game-tag-id',?1,?2)",
            params![GAME, TAG],
        )
        .unwrap();
    db.connection
        .execute(
            "INSERT INTO smart_filters(id,name,query_json)
             VALUES('filter-a','Recent','{\"page\":1,\"page_size\":20,
             \"search\":\"\",\"statuses\":[],\"sources\":[],\"tag_ids\":[],
             \"favorite\":null,\"collection_id\":null,\"sort\":\"added_at\",
             \"direction\":\"desc\",\"filters\":{}}')",
            [],
        )
        .unwrap();
    db.connection
        .execute(
            "INSERT INTO collections(
                id,name,kind,smart_filter_id,cover_path,sort_order
             ) VALUES(?1,'Sync collection','normal',NULL,?2,2)",
            params![COLLECTION, COVER],
        )
        .unwrap();
    db.connection
        .execute(
            "INSERT INTO collection_members(id,collection_id,game_id,position)
             VALUES('member-a',?1,?2,0)",
            params![COLLECTION, GAME],
        )
        .unwrap();
    db.connection
        .execute(
            "INSERT INTO play_sessions(
                id,game_id,install_id,started_at,ended_at,duration_seconds,end_reason,
                origin_kind,origin_device_id,updated_at
             ) VALUES(?1,?2,NULL,'2026-10-01T00:00:00Z',
                      '2026-10-01T01:00:00Z',3600,'manual_entry',
                      'external_import',?3,'2026-10-02T00:00:00Z')",
            params![SESSION, GAME, DEVICE_A],
        )
        .unwrap();
    db.connection
        .execute(
            "INSERT INTO play_session_corrections(
                id,session_id,sequence,previous_seconds,duration_seconds,reason,corrected_at
             ) VALUES(
                ?1,?2,1,120,3600,'补记','2026-10-02T00:00:00Z'
             )",
            params![super::model::correction_record_id(SESSION, 1), SESSION],
        )
        .unwrap();
    db.connection
        .execute(
            "INSERT INTO custom_field_definitions(
                id,key,name,value_type,options_json,sort_order,created_at,updated_at
             ) VALUES(
                ?1,'field_0123456789abcdef0123456789abcdef','评分',
                'single_select',?2,0,'2026-10-01T00:00:00Z',
                '2026-10-01T00:00:00Z'
             )",
            params![
                DEFINITION,
                serde_json::to_string(&serde_json::json!([{
                    "id": OPTION,
                    "label": "神作"
                }]))
                .unwrap()
            ],
        )
        .unwrap();
    db.connection
        .execute(
            "INSERT INTO game_custom_field_values(
                game_id,definition_id,value_json,created_at,updated_at
             ) VALUES(?1,?2,?3,'2026-10-01T00:00:00Z','2026-10-01T00:00:00Z')",
            params![GAME, DEFINITION, serde_json::to_string(OPTION).unwrap()],
        )
        .unwrap();
    db.connection
        .execute(
            "INSERT INTO settings(id,key,value_json)
             VALUES('launch-id',?1,'true')",
            [format!("launch.local-only.{GAME}")],
        )
        .unwrap();
}

fn count(db: &Database, table: &str) -> i64 {
    db.connection
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn game_query(collection_id: Option<String>, tag_ids: Vec<String>) -> GameQuery {
    GameQuery {
        page: 1,
        page_size: 20,
        search: String::new(),
        statuses: vec![],
        sources: vec![],
        tag_ids,
        custom_field_filters: vec![],
        favorite: None,
        collection_id,
        sort: GameSort::AddedAt,
        direction: SortDirection::Desc,
        filters: GameFilters::default(),
    }
}

#[test]
fn blank_device_bootstraps_complete_snapshot_and_remote_sessions_are_manual() {
    let mut source = database();
    seed_library(&source);
    let snapshot = source
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let serialized = serde_json::to_string(&snapshot).unwrap();
    assert!(!serialized.contains("C:/private/game"));
    assert!(!serialized.contains("private.exe"));
    assert_eq!(
        snapshot.cover_paths(),
        std::collections::BTreeSet::from([COVER.into()])
    );
    assert!(!snapshot.records.values().any(|record| {
        record
            .value("key")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|key| key.starts_with("launch."))
    }));
    let shared_setting_keys = snapshot
        .records
        .values()
        .filter_map(|record| record.value("key").and_then(serde_json::Value::as_str))
        .collect::<std::collections::BTreeSet<_>>();
    assert!(!shared_setting_keys.contains(format!("metadata.locked.{GAME}").as_str()));
    assert!(!shared_setting_keys.contains(format!("playtime.corrections.{SESSION}").as_str()));
    for kind in [
        RecordKind::GamePlayerState,
        RecordKind::GameExternalId,
        RecordKind::GameStoreOwnership,
        RecordKind::MetadataPolicy,
        RecordKind::PlaySessionCorrection,
        RecordKind::CustomFieldDefinition,
        RecordKind::CustomFieldValue,
    ] {
        assert!(
            snapshot.records.values().any(|record| record.kind == kind),
            "missing {kind:?}"
        );
    }
    assert!(snapshot.records.values().any(|record| {
        record.kind == RecordKind::CustomFieldValue
            && record.value("value") == Some(&serde_json::json!(OPTION))
            && !record.fields.contains_key("value_json")
    }));

    let mut target = database();
    let first = target
        .cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![snapshot.clone()])
        .unwrap();
    assert_eq!(first.games, 1);
    assert_eq!(first.sessions, 1);
    assert_eq!(first.collections, 1);
    assert_eq!(count(&target, "games"), 1);
    assert_eq!(count(&target, "play_sessions"), 1);
    assert_eq!(count(&target, "game_tags"), 1);
    assert_eq!(count(&target, "collection_members"), 1);
    let (install, reason, duration, origin): (Option<String>, Option<String>, i64, String) = target
        .connection
        .query_row(
            "SELECT install_id,end_reason,duration_seconds,origin_kind
             FROM play_sessions WHERE id=?",
            [SESSION],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert!(install.is_none());
    assert_eq!(reason.as_deref(), Some("manual_entry"));
    assert_eq!(duration, 3600);
    assert_eq!(origin, "external_import");
    let created_at: String = target
        .connection
        .query_row("SELECT created_at FROM games WHERE id=?", [GAME], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(created_at, "2020-01-02T03:04:05Z");

    let second = target
        .cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![snapshot])
        .unwrap();
    assert_eq!(second.sessions, 1);
    let total: i64 = target
        .connection
        .query_row(
            "SELECT sum(duration_seconds) FROM play_sessions",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(total, 3600);
}

#[test]
fn domain_state_identity_policy_corrections_and_custom_fields_round_trip() {
    let mut source = database();
    seed_library(&source);
    let snapshot = source
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let mut target = database();
    target
        .cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![snapshot])
        .unwrap();

    let (state, favorite, rating): (String, bool, f64) = target
        .connection
        .query_row(
            "SELECT status,is_favorite,user_rating
             FROM game_player_state WHERE game_id=?",
            [GAME],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(state, "playing");
    assert!(!favorite);
    assert_eq!(rating, 8.0);
    let (compat_state, compat_favorite, compat_rating): (String, bool, f64) = target
        .connection
        .query_row(
            "SELECT status,is_favorite,user_rating FROM games WHERE id=?",
            [GAME],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        (compat_state, compat_favorite, compat_rating),
        (state, favorite, rating)
    );

    let identities = target
        .connection
        .prepare(
            "SELECT provider,entity_type,external_id,binding_status
             FROM game_external_ids WHERE game_id=? ORDER BY provider",
        )
        .unwrap()
        .query_map([GAME], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(
        identities,
        vec![
            (
                "hikarifield".into(),
                "store_app".into(),
                "123".into(),
                "confirmed".into()
            ),
            (
                "vndb".into(),
                "work".into(),
                "v123".into(),
                "confirmed".into()
            ),
        ]
    );
    let ownership: (String, String, String, bool) = target
        .connection
        .query_row(
            "SELECT provider,store_app_id,account_id,metadata_restored
             FROM game_store_ownerships WHERE game_id=?",
            [GAME],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        ownership,
        ("hikarifield".into(), "123".into(), "456".into(), false)
    );

    let policy: (bool, String, bool) = target
        .connection
        .query_row(
            "SELECT is_locked,source_priority_json,generated_title
             FROM game_metadata_policies WHERE game_id=?",
            [GAME],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert!(policy.0);
    assert_eq!(policy.1, "[\"vndb\",\"bangumi\"]");
    assert!(!policy.2);

    let session: (Option<String>, String, String) = target
        .connection
        .query_row(
            "SELECT install_id,origin_kind,end_reason FROM play_sessions WHERE id=?",
            [SESSION],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        session,
        (None, "external_import".into(), "manual_entry".into())
    );
    let (previous_seconds, duration_seconds, reason): (i64, i64, String) = target
        .connection
        .query_row(
            "SELECT previous_seconds,duration_seconds,reason
             FROM play_session_corrections WHERE session_id=?",
            [SESSION],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    let correction = (
        u64::try_from(previous_seconds).unwrap(),
        u64::try_from(duration_seconds).unwrap(),
        reason,
    );
    assert_eq!(correction, (120, 3600, "补记".into()));

    let source_custom = source.custom_fields_canonical().unwrap();
    let target_custom = target.custom_fields_canonical().unwrap();
    assert_eq!(target_custom.schema, "nekobox.custom-fields");
    assert_eq!(target_custom.version, 1);
    assert_eq!(target_custom.definitions, source_custom.definitions);
    assert_eq!(target_custom.values, source_custom.values);
}

#[test]
fn concurrent_override_and_policy_fields_merge_independently_with_conflicts() {
    let mut a = database();
    seed_library(&a);
    let baseline = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let mut b = database();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![baseline])
        .unwrap();

    a.connection
        .execute(
            "INSERT INTO metadata_overrides(game_id,field_name,value_json,updated_at)
             VALUES(?1,'title','\"Device A\"','2026-10-03T00:00:00Z')",
            [GAME],
        )
        .unwrap();
    b.connection
        .execute(
            "INSERT INTO metadata_overrides(game_id,field_name,value_json,updated_at)
             VALUES(?1,'title','\"Device B\"','2026-10-03T00:00:00Z')",
            [GAME],
        )
        .unwrap();
    a.connection
        .execute(
            "UPDATE game_metadata_policies
             SET source_priority_json='[\"bangumi\",\"vndb\"]'
             WHERE game_id=?",
            [GAME],
        )
        .unwrap();
    b.connection
        .execute(
            "UPDATE game_metadata_policies
             SET generated_title=1 WHERE game_id=?",
            [GAME],
        )
        .unwrap();

    let a_snapshot = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let b_snapshot = b
        .cloud_sync_snapshot(SCOPE_A, DEVICE_B, "Device B")
        .unwrap();
    let result = a
        .cloud_sync_merge(SCOPE_A, DEVICE_A, "Device A", vec![b_snapshot])
        .unwrap();
    assert!(result.conflicts >= 1);
    let override_value: String = a
        .connection
        .query_row(
            "SELECT value_json FROM metadata_overrides
             WHERE game_id=? AND field_name='title'",
            [GAME],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(override_value, "\"Device B\"");
    let policy: (String, bool) = a
        .connection
        .query_row(
            "SELECT source_priority_json,generated_title
             FROM game_metadata_policies WHERE game_id=?",
            [GAME],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(policy, ("[\"bangumi\",\"vndb\"]".into(), true));

    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![a_snapshot])
        .unwrap();
    assert_eq!(
        b.connection
            .query_row(
                "SELECT value_json FROM metadata_overrides
                 WHERE game_id=? AND field_name='title'",
                [GAME],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "\"Device B\""
    );
}

#[test]
fn deleted_custom_definition_does_not_reappear_from_old_device() {
    let mut a = database();
    seed_library(&a);
    let baseline = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let mut b = database();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![baseline.clone()])
        .unwrap();
    a.connection
        .execute(
            "DELETE FROM custom_field_definitions WHERE id=?",
            [DEFINITION],
        )
        .unwrap();
    let deleted = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![deleted])
        .unwrap();
    assert_eq!(count(&b, "custom_field_definitions"), 0);
    assert_eq!(count(&b, "game_custom_field_values"), 0);
    a.cloud_sync_merge(SCOPE_A, DEVICE_A, "Device A", vec![baseline])
        .unwrap();
    let stale = b
        .cloud_sync_snapshot(SCOPE_A, DEVICE_B, "Device B")
        .unwrap();
    a.cloud_sync_merge(SCOPE_A, DEVICE_A, "Device A", vec![stale])
        .unwrap();
    assert_eq!(count(&a, "custom_field_definitions"), 0);
    assert_eq!(count(&a, "game_custom_field_values"), 0);
}

#[test]
fn legacy_empty_alias_language_and_provider_do_not_block_sync() {
    let mut source = database();
    seed_library(&source);
    source
        .connection
        .execute(
            "UPDATE aliases SET language='',provider='' WHERE id='alias-id'",
            [],
        )
        .unwrap();

    let snapshot = source
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let mut target = database();
    target
        .cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![snapshot])
        .unwrap();

    let alias: (String, String) = target
        .connection
        .query_row(
            "SELECT language,provider FROM aliases WHERE game_id=? AND alias='Shared alias'",
            [GAME],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(alias, (String::new(), String::new()));
}

#[test]
fn multiline_game_description_round_trips_through_sync() {
    let mut source = database();
    seed_library(&source);
    source
        .connection
        .execute(
            "UPDATE games SET description=? WHERE id=?",
            params!["第一行\n第二行\r\n第三行\t结束", GAME],
        )
        .unwrap();

    let snapshot = source
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let mut target = database();
    target
        .cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![snapshot])
        .unwrap();

    let description: String = target
        .connection
        .query_row("SELECT description FROM games WHERE id=?", [GAME], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(description, "第一行\n第二行\r\n第三行\t结束");
}

#[test]
fn concurrent_device_edits_merge_independently_and_return_to_the_other_device() {
    let mut a = database();
    seed_library(&a);
    let baseline = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let mut b = database();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![baseline])
        .unwrap();

    a.connection
        .execute(
            "UPDATE game_player_state SET status='completed' WHERE game_id=?",
            [GAME],
        )
        .unwrap();
    b.connection
        .execute(
            "UPDATE game_player_state SET is_favorite=1 WHERE game_id=?",
            [GAME],
        )
        .unwrap();
    let a_snapshot = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let b_snapshot = b
        .cloud_sync_snapshot(SCOPE_A, DEVICE_B, "Device B")
        .unwrap();

    a.cloud_sync_merge(SCOPE_A, DEVICE_A, "Device A", vec![b_snapshot.clone()])
        .unwrap();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![a_snapshot])
        .unwrap();

    for db in [&a, &b] {
        let (status, favorite): (String, i64) = db
            .connection
            .query_row(
                "SELECT status,is_favorite FROM games WHERE id=?",
                [GAME],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(status, "completed");
        assert_eq!(favorite, 1);
    }
}

#[test]
fn same_field_conflict_is_reported_and_resolution_is_deterministic() {
    let mut a = database();
    seed_library(&a);
    let baseline = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let mut b = database();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![baseline])
        .unwrap();
    a.connection
        .execute(
            "UPDATE game_player_state SET status='completed' WHERE game_id=?",
            [GAME],
        )
        .unwrap();
    b.connection
        .execute(
            "UPDATE game_player_state SET status='dropped' WHERE game_id=?",
            [GAME],
        )
        .unwrap();
    let b_snapshot = b
        .cloud_sync_snapshot(SCOPE_A, DEVICE_B, "Device B")
        .unwrap();
    let result = a
        .cloud_sync_merge(SCOPE_A, DEVICE_A, "Device A", vec![b_snapshot])
        .unwrap();
    assert_eq!(result.conflicts, 1);
    let status: String = a
        .connection
        .query_row("SELECT status FROM games WHERE id=?", [GAME], |row| {
            row.get(0)
        })
        .unwrap();
    // Device B has the lexicographically larger UUID and wins the Lamport tie.
    assert_eq!(status, "dropped");
}

#[test]
fn tombstone_removes_once_and_stale_snapshot_does_not_resurrect_session() {
    let mut a = database();
    seed_library(&a);
    let baseline = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let mut b = database();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![baseline.clone()])
        .unwrap();
    a.connection
        .execute("DELETE FROM play_sessions WHERE id=?", [SESSION])
        .unwrap();
    let deleted = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![deleted])
        .unwrap();
    assert_eq!(count(&b, "play_sessions"), 0);

    a.cloud_sync_merge(SCOPE_A, DEVICE_A, "Device A", vec![baseline])
        .unwrap();
    let older_from_b = b
        .cloud_sync_snapshot(SCOPE_A, DEVICE_B, "Device B")
        .unwrap();
    a.cloud_sync_merge(SCOPE_A, DEVICE_A, "Device A", vec![older_from_b])
        .unwrap();
    assert_eq!(count(&a, "play_sessions"), 0);
}

#[test]
fn deleting_game_with_open_session_is_deferred_without_partial_merge() {
    let mut a = database();
    seed_library(&a);
    let baseline = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let mut b = database();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![baseline])
        .unwrap();
    b.connection
        .execute(
            "INSERT INTO game_installations(
                id,game_id,absolute_path,folder_name,source
             ) VALUES('running-install',?1,'C:/Games/open-session','open-session','manual')",
            [GAME],
        )
        .unwrap();
    b.connection
        .execute(
            "INSERT INTO play_sessions(id,game_id,install_id,started_at)
             VALUES('running',?1,'running-install','2026-10-03T00:00:00Z')",
            [GAME],
        )
        .unwrap();
    a.connection
        .execute("DELETE FROM games WHERE id=?", [GAME])
        .unwrap();
    let deleted = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let error = b
        .cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![deleted])
        .unwrap_err();
    assert_eq!(error.0, crate::domain::protocol::ErrorCode::Conflict);
    assert_eq!(
        b.connection
            .query_row("SELECT title FROM games WHERE id=?", [GAME], |row| {
                row.get::<_, String>(0)
            })
            .unwrap(),
        "Shared title"
    );
    assert_eq!(
        b.connection
            .query_row(
                "SELECT count(*) FROM play_sessions WHERE game_id=?",
                [GAME],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
        2
    );
}

#[test]
fn deleting_game_wins_over_offline_children_and_does_not_block_forever() {
    let mut a = database();
    seed_library(&a);
    let baseline = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let mut b = database();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![baseline])
        .unwrap();
    b.connection
        .execute(
            "INSERT INTO play_sessions(
                id,game_id,started_at,ended_at,duration_seconds,end_reason
             ) VALUES(
                'offline-session',?1,'2026-10-04T00:00:00Z',
                '2026-10-04T00:30:00Z',1800,'manual_entry'
             )",
            [GAME],
        )
        .unwrap();
    a.connection
        .execute("DELETE FROM games WHERE id=?", [GAME])
        .unwrap();
    let deleted = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let merged = b
        .cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![deleted])
        .unwrap();
    assert_eq!(merged.games, 0);
    assert_eq!(merged.sessions, 0);
    assert_eq!(count(&b, "games"), 0);
    assert_eq!(count(&b, "play_sessions"), 0);
    assert!(merged.conflicts >= 1);
}

#[test]
fn delete_wins_even_when_offline_device_field_counter_is_much_higher() {
    let mut a = database();
    seed_library(&a);
    let baseline = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let mut b = database();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![baseline])
        .unwrap();

    a.connection
        .execute("DELETE FROM games WHERE id=?", [GAME])
        .unwrap();
    let deleted = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();

    for index in 0..40 {
        b.connection
            .execute(
                "INSERT INTO games(id,title,status)
                 VALUES(?1,?2,'not_started')",
                params![format!("offline-{index}"), format!("Offline {index}")],
            )
            .unwrap();
    }
    b.connection
        .execute(
            "UPDATE game_player_state SET status='completed' WHERE game_id=?",
            [GAME],
        )
        .unwrap();
    let high_counter = b
        .cloud_sync_snapshot(SCOPE_A, DEVICE_B, "Device B")
        .unwrap();

    a.cloud_sync_merge(SCOPE_A, DEVICE_A, "Device A", vec![high_counter.clone()])
        .unwrap();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![deleted])
        .unwrap();
    for db in [&a, &b] {
        assert!(!db
            .connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM games WHERE id=?)",
                [GAME],
                |row| row.get::<_, bool>(0)
            )
            .unwrap());
    }
}

#[test]
fn smart_filter_is_deleted_after_collection_without_foreign_key_failure() {
    let mut a = database();
    seed_library(&a);
    a.connection
        .execute(
            "DELETE FROM collection_members WHERE collection_id=?",
            [COLLECTION],
        )
        .unwrap();
    a.connection
        .execute(
            "UPDATE collections SET kind='smart',smart_filter_id='filter-a'
             WHERE id=?",
            [COLLECTION],
        )
        .unwrap();
    let baseline = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let mut b = database();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![baseline])
        .unwrap();
    a.connection
        .execute("DELETE FROM collections WHERE id=?", [COLLECTION])
        .unwrap();
    a.connection
        .execute("DELETE FROM smart_filters WHERE id='filter-a'", [])
        .unwrap();
    let deleted = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![deleted])
        .unwrap();
    assert_eq!(count(&b, "collections"), 0);
    assert_eq!(count(&b, "smart_filters"), 0);
}

#[test]
fn smart_filter_tag_ids_round_trip_to_the_receiving_device_local_tag_id() {
    let mut a = database();
    seed_library(&a);
    let smart_query = serde_json::to_string(&game_query(None, vec![TAG.into()])).unwrap();
    a.connection
        .execute(
            "UPDATE smart_filters SET query_json=? WHERE id='filter-a'",
            [smart_query],
        )
        .unwrap();
    a.connection
        .execute(
            "DELETE FROM collection_members WHERE collection_id=?",
            [COLLECTION],
        )
        .unwrap();
    a.connection
        .execute(
            "UPDATE collections SET kind='smart',smart_filter_id='filter-a'
             WHERE id=?",
            [COLLECTION],
        )
        .unwrap();
    let snapshot = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let cloud_query = snapshot
        .records
        .values()
        .find(|record| record.kind == RecordKind::SmartFilter)
        .and_then(|record| record.value("query_json"))
        .unwrap()
        .clone();
    let cloud_query: GameQuery = serde_json::from_value(cloud_query).unwrap();
    assert_ne!(cloud_query.tag_ids, vec![TAG]);

    let mut b = database();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![snapshot])
        .unwrap();
    let local_tag_id: String = b
        .connection
        .query_row("SELECT id FROM tags WHERE name='同步标签'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_ne!(local_tag_id, TAG);
    let stored_query: String = b
        .connection
        .query_row(
            "SELECT query_json FROM smart_filters WHERE id='filter-a'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let stored_query: GameQuery = serde_json::from_str(&stored_query).unwrap();
    assert_eq!(stored_query.tag_ids, vec![local_tag_id]);
    let result = b
        .list_games(&game_query(Some(COLLECTION.into()), vec![]))
        .unwrap();
    assert_eq!(result.total, 1);
    assert_eq!(result.items[0].id, GAME);
}

#[test]
fn title_only_duplicates_are_not_merged_without_a_catalog_identity() {
    let mut a = database();
    a.connection
        .execute(
            "INSERT INTO games(id,title) VALUES(?1,'Same title')",
            [GAME],
        )
        .unwrap();
    let snapshot = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let mut b = database();
    b.connection
        .execute(
            "INSERT INTO games(id,title) VALUES(?1,'Same title')",
            ["77777777-7777-4777-8777-777777777777"],
        )
        .unwrap();
    let result = b
        .cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![snapshot])
        .unwrap();
    assert_eq!(result.games, 2);
    assert_eq!(count(&b, "games"), 2);
}

#[test]
fn local_session_installation_and_end_reason_survive_remote_duration_update() {
    let mut a = database();
    seed_library(&a);
    let baseline = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let mut b = database();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![baseline])
        .unwrap();
    b.connection
        .execute(
            "INSERT INTO game_installations(id,game_id,absolute_path,folder_name)
             VALUES('local-install',?1,'C:/Local/Game','Game')",
            [GAME],
        )
        .unwrap();
    b.connection
        .execute(
            "UPDATE play_sessions SET install_id='local-install',end_reason='process_exit'
             WHERE id=?",
            [SESSION],
        )
        .unwrap();
    a.connection
        .execute(
            "UPDATE play_sessions SET duration_seconds=7200 WHERE id=?",
            [SESSION],
        )
        .unwrap();
    let changed = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    b.cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![changed])
        .unwrap();
    let (install, reason, duration): (Option<String>, Option<String>, i64) = b
        .connection
        .query_row(
            "SELECT install_id,end_reason,duration_seconds
             FROM play_sessions WHERE id=?",
            [SESSION],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(install.as_deref(), Some("local-install"));
    assert_eq!(reason.as_deref(), Some("process_exit"));
    assert_eq!(duration, 7200);
}

#[test]
fn invalid_cover_paths_are_not_shared_and_scope_state_is_isolated() {
    let mut source = database();
    seed_library(&source);
    source
        .connection
        .execute(
            "INSERT INTO games(id,title,cover_path)
             VALUES('bad-cover','Bad cover','C:/absolute/cover.png')",
            [],
        )
        .unwrap();
    source
        .connection
        .execute(
            "INSERT INTO metadata_records(
                id,game_id,provider,remote_id,field_name,value_json,fetched_at
             ) VALUES(
                'bad-meta-cover',?1,'bangumi','1','cover_path',
                '\"C:/absolute/meta.png\"','2026-10-01T00:00:00Z'
             )",
            [GAME],
        )
        .unwrap();
    source
        .connection
        .execute(
            "INSERT INTO collections(id,name,kind,cover_path)
             VALUES('bad-collection-cover','Bad collection','normal',
                    '../outside.png')",
            [],
        )
        .unwrap();
    let first = source
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    assert!(first
        .records
        .values()
        .filter(|record| record.kind == RecordKind::Game)
        .all(|record| {
            record
                .value("cover_path")
                .unwrap_or(&serde_json::Value::Null)
                != &serde_json::Value::String("C:/absolute/cover.png".into())
        }));
    assert!(!first
        .cover_paths()
        .iter()
        .any(|path| path == "C:/absolute/cover.png"
            || path == "C:/absolute/meta.png"
            || path == "../outside.png"));
    let second = source
        .cloud_sync_snapshot(SCOPE_B, DEVICE_A, "Device A")
        .unwrap();
    let state_a: String = source
        .connection
        .query_row(
            "SELECT value_json FROM settings WHERE key=?",
            [format!("cloud_sync.v3.{SCOPE_A}.state")],
            |row| row.get(0),
        )
        .unwrap();
    let state_b: String = source
        .connection
        .query_row(
            "SELECT value_json FROM settings WHERE key=?",
            [format!("cloud_sync.v3.{SCOPE_B}.state")],
            |row| row.get(0),
        )
        .unwrap();
    assert_ne!(state_a, state_b);
    assert_eq!(first.records.len(), second.records.len());
}

#[test]
fn invalid_business_query_is_rejected_and_legacy_business_settings_stay_private() {
    let mut query_db = database();
    seed_library(&query_db);
    query_db
        .connection
        .execute(
            "UPDATE smart_filters SET query_json='{
                \"page\":0,\"page_size\":20,\"search\":\"\",\"statuses\":[],
                \"sources\":[],\"tag_ids\":[],\"favorite\":null,
                \"collection_id\":null,\"sort\":\"added_at\",
                \"direction\":\"desc\",\"filters\":{}
             }' WHERE id='filter-a'",
            [],
        )
        .unwrap();
    assert!(query_db
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .is_err());

    let mut setting_db = database();
    seed_library(&setting_db);
    setting_db
        .connection
        .execute(
            "INSERT INTO settings(id,key,value_json) VALUES('legacy-bad',?1,'\"not-a-boolean\"')",
            [format!("metadata.locked.{GAME}")],
        )
        .unwrap();
    let setting_snapshot = setting_db
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    assert!(!setting_snapshot.records.values().any(|record| {
        record.kind == RecordKind::Setting
            && record.value("key").and_then(serde_json::Value::as_str)
                == Some(format!("metadata.locked.{GAME}").as_str())
    }));
}

#[test]
fn correction_reason_uses_the_backend_current_character_limit() {
    let mut db = database();
    seed_library(&db);
    db.connection
        .execute(
            "UPDATE play_session_corrections SET reason=? WHERE session_id=? AND sequence=1",
            params!["x".repeat(500), SESSION],
        )
        .unwrap();
    db.cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();

    db.connection
        .execute(
            "UPDATE play_session_corrections SET reason=? WHERE session_id=? AND sequence=1",
            params!["x".repeat(501), SESSION],
        )
        .unwrap();
    assert!(db
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .is_err());
}

#[test]
fn tombstone_versions_are_validated_even_when_tombstoned_fields_are_absent() {
    let mut source = database();
    seed_library(&source);
    let snapshot = source
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let key = snapshot
        .records
        .iter()
        .find_map(|(key, record)| (record.kind == RecordKind::Game).then_some(key.clone()))
        .unwrap();

    let mut broken_zero = snapshot.clone();
    let game = broken_zero.records.get_mut(&key).unwrap();
    game.fields.clear();
    game.tombstone = Some(Version {
        counter: 0,
        device_id: DEVICE_A.into(),
    });
    assert!(broken_zero.validate().is_err());

    let mut broken_max = snapshot.clone();
    let game = broken_max.records.get_mut(&key).unwrap();
    game.fields.clear();
    game.tombstone = Some(Version {
        counter: u64::MAX,
        device_id: DEVICE_A.into(),
    });
    assert!(broken_max.validate().is_err());

    let mut valid = snapshot;
    let game = valid.records.get_mut(&key).unwrap();
    game.fields.clear();
    game.tombstone = Some(Version {
        counter: 1,
        device_id: DEVICE_A.into(),
    });
    assert!(valid.validate().is_ok());
}

#[test]
fn metadata_identity_duplicates_are_reported_without_automatic_title_merge() {
    let mut a = database();
    a.connection
        .execute("INSERT INTO games(id,title) VALUES(?1,'Edition A')", [GAME])
        .unwrap();
    a.connection
        .execute(
            "INSERT INTO metadata_records(
                id,game_id,provider,remote_id,field_name,value_json,fetched_at
             ) VALUES('a-meta',?1,'vndb','v999','title','\"Edition A\"',
                      '2026-10-01T00:00:00Z')",
            [GAME],
        )
        .unwrap();
    let snapshot = a
        .cloud_sync_snapshot(SCOPE_A, DEVICE_A, "Device A")
        .unwrap();
    let mut b = database();
    let other = "88888888-8888-4888-8888-888888888888";
    b.connection
        .execute(
            "INSERT INTO games(id,title) VALUES(?1,'Edition B')",
            [other],
        )
        .unwrap();
    b.connection
        .execute(
            "INSERT INTO metadata_records(
                id,game_id,provider,remote_id,field_name,value_json,fetched_at
             ) VALUES('b-meta',?1,'vndb','v999','title','\"Edition B\"',
                      '2026-10-01T00:00:00Z')",
            [other],
        )
        .unwrap();
    let result = b
        .cloud_sync_merge(SCOPE_A, DEVICE_B, "Device B", vec![snapshot])
        .unwrap();
    assert_eq!(result.games, 2);
    assert!(result.conflicts >= 1);
}

#[test]
fn personal_snapshot_reads_authority_and_uses_defaults_for_missing_state() {
    use serde_json::json;
    let mut db = database();
    seed_library(&db);
    db.connection.execute(
        "UPDATE games SET status='completed',is_favorite=1,is_hidden=1,user_rating=1 WHERE id=?1", [GAME]).unwrap();
    let snapshot = db.cloud_sync_snapshot(SCOPE_A, DEVICE_A, "A").unwrap();
    let state = snapshot
        .records
        .values()
        .find(|r| r.kind == RecordKind::GamePlayerState)
        .unwrap();
    assert_eq!(state.value("status"), Some(&json!("playing")));
    assert_eq!(state.value("is_favorite"), Some(&json!(false)));
    assert_eq!(state.value("is_hidden"), Some(&json!(false)));
    assert_eq!(state.value("user_rating"), Some(&json!(8.0)));
    db.connection
        .execute("DELETE FROM game_player_state WHERE game_id=?1", [GAME])
        .unwrap();
    // A stale compatibility value is never promoted after an authority delete.
    db.connection.execute("UPDATE games SET status='completed',is_favorite=1,is_hidden=1,user_rating=1 WHERE id=?1", [GAME]).unwrap();
    let snapshot = db.cloud_sync_snapshot(SCOPE_A, DEVICE_A, "A").unwrap();
    let state = snapshot
        .records
        .values()
        .find(|r| r.kind == RecordKind::GamePlayerState)
        .unwrap();
    assert_eq!(state.value("status"), Some(&json!("not_started")));
    assert_eq!(state.value("is_favorite"), Some(&json!(false)));
    assert_eq!(state.value("is_hidden"), Some(&json!(false)));
    assert_eq!(state.value("user_rating"), Some(&json!(null)));
    db.update_game(&crate::backend::types::UpdateGameRequest {
        game_id: GAME.into(),
        title: db.get_game(GAME).unwrap().summary.title,
        status: crate::domain::protocol::GameStatus::Completed,
        favorite: true,
        hidden: false,
        user_rating: Some(9.0),
    })
    .unwrap();
    let state: String = db
        .connection
        .query_row(
            "SELECT status FROM game_player_state WHERE game_id=?1",
            [GAME],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(state, "completed");
}
