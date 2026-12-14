//! Cross-device library synchronization orchestration.
//!
//! Transport and database primitives stay replaceable and independent. This
//! layer owns settings, credentials, device identity, operation exclusion,
//! status persistence, attachment sequencing and the automatic scheduler.

mod assets;
mod supplemental;
mod transport;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "e2e_tests.rs"]
mod e2e_tests;

use super::{
    credential::{NativeVault, Vault},
    now, path_text, Backend, Result, ServiceError,
};
use crate::{database::cloud_sync::Snapshot, domain::ErrorCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, RwLock,
    },
    time::{Duration, Instant},
};
use tauri::Emitter;

pub use assets::AssetFailure;
pub use transport::StorageConfig;

pub const CONFIG_KEY: &str = "cloud_sync.config";
pub const DEVICE_KEY: &str = "cloud_sync.device";
pub const STATUS_KEY: &str = "cloud_sync.status";
pub const STATUS_SCOPE_KEY: &str = "cloud_sync.status_scope";
pub const LAST_ATTEMPT_KEY: &str = "cloud_sync.last_attempt";
pub const FAILURE_COUNT_KEY: &str = "cloud_sync.failure_count";
pub const DEFAULT_PREFIX: &str = "nekobox-sync";
const DEVICE_VAULT_SERVICE: &str = "dev.galgame.manager.cloud_sync.device";
const CREDENTIAL_SERVICE_PREFIX: &str = "dev.galgame.manager.cloud_sync.storage";
const MAX_SNAPSHOT_BYTES: usize = 64 * 1024 * 1024;
const WORKER_TICK: Duration = Duration::from_secs(10);
const COMPLETED_EVENT: &str = "cloud_sync:completed";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub enabled: bool,
    pub automatic: bool,
    pub interval_minutes: u32,
    pub device_name: String,
    pub storage: StorageConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            automatic: true,
            interval_minutes: 15,
            device_name: "这台电脑".into(),
            storage: StorageConfig {
                provider: "r2".into(),
                endpoint: String::new(),
                bucket: String::new(),
                region: "auto".into(),
                prefix: DEFAULT_PREFIX.into(),
                access_key_id: String::new(),
                username: String::new(),
                path_style: true,
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct View {
    pub config: Config,
    pub has_secret: bool,
    pub device_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Status {
    pub running: bool,
    pub phase: String,
    pub last_sync_at: Option<String>,
    pub last_error: Option<String>,
    #[serde(default)]
    pub last_error_code: Option<ErrorCode>,
    pub devices: usize,
    pub report: Option<SyncReport>,
    #[serde(default)]
    pub progress: Option<Progress>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Progress {
    pub completed: usize,
    pub total: usize,
    pub remaining: usize,
    pub batch: usize,
    pub failed: usize,
    pub current_object: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncReport {
    pub games: usize,
    pub sessions: usize,
    pub collections: usize,
    pub records: usize,
    pub conflicts: usize,
    pub uploaded: usize,
    pub downloaded: usize,
    #[serde(default)]
    pub deferred: usize,
    #[serde(default)]
    pub snapshot_bytes: usize,
    #[serde(default = "legacy_report_published")]
    pub published: bool,
    #[serde(default = "legacy_report_phase")]
    pub phase: String,
    pub synced_at: String,
    #[serde(default)]
    pub failures: Vec<AssetFailure>,
    #[serde(default)]
    pub missing_fonts: Vec<crate::database::cloud_sync::FontReference>,
    #[serde(default = "legacy_report_published")]
    pub complete: bool,
}

fn legacy_report_published() -> bool {
    true
}

fn legacy_report_phase() -> String {
    "published".into()
}

#[derive(Debug, Deserialize)]
pub struct SaveConfig {
    pub config: Config,
    pub secret: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct DeviceIdentity {
    device_id: String,
    binding: String,
}

#[derive(Clone, Copy, Default)]
struct Schedule {
    failures: u32,
    next_attempt: Option<Instant>,
}

pub struct Manager {
    busy: AtomicBool,
    state: RwLock<Status>,
    schedule: Mutex<Schedule>,
    device_identity: Mutex<()>,
}

impl Manager {
    pub fn load(database: &crate::database::Database) -> Result<Self> {
        let current_scope = database
            .setting::<Config>(CONFIG_KEY)?
            .and_then(|config| normalize_config(config).ok())
            .map(|config| storage_scope(&config.storage));
        let stored_scope = database.setting::<String>(STATUS_SCOPE_KEY)?;
        let scope_matches = current_scope.is_some() && stored_scope == current_scope;
        let mut status = if scope_matches {
            database
                .setting::<Status>(STATUS_KEY)?
                .unwrap_or_else(|| Status {
                    phase: "idle".into(),
                    ..Status::default()
                })
        } else {
            Status {
                phase: "idle".into(),
                ..Status::default()
            }
        };
        // A process that stopped during network work cannot still own the lock.
        if status.running {
            status.phase = "interrupted".into();
        }
        status.running = false;
        if status.phase.is_empty() {
            status.phase = "idle".into();
        }
        let failures = if scope_matches {
            database
                .setting::<u32>(FAILURE_COUNT_KEY)?
                .unwrap_or_default()
        } else {
            0
        };
        let next_attempt = if failures == 0 {
            None
        } else {
            let interval_minutes = database
                .setting::<Config>(CONFIG_KEY)?
                .and_then(|config| normalize_config(config).ok())
                .map(|config| config.interval_minutes)
                .unwrap_or(15);
            let elapsed = database
                .setting::<String>(LAST_ATTEMPT_KEY)?
                .and_then(|value| chrono::DateTime::parse_from_rfc3339(&value).ok())
                .map(|value| {
                    (chrono::Utc::now() - value.with_timezone(&chrono::Utc))
                        .num_seconds()
                        .max(0) as u64
                })
                .unwrap_or(u64::MAX);
            let delay = retry_delay(failures, interval_minutes.saturating_mul(60));
            Some(Instant::now() + delay.saturating_sub(Duration::from_secs(elapsed)))
        };
        Ok(Self {
            busy: AtomicBool::new(false),
            state: RwLock::new(status),
            schedule: Mutex::new(Schedule {
                failures,
                next_attempt,
            }),
            device_identity: Mutex::new(()),
        })
    }

    fn device_id(&self, backend: &Backend, local_vault: &dyn Vault) -> Result<String> {
        let _guard = self.device_identity.lock().map_err(|_| {
            ServiceError(ErrorCode::InternalError, "本机同步标识服务需要重新启动。")
        })?;
        ensure_device_id(backend, local_vault)
    }

    fn begin(&self, phase: &str) -> Result<Operation<'_>> {
        self.busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| ServiceError(ErrorCode::Conflict, "已有跨设备同步任务正在进行。"))?;
        let mut state = self
            .state
            .write()
            .map_err(|_| ServiceError(ErrorCode::InternalError, "同步状态服务需要重新启动。"))?;
        state.running = true;
        state.phase = phase.into();
        state.last_error = None;
        state.last_error_code = None;
        state.progress = None;
        Ok(Operation { manager: self })
    }

    fn status(&self) -> Result<Status> {
        self.state
            .read()
            .map(|state| state.clone())
            .map_err(|_| ServiceError(ErrorCode::InternalError, "同步状态服务需要重新启动。"))
    }

    fn set_phase(&self, phase: &str) -> Result<()> {
        self.state
            .write()
            .map_err(|_| ServiceError(ErrorCode::InternalError, "同步状态服务需要重新启动。"))?
            .phase = phase.into();
        Ok(())
    }

    fn set_devices(&self, devices: usize) -> Result<()> {
        self.state
            .write()
            .map_err(|_| ServiceError(ErrorCode::InternalError, "同步状态服务需要重新启动。"))?
            .devices = devices;
        Ok(())
    }

    fn progress(
        &self,
        backend: &Backend,
        progress: Progress,
        report: Option<&SyncReport>,
    ) -> Result<()> {
        {
            let mut state = self.state.write().map_err(|_| {
                ServiceError(ErrorCode::InternalError, "同步状态服务需要重新启动。")
            })?;
            state.progress = Some(progress);
            if let Some(report) = report {
                state.report = Some(report.clone());
            }
        }
        persist_status(backend, self, 0)
    }

    fn success_without_report(&self) -> Result<()> {
        let mut state = self
            .state
            .write()
            .map_err(|_| ServiceError(ErrorCode::InternalError, "同步状态服务需要重新启动。"))?;
        state.running = false;
        state.phase = "idle".into();
        state.last_error = None;
        state.last_error_code = None;
        Ok(())
    }

    fn clear_for_scope(&self) -> Result<()> {
        let mut state = self
            .state
            .write()
            .map_err(|_| ServiceError(ErrorCode::InternalError, "同步状态服务需要重新启动。"))?;
        state.last_sync_at = None;
        state.last_error = None;
        state.last_error_code = None;
        state.devices = 0;
        state.report = None;
        state.progress = None;
        Ok(())
    }

    fn success(&self, report: &SyncReport, devices: usize, interval_minutes: u32) -> Result<()> {
        {
            let mut state = self.state.write().map_err(|_| {
                ServiceError(ErrorCode::InternalError, "同步状态服务需要重新启动。")
            })?;
            state.running = false;
            state.phase = "idle".into();
            state.last_sync_at = Some(report.synced_at.clone());
            state.last_error = None;
            state.last_error_code = None;
            state.devices = devices;
            state.report = Some(report.clone());
        }
        let mut schedule = self
            .schedule
            .lock()
            .map_err(|_| ServiceError(ErrorCode::InternalError, "同步调度服务需要重新启动。"))?;
        schedule.failures = 0;
        schedule.next_attempt =
            Some(Instant::now() + Duration::from_secs(u64::from(interval_minutes) * 60));
        Ok(())
    }

    fn deferred(&self, report: &SyncReport, devices: usize) -> Result<()> {
        {
            let mut state = self.state.write().map_err(|_| {
                ServiceError(ErrorCode::InternalError, "同步状态服务需要重新启动。")
            })?;
            state.running = false;
            state.phase = if report.failures.is_empty() {
                "deferred"
            } else {
                "partial"
            }
            .into();
            state.last_error = None;
            state.last_error_code = None;
            state.devices = devices;
            state.report = Some(report.clone());
        }
        let mut schedule = self
            .schedule
            .lock()
            .map_err(|_| ServiceError(ErrorCode::InternalError, "同步调度服务需要重新启动。"))?;
        schedule.failures = 0;
        schedule.next_attempt = Some(Instant::now() + Duration::from_secs(60));
        Ok(())
    }

    fn failure(&self, error: &ServiceError, interval_minutes: u32) -> Result<()> {
        {
            let mut state = self.state.write().map_err(|_| {
                ServiceError(ErrorCode::InternalError, "同步状态服务需要重新启动。")
            })?;
            state.running = false;
            state.phase = "idle".into();
            state.last_error = Some(public_error(error).into());
            state.last_error_code = Some(error.0);
        }
        let mut schedule = self
            .schedule
            .lock()
            .map_err(|_| ServiceError(ErrorCode::InternalError, "同步调度服务需要重新启动。"))?;
        schedule.failures = schedule.failures.saturating_add(1);
        schedule.next_attempt = Some(
            Instant::now() + retry_delay(schedule.failures, interval_minutes.saturating_mul(60)),
        );
        Ok(())
    }

    fn reset_schedule(&self, interval_minutes: u32) -> Result<()> {
        let mut schedule = self
            .schedule
            .lock()
            .map_err(|_| ServiceError(ErrorCode::InternalError, "同步调度服务需要重新启动。"))?;
        schedule.failures = 0;
        schedule.next_attempt =
            Some(Instant::now() + Duration::from_secs(u64::from(interval_minutes) * 60));
        Ok(())
    }

    fn automatic_due(&self, config: &Config) -> bool {
        if !config.enabled || !config.automatic {
            return false;
        }
        let Ok(schedule) = self.schedule.lock() else {
            return false;
        };
        schedule
            .next_attempt
            .map(|next| Instant::now() >= next)
            .unwrap_or(true)
    }

    fn begin_attempt(&self) -> Result<()> {
        let mut schedule = self
            .schedule
            .lock()
            .map_err(|_| ServiceError(ErrorCode::InternalError, "同步调度服务需要重新启动。"))?;
        // Avoid a tight retry while this attempt is running or if persistence fails.
        schedule.next_attempt = Some(Instant::now() + WORKER_TICK);
        Ok(())
    }

    fn failures(&self) -> Result<u32> {
        Ok(self
            .schedule
            .lock()
            .map_err(|_| ServiceError(ErrorCode::InternalError, "同步调度服务需要重新启动。"))?
            .failures)
    }
}

struct Operation<'a> {
    manager: &'a Manager,
}

impl Drop for Operation<'_> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.manager.state.write() {
            state.running = false;
            if state.phase.is_empty() {
                state.phase = "idle".into();
            }
        }
        self.manager.busy.store(false, Ordering::Release);
    }
}

pub fn get_config(backend: &Backend) -> Result<View> {
    get_config_with_vault(backend, &NativeVault::new(backend, DEVICE_VAULT_SERVICE)?)
}

/// Restored library data can be stale relative to this device's sync history.
/// Keep the configured target and credentials usable for an explicit manual
/// sync, but never start an automatic merge immediately after a restore.
pub fn pause_automatic_after_restore(backend: &Backend) -> Result<()> {
    let mut config = load_config(backend)?;
    config.automatic = false;
    backend.database()?.put_setting(CONFIG_KEY, &config)?;
    if let Ok(mut schedule) = backend.cloud_sync.schedule.lock() {
        schedule.next_attempt = None;
    }
    Ok(())
}

fn get_config_with_vault(backend: &Backend, local_vault: &dyn Vault) -> Result<View> {
    let config = load_config(backend)?;
    let device_id = backend.cloud_sync.device_id(backend, local_vault)?;
    let has_secret = !auth_required(&config.storage)
        || credential_vault(backend, &config.storage)?
            .read()?
            .is_some();
    Ok(View {
        config,
        has_secret,
        device_id,
    })
}

pub fn save_config(backend: &Backend, request: SaveConfig) -> Result<View> {
    let manager = backend.cloud_sync.begin("checking")?;
    let result = save_config_locked(backend, request);
    finish_operation(backend, &manager, result)
}

fn save_config_locked(backend: &Backend, request: SaveConfig) -> Result<View> {
    let config = normalize_config(request.config)?;
    let old = load_config(backend).ok();
    let old_scope = old.as_ref().map(|old| storage_scope(&old.storage));
    validate_ready_config(&config)?;
    let target_changed = old
        .as_ref()
        .is_some_and(|old| credential_scope(&old.storage) != credential_scope(&config.storage));
    let vault = credential_vault(backend, &config.storage)?;
    let previous = vault.read()?;
    let secret = request.secret.as_deref().map(validate_secret).transpose()?;
    let needs_secret = auth_required(&config.storage);
    if needs_secret && target_changed && secret.is_none() {
        return Err(super::invalid(
            "云端目标或账号已更改，请输入对应密钥，避免复用旧凭据。",
        ));
    }
    let effective = secret
        .map(str::to_owned)
        .or_else(|| previous.clone())
        .unwrap_or_default();
    if needs_secret && effective.is_empty() {
        return Err(super::invalid("请填写云端密钥。"));
    }
    // Constructing validates the concrete transport configuration before either
    // the secret or ordinary settings are changed.
    let _ = transport::Storage::new(&config.storage, &effective)?;
    let wrote_secret = secret.is_some();
    if let Some(secret) = secret {
        vault.write(secret)?;
    }
    let scope = storage_scope(&config.storage);
    let scope_changed = old_scope.as_deref() != Some(scope.as_str());
    if scope_changed {
        backend.cloud_sync.clear_for_scope()?;
    }
    let saved = if scope_changed {
        let status = backend.cloud_sync.status()?;
        backend.database()?.put_settings_atomic(&[
            (
                CONFIG_KEY,
                serde_json::to_value(&config)
                    .map_err(|_| ServiceError(ErrorCode::InternalError, "云同步配置无法保存。"))?,
            ),
            (
                STATUS_KEY,
                serde_json::to_value(status)
                    .map_err(|_| ServiceError(ErrorCode::InternalError, "同步状态无法保存。"))?,
            ),
            (STATUS_SCOPE_KEY, serde_json::json!(scope)),
        ])
    } else {
        backend.database()?.put_setting(CONFIG_KEY, &config)
    };
    if let Err(error) = saved {
        if wrote_secret {
            restore_secret(&vault, previous)?;
        }
        return Err(error);
    }
    if target_changed {
        if let Some(old) = &old {
            if let Ok(old_vault) = credential_vault(backend, &old.storage) {
                let _ = old_vault.delete();
            }
        }
    }
    backend.cloud_sync.reset_schedule(config.interval_minutes)?;
    get_config(backend)
}

pub fn test(backend: &Backend) -> Result<bool> {
    let manager = backend.cloud_sync.begin("checking")?;
    let result = (|| -> Result<bool> {
        let config = load_config(backend)?;
        validate_ready_config(&config)?;
        let secret = load_secret(backend, &config.storage)?;
        transport::Storage::new(&config.storage, &secret)?.test()?;
        Ok(true)
    })();
    let interval = load_config(backend)
        .map(|config| config.interval_minutes)
        .unwrap_or(15);
    match result {
        Ok(value) => {
            manager.manager.reset_schedule(interval)?;
            manager.manager.success_without_report()?;
            persist_status(backend, manager.manager, 0)?;
            Ok(value)
        }
        Err(error) => Err(finish_failure(backend, manager.manager, error, interval)),
    }
}

pub fn sync_library(backend: &Backend, app: Option<&tauri::AppHandle>) -> Result<SyncReport> {
    let manager = backend.cloud_sync.begin("checking")?;
    let result = sync_locked(backend, manager.manager, app);
    match result {
        Ok(report) => Ok(report),
        Err(error) => {
            let interval = load_config(backend)
                .map(|config| config.interval_minutes)
                .unwrap_or(15);
            Err(finish_failure(backend, manager.manager, error, interval))
        }
    }
}

fn sync_locked(
    backend: &Backend,
    manager: &Manager,
    app: Option<&tauri::AppHandle>,
) -> Result<SyncReport> {
    let config = load_config(backend)?;
    if !config.enabled {
        return Err(super::invalid("请先启用跨设备同步。"));
    }
    validate_ready_config(&config)?;
    let secret = load_secret(backend, &config.storage)?;
    let local_vault = NativeVault::new(backend, DEVICE_VAULT_SERVICE)?;
    let device_id = manager.device_id(backend, &local_vault)?;
    let storage = transport::Storage::new(&config.storage, &secret)?;
    sync_with_storage(backend, manager, app, &config, &storage, &device_id)
}

fn merge_remote(
    backend: &Backend,
    scope: &str,
    device_id: &str,
    device_name: &str,
    remote: Vec<Snapshot>,
) -> Result<crate::database::cloud_sync::MergeResult> {
    let active = backend
        .active_playtime
        .lock()
        .map_err(|_| super::invalid("计时服务不可用。"))?;
    if !active.is_empty() {
        return Err(ServiceError(
            ErrorCode::Conflict,
            "游戏正在运行，结束后再合并云端游戏库。",
        ));
    }
    let mut database = backend.database()?;
    database.ensure_recovery_idle_except(None)?;
    database.cloud_sync_merge(scope, device_id, device_name, remote)
}

fn snapshot_cache(backend: &Backend, scope: &str) -> Result<std::path::PathBuf> {
    let mut directory = backend.data_directory.clone();
    for component in ["cloud-sync", scope] {
        directory.push(component);
        match std::fs::symlink_metadata(&directory) {
            Ok(metadata) if super::scanner::linked(&metadata) || !metadata.is_dir() => {
                return Err(super::permission("同步缓存目录不能是链接或特殊文件。"))
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&directory)
                    .map_err(|_| super::permission("无法创建同步缓存目录。"))?
            }
            Err(_) => return Err(super::permission("无法访问同步缓存目录。")),
        }
    }
    Ok(directory)
}

/// The production task is also exercised by the local storage end-to-end tests.
/// Request/asset batch limits never terminate a user-triggered task.
fn sync_with_storage(
    backend: &Backend,
    manager: &Manager,
    app: Option<&tauri::AppHandle>,
    config: &Config,
    storage: &transport::Storage,
    device_id: &str,
) -> Result<SyncReport> {
    let scope = storage_scope(&config.storage);
    manager.begin_attempt()?;
    persist_attempt(backend, &scope)?;
    merge_remote(backend, &scope, device_id, &config.device_name, Vec::new())?;
    let mut conflicts = 0usize;
    manager.set_phase("downloading")?;
    let files = storage.list()?;
    if files.len() > 10_000 {
        return Err(super::invalid("云端设备快照数量异常。"));
    }
    let directory = snapshot_cache(backend, &scope)?;
    let mut by_device: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    let mut remote_paths = std::collections::BTreeSet::new();
    let mut failures = Vec::new();
    let mut downloaded = 0usize;
    // One database transaction receives the full object set for a device so
    // that a current v3 object can take precedence over its legacy archive.
    for file in &files {
        let file_device = snapshot_device_from_name(file)
            .ok_or_else(|| super::invalid("云端包含无效的设备快照文件名。"))?;
        by_device.entry(file_device).or_default().push(file.clone());
    }
    let seen_devices = by_device
        .keys()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    let total_files = files.len();
    let mut index = 0usize;
    for (file_device, device_files) in by_device {
        let mut snapshots = Vec::new();
        for file in device_files {
            index += 1;
            manager.progress(
                backend,
                Progress {
                    completed: index.saturating_sub(1),
                    total: total_files,
                    remaining: total_files.saturating_sub(index.saturating_sub(1)),
                    batch: index / 64 + 1,
                    failed: failures.len(),
                    current_object: file.clone(),
                },
                None,
            )?;
            let loaded = (|| -> Result<Snapshot> {
                let partial = directory.join(format!("{file}.part"));
                assets::retry_transfer(|| {
                    storage.download_file(&file, &partial, MAX_SNAPSHOT_BYTES as u64)?;
                    Ok(())
                })?;
                let bytes = std::fs::read(partial)
                    .map_err(|_| super::permission("无法读取已下载的设备快照。"))?;
                let snapshot: Snapshot = serde_json::from_slice(&bytes)
                    .map_err(|_| super::invalid("云端设备快照格式无效。"))?;
                if snapshot_device_id(&snapshot)? != file_device {
                    return Err(super::invalid("云端设备快照与文件名不一致。"));
                }
                validate_remote_snapshot(&snapshot)?;
                Ok(snapshot)
            })();
            match loaded {
                Ok(snapshot) => {
                    remote_paths.extend(snapshot.cover_paths());
                    snapshots.push(snapshot);
                    downloaded += 1;
                }
                Err(error) => failures.push(AssetFailure {
                    object: file.clone(),
                    direction: "download".into(),
                    size_bytes: None,
                    code: error.0,
                    reason: error.1.into(),
                }),
            }
        }
        // Current-v3 selection is a database-level decision over the complete
        // device group. Old and new object names must never be merged in
        // separate transactions.
        if !snapshots.is_empty() {
            let merged = merge_remote(backend, &scope, device_id, &config.device_name, snapshots)?;
            conflicts = conflicts.saturating_add(merged.conflicts);
        }
    }
    let devices = seen_devices
        .into_iter()
        .chain(std::iter::once(device_id.into()))
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    manager.set_devices(devices)?;
    manager.set_phase("merging")?;
    // Include edits made while metadata was downloading before starting assets.
    let mut merged = merge_remote(backend, &scope, device_id, &config.device_name, Vec::new())?;
    let mut report = SyncReport {
        games: merged.games,
        sessions: merged.sessions,
        collections: merged.collections,
        records: merged.records,
        conflicts: conflicts.saturating_add(merged.conflicts),
        uploaded: 0,
        downloaded,
        deferred: 0,
        snapshot_bytes: 0,
        published: false,
        complete: false,
        phase: "merged".into(),
        synced_at: now(),
        failures,
        missing_fonts: crate::database::cloud_sync::missing_fonts(&*backend.database()?)?,
    };
    let originals = merged.snapshot.cover_paths().len();
    manager.progress(
        backend,
        Progress {
            total: originals,
            remaining: originals,
            batch: 1,
            failed: report.failures.len(),
            ..Progress::default()
        },
        Some(&report),
    )?;
    let publish = |bytes: Vec<u8>, report: &mut SyncReport| -> Result<()> {
        let size = bytes.len() as u64;
        let object = format!("{device_id}.v3.json");
        if let Err(error) = storage.put(&object, bytes) {
            report.failures.push(AssetFailure {
                object: object.clone(),
                direction: "upload".into(),
                size_bytes: Some(size),
                code: error.0,
                reason: error.1.into(),
            });
            report.complete = false;
            report.deferred = report.failures.len();
            let mut progress = manager.status()?.progress.unwrap_or_default();
            progress.current_object = object;
            progress.failed = report.failures.len();
            manager.progress(backend, progress, Some(report))?;
            if let Some(app) = app {
                let _ = app.emit(COMPLETED_EVENT, report.clone());
            }
            return Err(error);
        }
        Ok(())
    };
    // Publish text/settings first. Readers can restore them while originals are
    // still in flight, and the manifest explicitly identifies pending originals.
    assets::pending_manifest(backend, &mut merged.snapshot, &scope)?;
    let initial_bytes = serde_json::to_vec(&merged.snapshot)
        .map_err(|_| super::invalid("本地设备快照无法序列化。"))?;
    if initial_bytes.len() > MAX_SNAPSHOT_BYTES {
        return Err(super::invalid("本地设备快照超过 64 MiB 限制。"));
    }
    publish(initial_bytes.clone(), &mut report)?;
    report.published = true;
    report.uploaded = 1;
    report.snapshot_bytes = initial_bytes.len();
    // Settings and text are usable immediately even when an original is large
    // or unavailable. The final report separately describes original availability.
    if let Some(app) = app {
        let _ = app.emit(COMPLETED_EVENT, report.clone());
    }
    manager.set_phase("transferring")?;
    let initial_failures = report.failures.clone();
    let attachments = assets::synchronize(
        backend,
        storage,
        &merged.snapshot,
        &scope,
        &remote_paths,
        |completed, total, object, summary| {
            report.uploaded = 1 + summary.uploaded;
            report.downloaded = downloaded + summary.downloaded;
            report.failures = initial_failures
                .iter()
                .chain(summary.failures.iter())
                .cloned()
                .collect();
            report.deferred = report.failures.len();
            manager.progress(
                backend,
                Progress {
                    completed,
                    total,
                    remaining: total.saturating_sub(completed),
                    batch: (completed / 64 + 1).min(total.div_ceil(64).max(1)),
                    failed: report.failures.len(),
                    current_object: object.into(),
                },
                Some(&report),
            )
        },
    )?;
    report.uploaded = 1 + attachments.uploaded;
    report.downloaded = downloaded + attachments.downloaded;
    report.failures = initial_failures
        .into_iter()
        .chain(attachments.failures)
        .collect();
    report.deferred = report.failures.len();
    merged.snapshot.assets = attachments.manifest;
    let bytes = serde_json::to_vec(&merged.snapshot)
        .map_err(|_| super::invalid("本地设备快照无法序列化。"))?;
    if bytes.len() > MAX_SNAPSHOT_BYTES {
        return Err(super::invalid("本地设备快照超过 64 MiB 限制。"));
    }
    report.snapshot_bytes = bytes.len();
    manager.set_phase("uploading")?;
    // Publishing metadata is independent of pending originals; the versioned
    // manifest marks each original available/pending, with size and SHA-256.
    if bytes != initial_bytes {
        publish(bytes, &mut report)?;
        report.uploaded += 1;
    }
    report.published = true;
    manager.set_phase("supplemental")?;
    supplemental::merge_into_report(
        &mut report,
        supplemental::synchronize(backend, config, storage, device_id),
        &config.storage.prefix,
    );
    report.phase = if report.complete {
        "published"
    } else {
        "partial"
    }
    .into();
    report.synced_at = now();
    if !report.failures.is_empty() {
        return finish_deferred(backend, manager, app, report, devices);
    }
    manager.success(&report, devices, config.interval_minutes)?;
    persist_success(backend, &scope, manager)?;
    if let Some(app) = app {
        let _ = app.emit(COMPLETED_EVENT, report.clone());
    }
    Ok(report)
}

fn finish_deferred(
    backend: &Backend,
    manager: &Manager,
    app: Option<&tauri::AppHandle>,
    report: SyncReport,
    devices: usize,
) -> Result<SyncReport> {
    manager.deferred(&report, devices)?;
    persist_status(backend, manager, 0)?;
    if let Some(app) = app {
        let _ = app.emit(COMPLETED_EVENT, report.clone());
    }
    Ok(report)
}

pub fn status(backend: &Backend) -> Result<Status> {
    backend.cloud_sync.status()
}

pub fn disconnect(backend: &Backend) -> Result<bool> {
    let manager = backend.cloud_sync.begin("checking")?;
    let result = (|| -> Result<bool> {
        let mut config = load_config(backend)?;
        credential_vault(backend, &config.storage)?.delete()?;
        config.enabled = false;
        backend.database()?.put_setting(CONFIG_KEY, &config)?;
        backend.cloud_sync.reset_schedule(config.interval_minutes)?;
        Ok(true)
    })();
    finish_operation(backend, &manager, result)
}

pub fn scheduler(backend: &Backend, app: tauri::AppHandle) {
    let backend = backend.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(WORKER_TICK);
        let config = match load_config(&backend) {
            Ok(config) => config,
            Err(_) => continue,
        };
        if !backend.cloud_sync.automatic_due(&config) {
            continue;
        }
        let _operation = match backend.operation_gate.read() {
            Ok(guard) => guard,
            Err(_) => continue,
        };
        let _ = sync_library(&backend, Some(&app));
    });
}

fn finish_operation<T>(backend: &Backend, manager: &Operation<'_>, result: Result<T>) -> Result<T> {
    match result {
        Ok(value) => {
            manager.manager.success_without_report()?;
            persist_status(backend, manager.manager, 0)?;
            Ok(value)
        }
        Err(error) => {
            let interval = load_config(backend)
                .map(|config| config.interval_minutes)
                .unwrap_or(15);
            Err(finish_failure(backend, manager.manager, error, interval))
        }
    }
}

fn finish_failure(
    backend: &Backend,
    manager: &Manager,
    error: ServiceError,
    interval_minutes: u32,
) -> ServiceError {
    let _ = manager.failure(&error, interval_minutes);
    let _ = persist_failure(backend, manager);
    error
}

fn load_config(backend: &Backend) -> Result<Config> {
    let config = backend
        .database()?
        .setting::<Config>(CONFIG_KEY)?
        .unwrap_or_default();
    normalize_config(config)
}

fn normalize_config(mut config: Config) -> Result<Config> {
    config.device_name = config.device_name.trim().to_owned();
    if config.device_name.is_empty()
        || config.device_name.chars().count() > 64
        || config.device_name.len() > 256
    {
        return Err(super::invalid("设备名称应为 1～64 个字符。"));
    }
    if !(1..=1440).contains(&config.interval_minutes) {
        return Err(super::invalid("自动同步间隔应为 1～1440 分钟。"));
    }
    config.storage = normalize_storage(config.storage)?;
    Ok(config)
}

fn validate_ready_config(config: &Config) -> Result<()> {
    if !config.storage.endpoint.is_empty() {
        let endpoint = reqwest::Url::parse(&config.storage.endpoint)
            .map_err(|_| super::invalid("云端地址无效。"))?;
        super::network::require_secure_storage(&endpoint)?;
    }
    if config.device_name.is_empty() || config.device_name.chars().count() > 64 {
        return Err(super::invalid("设备名称应为 1～64 个字符。"));
    }
    if !(1..=1440).contains(&config.interval_minutes) {
        return Err(super::invalid("自动同步间隔应为 1～1440 分钟。"));
    }
    match config.storage.provider.as_str() {
        "r2" => {
            if config.storage.endpoint.is_empty()
                || config.storage.bucket.is_empty()
                || config.storage.region.is_empty()
                || config.storage.access_key_id.is_empty()
            {
                return Err(super::invalid("请完整填写 R2 地址、存储桶和凭据账号。"));
            }
        }
        "s3" => {
            if config.storage.endpoint.is_empty()
                || config.storage.bucket.is_empty()
                || config.storage.region.is_empty()
                || config.storage.access_key_id.is_empty()
            {
                return Err(super::invalid(
                    "请完整填写 S3 地址、存储桶、区域和凭据账号。",
                ));
            }
        }
        "webdav" => {
            if config.storage.endpoint.is_empty() {
                return Err(super::invalid("请填写 WebDAV 地址。"));
            }
        }
        _ => return Err(super::invalid("云端服务类型无效。")),
    }
    Ok(())
}

fn normalize_storage(mut storage: StorageConfig) -> Result<StorageConfig> {
    storage.provider = storage.provider.trim().to_ascii_lowercase();
    storage.endpoint = storage.endpoint.trim().to_owned();
    storage.bucket = storage.bucket.trim().to_ascii_lowercase();
    storage.region = storage.region.trim().to_ascii_lowercase();
    storage.prefix = storage.prefix.trim().trim_matches('/').to_owned();
    if storage.prefix.is_empty() {
        storage.prefix = DEFAULT_PREFIX.into();
    }
    storage.access_key_id = storage.access_key_id.trim().to_owned();
    storage.username = storage.username.trim().to_owned();
    if !matches!(storage.provider.as_str(), "r2" | "s3" | "webdav") {
        return Err(super::invalid("云端服务类型无效。"));
    }
    if storage.endpoint.len() > 4096
        || storage.bucket.len() > 255
        || storage.region.len() > 128
        || storage.prefix.len() > 512
        || storage.access_key_id.len() > 2048
        || storage.username.len() > 512
    {
        return Err(super::invalid("云端连接设置过长。"));
    }
    if storage.prefix.contains('\\')
        || !storage.prefix.is_empty()
            && storage
                .prefix
                .split('/')
                .any(|segment| matches!(segment, "." | "..") || segment.is_empty())
        || storage.prefix.chars().any(char::is_control)
    {
        return Err(super::invalid("云端目录前缀包含不安全路径。"));
    }
    if !storage.endpoint.is_empty() {
        let url =
            reqwest::Url::parse(&storage.endpoint).map_err(|_| super::invalid("云端地址无效。"))?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(super::invalid(
                "云端地址只接受不含账号、查询参数或片段的 HTTP/HTTPS 地址。",
            ));
        }
        let mut normalized = url.to_string();
        while normalized.ends_with('/') {
            normalized.pop();
        }
        storage.endpoint = normalized;
    }
    match storage.provider.as_str() {
        "r2" => {
            storage.region = "auto".into();
            storage.path_style = true;
            storage.username.clear();
        }
        "s3" => {
            storage.username.clear();
        }
        "webdav" => {
            storage.bucket.clear();
            storage.region.clear();
            storage.access_key_id.clear();
            storage.path_style = false;
        }
        _ => unreachable!(),
    }
    Ok(storage)
}

fn storage_scope(storage: &StorageConfig) -> String {
    let provider = storage.provider.trim().to_ascii_lowercase();
    let prefix = storage.prefix.trim().trim_matches('/');
    let prefix = if prefix.is_empty() {
        DEFAULT_PREFIX
    } else {
        prefix
    };
    let account = if provider == "webdav" {
        storage.username.trim()
    } else {
        ""
    };
    let bucket = if provider == "webdav" {
        ""
    } else {
        storage.bucket.trim()
    };
    let region = if provider == "webdav" {
        ""
    } else {
        storage.region.trim()
    };
    let path_style = provider != "webdav" && storage.path_style;
    #[derive(Serialize)]
    struct Location<'a> {
        provider: &'a str,
        endpoint: &'a str,
        bucket: &'a str,
        region: &'a str,
        prefix: &'a str,
        account: &'a str,
        path_style: bool,
    }
    digest_json(&Location {
        provider: &provider,
        endpoint: storage.endpoint.trim(),
        bucket,
        region,
        prefix,
        account,
        path_style,
    })
}

fn credential_scope(storage: &StorageConfig) -> String {
    #[derive(Serialize)]
    struct Identity<'a> {
        provider: &'a str,
        endpoint: &'a str,
        bucket: &'a str,
        region: &'a str,
        access_key_id: &'a str,
        username: &'a str,
    }
    digest_json(&Identity {
        provider: &storage.provider,
        endpoint: &storage.endpoint,
        bucket: &storage.bucket,
        region: &storage.region,
        access_key_id: &storage.access_key_id,
        username: &storage.username,
    })
}

fn digest_json(value: &impl Serialize) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(value).expect("static scope serializes"))
    )
}

fn credential_vault(backend: &Backend, storage: &StorageConfig) -> Result<NativeVault> {
    NativeVault::new(
        backend,
        &format!("{CREDENTIAL_SERVICE_PREFIX}.{}", credential_scope(storage)),
    )
}

fn auth_required(storage: &StorageConfig) -> bool {
    storage.provider != "webdav" || !storage.username.is_empty()
}

fn validate_secret(secret: &str) -> Result<&str> {
    if secret.is_empty()
        || secret.len() > 8192
        || secret
            .chars()
            .any(|character| character.is_control() && !matches!(character, '\t' | '\r' | '\n'))
    {
        return Err(super::invalid("云端密钥无效。"));
    }
    Ok(secret)
}

fn load_secret(backend: &Backend, storage: &StorageConfig) -> Result<String> {
    if !auth_required(storage) {
        return Ok(String::new());
    }
    credential_vault(backend, storage)?
        .read()?
        .ok_or_else(|| super::invalid("请填写并保存云端密钥。"))
}

fn ensure_device_id(backend: &Backend, local_vault: &dyn Vault) -> Result<String> {
    let salt = match local_vault.read()? {
        Some(salt) if uuid::Uuid::parse_str(&salt).is_ok() => salt,
        _ => {
            let salt = super::id();
            local_vault.write(&salt)?;
            salt
        }
    };
    let binding = local_binding(backend, &salt)?;
    if let Some(identity) = backend.database()?.setting::<DeviceIdentity>(DEVICE_KEY)? {
        if identity.binding == binding && uuid::Uuid::parse_str(&identity.device_id).is_ok() {
            return Ok(identity.device_id);
        }
    }
    let identity = DeviceIdentity {
        device_id: super::id(),
        binding,
    };
    backend.database()?.put_setting(DEVICE_KEY, &identity)?;
    Ok(identity.device_id)
}

fn local_binding(backend: &Backend, salt: &str) -> Result<String> {
    let host = ["COMPUTERNAME", "HOSTNAME", "HOST"]
        .into_iter()
        .find_map(|key| std::env::var(key).ok())
        .unwrap_or_default();
    Ok(digest_json(&(
        salt,
        path_text(&backend.data_directory)?,
        host,
        std::env::consts::OS,
    )))
}

fn snapshot_device_from_name(name: &str) -> Option<String> {
    let stem = name.strip_suffix(".json")?;
    let id = match stem.split_once('.') {
        Some((id, version))
            if version.len() > 1
                && version.starts_with('v')
                && version[1..].bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            id
        }
        Some(_) => return None,
        None => stem,
    };
    let parsed = uuid::Uuid::parse_str(id).ok()?;
    (parsed.to_string() == id).then(|| parsed.to_string())
}

fn snapshot_device_id(snapshot: &Snapshot) -> Result<String> {
    let parsed = uuid::Uuid::parse_str(&snapshot.device_id)
        .map_err(|_| super::invalid("云端设备标识无效。"))?;
    (parsed.to_string() == snapshot.device_id)
        .then(|| snapshot.device_id.clone())
        .ok_or_else(|| super::invalid("云端设备标识格式不一致。"))
}

fn validate_remote_snapshot(snapshot: &Snapshot) -> Result<()> {
    snapshot.validate()
}

fn persist_attempt(backend: &Backend, scope: &str) -> Result<()> {
    let pending = pending_key(scope);
    backend.database()?.put_settings_atomic(&[
        (LAST_ATTEMPT_KEY, serde_json::json!(now())),
        (pending.as_str(), serde_json::json!(true)),
    ])
}

fn persist_success(backend: &Backend, scope: &str, manager: &Manager) -> Result<()> {
    let status = manager.status()?;
    let pending = pending_key(scope);
    backend.database()?.put_settings_atomic(&[
        (
            STATUS_KEY,
            serde_json::to_value(status)
                .map_err(|_| ServiceError(ErrorCode::InternalError, "同步状态无法保存。"))?,
        ),
        (FAILURE_COUNT_KEY, serde_json::json!(0)),
        (STATUS_SCOPE_KEY, serde_json::json!(scope)),
        (pending.as_str(), serde_json::json!(false)),
    ])
}

fn persist_failure(backend: &Backend, manager: &Manager) -> Result<()> {
    persist_status(backend, manager, manager.failures()?)
}

fn persist_status(backend: &Backend, manager: &Manager, failures: u32) -> Result<()> {
    let status = manager.status()?;
    let scope = load_config(backend)
        .ok()
        .map(|config| storage_scope(&config.storage));
    let mut values = vec![
        (
            STATUS_KEY,
            serde_json::to_value(status)
                .map_err(|_| ServiceError(ErrorCode::InternalError, "同步状态无法保存。"))?,
        ),
        (FAILURE_COUNT_KEY, serde_json::json!(failures)),
    ];
    if let Some(scope) = scope {
        values.push((STATUS_SCOPE_KEY, serde_json::json!(scope)));
    }
    backend.database()?.put_settings_atomic(&values)
}

fn pending_key(scope: &str) -> String {
    format!("cloud_sync.pending.{scope}")
}

fn retry_delay(failures: u32, interval_seconds: u32) -> Duration {
    let interval = interval_seconds.max(1);
    let base = interval.min(60);
    let exponent = failures.saturating_sub(1).min(8);
    Duration::from_secs(u64::from(base.saturating_mul(1u32 << exponent)).min(u64::from(interval)))
}

fn restore_secret(vault: &dyn Vault, previous: Option<String>) -> Result<()> {
    if let Some(secret) = previous {
        vault.write(&secret)
    } else {
        vault.delete()
    }
}

fn public_error(error: &ServiceError) -> &'static str {
    if error.1.contains("云同步快照版本不受支持")
        || error.1.contains("云同步记录标识冲突")
        || error.1.contains("云同步快照")
    {
        return "云端快照与当前统一数据库投影不兼容，请先升级所有设备后重试；本机资料未删除。";
    }
    match error.0 {
        ErrorCode::NetworkUnavailable => "无法连接云端，待同步变更已保留。",
        ErrorCode::PermissionDenied
        | ErrorCode::RateLimited
        | ErrorCode::NotFound
        | ErrorCode::InvalidResponse => error.1,
        ErrorCode::Conflict => "游戏运行或另一项任务尚未结束。",
        ErrorCode::InvalidRequest => error.1,
        ErrorCode::DatabaseError => "本机游戏库暂时无法合并云端记录。",
        _ => "跨设备同步未完成，待同步变更已保留。",
    }
}

pub(crate) fn validate_persistent_setting(key: &str, raw: &str) -> Result<()> {
    match key {
        CONFIG_KEY => normalize_config(
            serde_json::from_str(raw).map_err(|_| super::invalid("云同步配置无效。"))?,
        )
        .map(|_| ()),
        DEVICE_KEY => {
            let identity: DeviceIdentity =
                serde_json::from_str(raw).map_err(|_| super::invalid("本机同步标识无效。"))?;
            if uuid::Uuid::parse_str(&identity.device_id).is_err()
                || identity.binding.len() != 64
                || !identity
                    .binding
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
            {
                return Err(super::invalid("本机同步标识无效。"));
            }
            Ok(())
        }
        STATUS_KEY => serde_json::from_str::<Status>(raw)
            .map(|_| ())
            .map_err(|_| super::invalid("云同步状态无效。")),
        STATUS_SCOPE_KEY => {
            let scope: String =
                serde_json::from_str(raw).map_err(|_| super::invalid("云同步状态作用域无效。"))?;
            if scope.len() == 64
                && scope
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            {
                Ok(())
            } else {
                Err(super::invalid("云同步状态作用域无效。"))
            }
        }
        LAST_ATTEMPT_KEY => serde_json::from_str::<String>(raw)
            .ok()
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(&value).ok())
            .map(|_| ())
            .ok_or_else(|| super::invalid("云同步时间无效。")),
        FAILURE_COUNT_KEY => serde_json::from_str::<u32>(raw)
            .map(|_| ())
            .map_err(|_| super::invalid("云同步重试状态无效。")),
        key if key.starts_with("cloud_sync.pending.") => serde_json::from_str::<bool>(raw)
            .map(|_| ())
            .map_err(|_| super::invalid("云同步待传状态无效。")),
        _ => Ok(()),
    }
}
