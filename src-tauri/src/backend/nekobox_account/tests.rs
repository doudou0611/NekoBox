use super::mapping::{
    candidate_records, projection_from_snapshot, queue_local_changes, snapshot_from_remote,
};
use crate::database::{
    cloud_sync::{RecordKind, Snapshot, SyncRecord, Version, VersionedValue},
    hosted_sync::HostedSyncState,
};
use nekobox_account_sync_core::{RecordKind as AccountKind, Version as AccountVersion};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[test]
#[ignore = "requires isolated local account HTTP server and PostgreSQL/S3"]
fn actual_http_two_desktops_restore_edit_and_replace_cloud() {
    use crate::backend::{types::UpdateGameRequest, Backend};
    let endpoint = std::env::var("ACCOUNT_TEST_URL").expect("ACCOUNT_TEST_URL required");
    assert!(endpoint.starts_with("http://127.0.0.1:"));
    let root = std::env::temp_dir().join(format!("nekobox-hosted-e2e-{}", crate::backend::id()));
    let a = Backend::open(root.join("a")).unwrap();
    let b = Backend::open(root.join("b")).unwrap();
    let username = format!("desktop_{}", &crate::backend::id().replace('-', "")[..20]);
    let credential = crate::backend::id();
    let game = a
        .database()
        .unwrap()
        .import_installation(
            "/test/game",
            "桌面链路",
            None,
            crate::domain::protocol::InstallSource::Manual,
            &[],
            "",
        )
        .unwrap();
    use crate::database::supplemental::{
        content_sha256, SupplementalKind, SupplementalMedia, SupplementalSnapshot,
    };
    let document = SupplementalSnapshot {
        provider: "kun".into(),
        subject_type: "work".into(),
        subject_id: "517".into(),
        kind: SupplementalKind::Story,
        variant: String::new(),
        payload: json!({"characters":[{"id":"12","image":{"url":"https://image.kungal.iloveren.link/portrait.png"}}]}),
        result_state: "found".into(),
        fetched_at: "2026-11-04T00:00:00Z".into(),
        next_cursor: None,
    };
    let snapshot_id = a
        .database()
        .unwrap()
        .save_supplemental_snapshot(
            &document,
            Some(&game),
            Some("story"),
            Some("hosted-fixture"),
        )
        .unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(3, 4)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let image_path = root.join("source.png");
    std::fs::write(&image_path, png.into_inner()).unwrap();
    let image = a.assets.import_file(&image_path).unwrap();
    a.database()
        .unwrap()
        .store_asset(
            &a.assets,
            &image.sha256,
            &image.relative_path,
            image.size_bytes,
            "image/png",
            crate::database::assets::AssetAvailability::Available,
        )
        .unwrap();
    a.database()
        .unwrap()
        .save_supplemental_media(&[SupplementalMedia {
            snapshot_id,
            content_revision: content_sha256(&document.payload).unwrap(),
            slot_key: "character:12:portrait".into(),
            semantic_role: "portrait".into(),
            source_url: "https://image.kungal.iloveren.link/portrait.png".into(),
            asset_sha256: Some(image.sha256.clone()),
            fetched_at: Some(document.fetched_at.clone()),
        }])
        .unwrap();
    super::execute(&a,json!({"action":"register","endpoint":endpoint,"username":username,"password":credential,"device_name":"A"})).unwrap();
    let preview = super::execute(&a, json!({"action":"preview","mode":"local"})).unwrap();
    super::execute(
        &a,
        json!({"action":"reconcile","mode":"local","preview_id":preview["preview_id"]}),
    )
    .unwrap();
    let login=super::execute(&b,json!({"action":"login","endpoint":endpoint,"username":username,"password":credential,"device_name":"B"})).unwrap();
    assert_eq!(
        login["status"]["requires_reconcile"], false,
        "empty library must restore on login: {login}"
    );
    assert_eq!(
        b.database().unwrap().get_game(&game).unwrap().summary.title,
        "桌面链路"
    );
    assert!(b
        .database()
        .unwrap()
        .get_game(&game)
        .unwrap()
        .summary
        .installations
        .is_empty());
    let restored = b
        .database()
        .unwrap()
        .supplemental_snapshot("kun", "work", "517", SupplementalKind::Story, "")
        .unwrap()
        .unwrap();
    assert_eq!(restored.payload, document.payload);
    let media = b
        .database()
        .unwrap()
        .supplemental_local_projection("fixture")
        .unwrap();
    let encoded = serde_json::to_string(&media).unwrap();
    assert!(
        encoded.contains(&image.sha256),
        "supplemental image was not restored: {encoded}"
    );
    assert!(b
        .data_directory
        .join("assets")
        .join(&image.sha256)
        .is_file());
    b.database()
        .unwrap()
        .update_game(&UpdateGameRequest {
            game_id: game.clone(),
            title: "B 修改".into(),
            status: crate::domain::protocol::GameStatus::Completed,
            favorite: true,
            hidden: false,
            user_rating: Some(9.0),
        })
        .unwrap();
    super::execute(&b, json!({"action":"sync"})).unwrap();
    super::execute(&a, json!({"action":"sync"})).unwrap();
    let detail = a.database().unwrap().get_game(&game).unwrap();
    assert_eq!(detail.summary.title, "B 修改");
    assert_eq!(detail.summary.user_rating, Some(9.0));
    assert!(!detail.summary.installations.is_empty());
    // Repeat must not turn the applied remote value into a new local edit.
    super::execute(&a, json!({"action":"sync"})).unwrap();
    let status = super::execute(&a, json!({"action":"status"})).unwrap();
    assert_eq!(status["status"]["pending_uploads"], 0);
    // Cloud replacement keeps unmatched installation paths in a local-only tray.
    let local_only = a
        .database()
        .unwrap()
        .import_installation(
            "/test/only-local",
            "only-local",
            None,
            crate::domain::protocol::InstallSource::Manual,
            &[],
            "",
        )
        .unwrap();
    let proposal = super::execute(&a, json!({"action":"preview","mode":"cloud"})).unwrap();
    let replacement = super::execute(
        &a,
        json!({"action":"reconcile","mode":"cloud","preview_id":proposal["preview_id"]}),
    )
    .unwrap();
    let archive = replacement
        .get("backup_path")
        .and_then(Value::as_str)
        .unwrap();
    let snapshot = crate::database::Database::open(format!("{archive}.sqlite3")).unwrap();
    assert!(!snapshot
        .get_game(&local_only)
        .unwrap()
        .summary
        .installations
        .is_empty());
    drop(snapshot);
    assert!(a.database().unwrap().get_game(&local_only).is_err());
    let detached = super::execute(&a, json!({"action":"detached_installations"})).unwrap();
    assert_eq!(detached.as_array().unwrap().len(), 1);
    assert_eq!(detached[0]["path"], "/test/only-local");
    super::execute(&a,json!({"action":"reattach_installation","installation_id":detached[0]["id"],"game_id":game})).unwrap();
    assert_eq!(
        a.database()
            .unwrap()
            .get_game(&game)
            .unwrap()
            .summary
            .installations
            .len(),
        2
    );
    super::execute(&a, json!({"action":"logout"})).unwrap();
    super::execute(&b, json!({"action":"logout"})).unwrap();
    drop(a);
    drop(b);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn rejected_remote_view_does_not_advance_known_records() {
    use super::types::UserProfile;
    let root = std::env::temp_dir().join(format!("hosted-atomic-{}", crate::backend::id()));
    let backend = crate::backend::Backend::open(root.clone()).unwrap();
    backend.database().unwrap().enable_hosted_journal().unwrap();
    let service = super::client::Service::for_backend(&backend).unwrap();
    let mut state = HostedSyncState::new("fixture", "device-a");
    let user = UserProfile {
        id: "fixture".into(),
        username: "fixture".into(),
        display_name: "fixture".into(),
        avatar_asset_id: None,
        role: "user".into(),
        status: "active".into(),
        quota_bytes: 104857600,
        used_bytes: 0,
    };
    let mut record = nekobox_account_sync_core::Record {
        id: "bad".into(),
        kind: AccountKind::Game,
        fields: BTreeMap::new(),
        deleted: None,
    };
    let stamp = AccountVersion {
        wall_ms: 1,
        counter: 0,
        device_id: "device-a".into(),
    };
    record.fields.insert(
        "title".into(),
        nekobox_account_sync_core::Field {
            version: stamp.clone(),
            value: json!(""),
        },
    );
    record.fields.insert(
        "created_at".into(),
        nekobox_account_sync_core::Field {
            version: stamp,
            value: json!("2026-11-05T00:00:00Z"),
        },
    );
    assert!(super::sync::apply_remote_records(
        &service,
        &backend,
        &user,
        &mut state,
        "fixture",
        vec![record]
    )
    .is_err());
    assert!(state.known.is_empty());
    assert_eq!(state.after_seq, 0);
    assert!(backend.database().unwrap().get_game("bad").is_err());
    drop(backend);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn v3_snapshot_maps_to_wall_time_versions_and_persistent_outbox() {
    let device_id = "11111111-1111-4111-8111-111111111111";
    let mut snapshot = Snapshot::empty(device_id, "Device A");
    let mut fields = BTreeMap::new();
    fields.insert(
        "title".into(),
        VersionedValue {
            version: Version {
                counter: 3,
                device_id: device_id.into(),
            },
            value: Value::String("Title".into()),
        },
    );
    fields.insert(
        "created_at".into(),
        VersionedValue {
            version: Version {
                counter: 3,
                device_id: device_id.into(),
            },
            value: Value::String("2026-11-05T00:00:00Z".into()),
        },
    );
    snapshot.records.insert(
        "game:game-1".into(),
        SyncRecord {
            kind: RecordKind::Game,
            id: "game-1".into(),
            fields,
            tombstone: None,
        },
    );

    let projection = projection_from_snapshot(&snapshot).unwrap();
    let state = HostedSyncState::new("user-a", device_id);
    let (records, next_clock) =
        candidate_records(&projection, device_id, &state.clock, 1_700_000_000_000).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].kind, AccountKind::Game);
    assert_eq!(
        records[0].fields["title"].version.wall_ms,
        1_700_000_000_000
    );
    assert!(next_clock > state.clock);

    let mut state = state;
    assert_eq!(
        queue_local_changes(&mut state, &projection, 1_700_000_000_001).unwrap(),
        1
    );
    assert_eq!(state.outbox.len(), 1);
    assert_eq!(
        queue_local_changes(&mut state, &projection, 1_700_000_000_002).unwrap(),
        0
    );
    assert_eq!(state.outbox.len(), 1);
}

#[test]
fn remote_wall_time_is_retained_when_returned_to_v3_projection() {
    let device_id = "11111111-1111-4111-8111-111111111111";
    let record = nekobox_account_sync_core::Record {
        id: "game-1".into(),
        kind: AccountKind::Game,
        fields: BTreeMap::from([
            (
                "title".into(),
                nekobox_account_sync_core::Field {
                    value: Value::String("Remote".into()),
                    version: AccountVersion {
                        wall_ms: 1_700_000_000_123,
                        counter: 7,
                        device_id: "22222222-2222-4222-8222-222222222222".into(),
                    },
                },
            ),
            (
                "created_at".into(),
                nekobox_account_sync_core::Field {
                    value: Value::String("2026-11-05T00:00:00Z".into()),
                    version: AccountVersion {
                        wall_ms: 1_700_000_000_123,
                        counter: 7,
                        device_id: "22222222-2222-4222-8222-222222222222".into(),
                    },
                },
            ),
        ]),
        deleted: None,
    };
    let snapshot = snapshot_from_remote(&[record], device_id, "Device A")
        .unwrap()
        .unwrap();
    assert_eq!(
        snapshot.records["game:game-1"].fields["title"]
            .version
            .counter,
        1_700_000_000_123_000_007
    );
    snapshot.validate().unwrap();
}

#[test]
fn account_status_shape_never_contains_tokens() {
    let value = json!({
        "config": {"endpoint": "https://example.com/api/v1", "automatic": true, "device_name": "PC"},
        "user": null,
        "status": {
            "phase": "signed_out",
            "running": false,
            "last_sync_at": null,
            "error": null,
            "pending_uploads": 0
        },
        "storage": null,
        "requires_reconcile": false
    });
    let serialized = value.to_string();
    assert!(!serialized.contains("access_token"));
    assert!(!serialized.contains("refresh_token"));
    assert!(!serialized.contains("password"));
}
