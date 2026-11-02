use super::*;
use crate::backend::credential::MemoryVault;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Barrier, Mutex as StdMutex,
    },
};

struct Fixture {
    root: PathBuf,
    backend: Option<Backend>,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("nekobox-cloud-sync-{name}-{}", super::super::id()));
        std::fs::create_dir_all(&root).unwrap();
        let backend = Backend::open(root.join("data")).unwrap();
        Self {
            root,
            backend: Some(backend),
        }
    }

    fn backend(&self) -> &Backend {
        self.backend.as_ref().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        drop(self.backend.take());
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn r2(prefix: &str) -> StorageConfig {
    StorageConfig {
        provider: "r2".into(),
        endpoint: "https://Example.COM/".into(),
        bucket: "library".into(),
        region: "auto".into(),
        prefix: prefix.into(),
        access_key_id: "access-id".into(),
        username: String::new(),
        path_style: true,
    }
}

fn config(prefix: &str) -> Config {
    Config {
        enabled: true,
        automatic: true,
        interval_minutes: 15,
        device_name: "Desk".into(),
        storage: r2(prefix),
    }
}

#[derive(Default)]
struct SharedVault {
    value: StdMutex<Option<String>>,
    writes: AtomicUsize,
}

impl Vault for SharedVault {
    fn read(&self) -> Result<Option<String>> {
        std::thread::sleep(Duration::from_millis(20));
        Ok(self.value.lock().unwrap().clone())
    }

    fn write(&self, value: &str) -> Result<()> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        *self.value.lock().unwrap() = Some(value.into());
        Ok(())
    }

    fn delete(&self) -> Result<()> {
        *self.value.lock().unwrap() = None;
        Ok(())
    }
}

#[test]
fn public_json_contract_uses_the_frontend_field_names() {
    let value = serde_json::to_value(config("NekoBox")).unwrap();
    assert_eq!(value["interval_minutes"], 15);
    assert_eq!(value["device_name"], "Desk");
    assert_eq!(value["storage"]["access_key_id"], "access-id");
    assert_eq!(value["storage"]["path_style"], true);

    let report = SyncReport {
        complete: true,
        failures: Vec::new(),
        missing_fonts: Vec::new(),
        games: 1,
        sessions: 2,
        collections: 3,
        records: 4,
        conflicts: 5,
        uploaded: 6,
        downloaded: 7,
        deferred: 0,
        snapshot_bytes: 8,
        published: true,
        phase: "published".into(),
        synced_at: "2026-10-28T00:00:00Z".into(),
    };
    let value = serde_json::to_value(report).unwrap();
    assert_eq!(value["synced_at"], "2026-10-28T00:00:00Z");
    assert_eq!(value["downloaded"], 7);
    assert_eq!(value["published"], true);

    let legacy: SyncReport = serde_json::from_value(serde_json::json!({
        "games": 1,
        "sessions": 2,
        "collections": 3,
        "records": 4,
        "conflicts": 5,
        "uploaded": 6,
        "downloaded": 7,
        "synced_at": "2026-10-28T00:00:00Z"
    }))
    .unwrap();
    assert!(legacy.published);
    assert_eq!(legacy.phase, "published");
    assert_eq!(legacy.deferred, 0);
}

#[test]
fn initial_config_is_incomplete_but_readable() {
    let fixture = Fixture::new("initial-config");
    let config = load_config(fixture.backend()).unwrap();
    assert!(!config.enabled);
    assert!(config.storage.endpoint.is_empty());
    assert!(config.storage.bucket.is_empty());
    assert_eq!(config.storage.prefix, "nekobox-sync");
    assert!(validate_ready_config(&config).is_err());
}

#[test]
fn storage_scope_normalizes_endpoint_and_ignores_account_changes() {
    let first = normalize_storage(r2("/NekoBox/")).unwrap();
    let mut second = first.clone();
    second.endpoint = "https://example.com".into();
    second.access_key_id = "rotated-account".into();
    second.prefix = "NekoBox".into();
    assert_eq!(first.endpoint, "https://example.com");
    assert_eq!(storage_scope(&first), storage_scope(&second));

    second.prefix = "Another".into();
    assert_ne!(storage_scope(&first), storage_scope(&second));

    let mut empty = normalize_storage(r2("NekoBox")).unwrap();
    empty.prefix.clear();
    let defaulted = normalize_storage(r2("")).unwrap();
    assert_eq!(storage_scope(&empty), storage_scope(&defaulted));
}

#[test]
fn webdav_scope_includes_the_user_but_ignores_path_style() {
    let webdav = |username: &str| StorageConfig {
        provider: "webdav".into(),
        endpoint: "https://dav.example.com/libraries".into(),
        bucket: String::new(),
        region: String::new(),
        prefix: "shared".into(),
        access_key_id: String::new(),
        username: username.into(),
        path_style: false,
    };
    let alice = normalize_storage(webdav("alice")).unwrap();
    let bob = normalize_storage(webdav("bob")).unwrap();
    assert_ne!(storage_scope(&alice), storage_scope(&bob));

    let mut changed_style = alice.clone();
    changed_style.path_style = true;
    assert_eq!(storage_scope(&alice), storage_scope(&changed_style));
}

#[test]
fn credential_binding_tracks_the_target_but_not_the_prefix() {
    let first = normalize_storage(r2("NekoBox")).unwrap();
    let mut same_target = first.clone();
    same_target.prefix = "OtherPrefix".into();
    assert_eq!(credential_scope(&first), credential_scope(&same_target));

    same_target.bucket = "other-bucket".into();
    assert_ne!(credential_scope(&first), credential_scope(&same_target));
}

#[test]
fn device_id_survives_local_reads_but_does_not_follow_a_database_copy() {
    let source = Fixture::new("device-source");
    let target = Fixture::new("device-target");
    let source_vault = MemoryVault::default();
    let target_vault = MemoryVault::default();
    let original = ensure_device_id(source.backend(), &source_vault).unwrap();
    assert_eq!(
        ensure_device_id(source.backend(), &source_vault).unwrap(),
        original
    );

    let copied = source
        .backend()
        .database()
        .unwrap()
        .setting::<DeviceIdentity>(DEVICE_KEY)
        .unwrap()
        .unwrap();
    target
        .backend()
        .database()
        .unwrap()
        .put_setting(DEVICE_KEY, &copied)
        .unwrap();
    let regenerated = ensure_device_id(target.backend(), &target_vault).unwrap();
    assert_ne!(regenerated, original);
}

#[test]
fn restore_pause_preserves_local_identity_clocks_and_manual_sync_access() {
    let fixture = Fixture::new("restore-pause");
    let backend = fixture.backend();
    let before = config("RestorePause");
    backend
        .database()
        .unwrap()
        .put_setting(CONFIG_KEY, &before)
        .unwrap();
    let identity = DeviceIdentity {
        device_id: "11111111-1111-4111-8111-111111111111".into(),
        binding: "local-restore-fixture".into(),
    };
    backend
        .database()
        .unwrap()
        .put_setting(DEVICE_KEY, &identity)
        .unwrap();
    let scope = storage_scope(&before.storage);
    let state_key = format!("cloud_sync.v3.{scope}.state");
    backend
        .database()
        .unwrap()
        .put_setting(&state_key, &serde_json::json!({"counter": 9}))
        .unwrap();
    backend.cloud_sync.schedule.lock().unwrap().next_attempt = Some(Instant::now());

    pause_automatic_after_restore(backend).unwrap();

    let after = load_config(backend).unwrap();
    let mut expected_storage = before.storage.clone();
    expected_storage.endpoint = "https://example.com".into();
    assert!(after.enabled);
    assert!(!after.automatic);
    assert_eq!(
        serde_json::to_value(&after.storage).unwrap(),
        serde_json::to_value(&expected_storage).unwrap()
    );
    assert_eq!(after.interval_minutes, before.interval_minutes);
    assert_eq!(
        backend
            .database()
            .unwrap()
            .setting::<DeviceIdentity>(DEVICE_KEY)
            .unwrap()
            .unwrap()
            .device_id,
        identity.device_id
    );
    assert_eq!(
        backend
            .database()
            .unwrap()
            .setting::<serde_json::Value>(&state_key)
            .unwrap()
            .unwrap(),
        serde_json::json!({"counter": 9})
    );
    assert!(backend
        .cloud_sync
        .schedule
        .lock()
        .unwrap()
        .next_attempt
        .is_none());
}

#[test]
fn concurrent_first_device_reads_share_one_local_identity() {
    let fixture = Fixture::new("device-concurrent");
    let vault = Arc::new(SharedVault::default());
    let barrier = Arc::new(Barrier::new(3));
    let mut workers = Vec::new();
    for _ in 0..2 {
        let backend = fixture.backend().clone();
        let vault = Arc::clone(&vault);
        let barrier = Arc::clone(&barrier);
        workers.push(std::thread::spawn(move || {
            barrier.wait();
            backend.cloud_sync.device_id(&backend, &*vault).unwrap()
        }));
    }
    barrier.wait();
    let ids = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), 1);
    assert_eq!(vault.writes.load(Ordering::SeqCst), 1);
}

#[test]
fn manager_allows_only_one_configuration_or_sync_operation() {
    let fixture = Fixture::new("manager");
    let first = fixture.backend().cloud_sync.begin("checking").unwrap();
    let error = fixture
        .backend()
        .cloud_sync
        .begin("downloading")
        .err()
        .unwrap();
    assert_eq!(error.0, ErrorCode::Conflict);
    drop(first);
    assert!(fixture.backend().cloud_sync.begin("downloading").is_ok());
}

#[test]
fn persisted_report_is_hidden_when_the_storage_scope_changes() {
    let fixture = Fixture::new("status-scope");
    let first = normalize_config(config("First")).unwrap();
    let second = normalize_config(config("Second")).unwrap();
    let first_scope = storage_scope(&first.storage);
    let second_scope = storage_scope(&second.storage);
    let report = SyncReport {
        complete: true,
        failures: Vec::new(),
        missing_fonts: Vec::new(),
        games: 1,
        sessions: 2,
        collections: 3,
        records: 4,
        conflicts: 0,
        uploaded: 5,
        downloaded: 6,
        deferred: 0,
        snapshot_bytes: 7,
        published: true,
        phase: "published".into(),
        synced_at: "2026-10-28T00:00:00Z".into(),
    };
    let status = Status {
        running: false,
        phase: "idle".into(),
        last_sync_at: Some(report.synced_at.clone()),
        last_error: None,
        last_error_code: None,
        devices: 1,
        report: Some(report),
        progress: None,
    };
    {
        let database = fixture.backend().database().unwrap();
        database.put_setting(CONFIG_KEY, &first).unwrap();
        database.put_setting(STATUS_KEY, &status).unwrap();
        database
            .put_setting(STATUS_SCOPE_KEY, &first_scope)
            .unwrap();
    }
    assert!(Manager::load(&fixture.backend().database().unwrap())
        .unwrap()
        .status()
        .unwrap()
        .report
        .is_some());

    fixture
        .backend()
        .database()
        .unwrap()
        .put_setting(CONFIG_KEY, &second)
        .unwrap();
    let loaded = Manager::load(&fixture.backend().database().unwrap()).unwrap();
    let status = loaded.status().unwrap();
    assert_eq!(status.devices, 0);
    assert!(status.report.is_none());
    assert_ne!(first_scope, second_scope);
}

#[test]
fn retry_backoff_is_bounded_by_the_user_interval() {
    assert_eq!(retry_delay(1, 3600), Duration::from_secs(60));
    assert_eq!(retry_delay(2, 3600), Duration::from_secs(120));
    assert_eq!(retry_delay(99, 3600), Duration::from_secs(3600));
    assert_eq!(retry_delay(1, 60), Duration::from_secs(60));
}

#[test]
fn public_errors_keep_actionable_categories_and_messages() {
    let rate_limited = ServiceError(
        ErrorCode::RateLimited,
        "云同步服务请求过于频繁，请稍后重试。",
    );
    assert_eq!(public_error(&rate_limited), rate_limited.1);

    let missing = ServiceError(ErrorCode::NotFound, "云端同步文件不存在。");
    assert_eq!(public_error(&missing), missing.1);

    let offline = ServiceError(ErrorCode::NetworkUnavailable, "internal network");
    assert_eq!(public_error(&offline), "无法连接云端，待同步变更已保留。");
}

#[test]
fn deferred_sync_preserves_last_success_and_does_not_report_a_failure() {
    let fixture = Fixture::new("deferred-status");
    let manager = &fixture.backend().cloud_sync;
    let previous = "2026-10-27T00:00:00Z";
    manager.state.write().unwrap().last_sync_at = Some(previous.into());
    let report = SyncReport {
        complete: true,
        failures: Vec::new(),
        missing_fonts: Vec::new(),
        games: 1,
        sessions: 0,
        collections: 0,
        records: 1,
        conflicts: 0,
        uploaded: 2,
        downloaded: 3,
        deferred: 4,
        snapshot_bytes: 5,
        published: false,
        phase: "merged".into(),
        synced_at: "2026-10-28T00:00:00Z".into(),
    };

    manager.deferred(&report, 2).unwrap();
    let status = manager.status().unwrap();
    assert_eq!(status.phase, "deferred");
    assert_eq!(status.last_sync_at.as_deref(), Some(previous));
    assert!(status.last_error.is_none());
    assert!(status.last_error_code.is_none());
    assert_eq!(status.report.unwrap().deferred, 4);

    let rate_limited = ServiceError(ErrorCode::RateLimited, "请求过于频繁。");
    manager.failure(&rate_limited, 15).unwrap();
    let status = manager.status().unwrap();
    assert_eq!(status.last_error.as_deref(), Some(rate_limited.1));
    assert_eq!(status.last_error_code, Some(ErrorCode::RateLimited));
}

#[test]
fn settings_validation_accepts_our_keys_and_rejects_malformed_values() {
    let raw = serde_json::to_string(&config("NekoBox")).unwrap();
    assert!(validate_persistent_setting(CONFIG_KEY, &raw).is_ok());
    assert!(validate_persistent_setting(
        CONFIG_KEY,
        r#"{"enabled":true,"automatic":true,"interval_minutes":0,"device_name":"x","storage":{}}"#
    )
    .is_err());
    assert!(validate_persistent_setting("cloud_sync.pending.abc", "true").is_ok());
    assert!(validate_persistent_setting("cloud_sync.pending.abc", "{}").is_err());
    assert!(
        validate_persistent_setting(STATUS_SCOPE_KEY, &format!("\"{}\"", "a".repeat(64))).is_ok()
    );
    assert!(validate_persistent_setting(STATUS_SCOPE_KEY, "\"old-scope\"").is_err());
}

#[test]
fn ready_config_requires_an_s3_endpoint() {
    let mut value = config("s3");
    value.storage.provider = "s3".into();
    value.storage.endpoint.clear();
    value.storage.region = "us-east-1".into();
    let value = normalize_config(value).unwrap();
    assert!(validate_ready_config(&value).is_err());
}
