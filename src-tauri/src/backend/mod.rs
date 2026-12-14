//! Production services. No preview fixtures and no frontend-controlled SQL or shell.
pub mod account_sync;
pub mod activity;
pub mod app_settings;
pub mod application_backup;
mod asset_registry;
pub mod asset_store;
pub mod backup_archive;
pub mod backup_crypto;
pub mod bangumi;
pub mod bangumi_account;
pub mod catalog_community;
mod catalog_identity;
pub mod catalog_story;
pub mod cloud_sync;
mod credential;
pub mod custom_fields;
pub mod detail_metadata;
pub mod fonts;
pub mod hikarifield;
pub mod hikarinagi;
pub mod hikarinagi_account;
mod hikarinagi_app;
pub mod hikarinagi_rates;
pub mod hikarinagi_review;
pub mod hikarinagi_settings;
mod http_retry;
pub mod import_metadata;
pub mod kun;
pub mod kun_ratings;
mod launch;
mod metadata_fetch;
mod metadata_identity;
pub(crate) mod metadata_parallel;
pub mod metadata_refresh;
pub mod metadata_search;
pub mod metadata_sources;
pub(crate) mod metadata_text;
pub mod mixed;
pub mod network;
pub mod nextmoe_access;
pub mod nextmoe_account;
pub mod pe;
pub mod personal;
#[cfg(any(windows, test))]
mod play_clock;
pub mod playtime;
pub(crate) mod potatovn_art;
pub mod process_monitor;
pub mod process_selection;
pub mod release_calendar;
pub mod relocation;
pub mod saves;
pub mod scanner;
pub mod screenshot_actions;
pub mod showroom_art;
mod source_requests;
pub mod sources;
pub mod steam;
pub mod supplemental_media;
#[cfg(test)]
mod supplemental_roundtrip_tests;
pub mod thumbnails;
pub mod transfer;
pub mod translation;
pub mod types;
pub mod vndb;
pub mod vndb_settings;
pub mod webdav;
pub mod ymgal;

use crate::{database::Database, domain::protocol::ErrorCode};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use types::BackendStatus;

#[derive(Debug, Clone)]
pub struct ServiceError(pub ErrorCode, pub &'static str);
pub type Result<T> = std::result::Result<T, ServiceError>;
impl From<crate::database::DatabaseError> for ServiceError {
    fn from(_: crate::database::DatabaseError) -> Self {
        Self(
            ErrorCode::DatabaseError,
            "数据库操作失败，请检查便携数据目录及数据库版本。",
        )
    }
}
impl From<rusqlite::Error> for ServiceError {
    fn from(_: rusqlite::Error) -> Self {
        Self(ErrorCode::DatabaseError, "数据库操作失败，请检查数据目录。")
    }
}
pub fn invalid(message: &'static str) -> ServiceError {
    ServiceError(ErrorCode::InvalidRequest, message)
}
pub fn permission(message: &'static str) -> ServiceError {
    ServiceError(ErrorCode::PermissionDenied, message)
}
pub fn missing() -> ServiceError {
    ServiceError(ErrorCode::NotFound, "记录不存在。")
}
pub fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
pub fn enum_text(value: &impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .expect("enum serialization")
        .as_str()
        .expect("enum string")
        .to_owned()
}
pub fn absolute_directory(value: &str) -> Result<PathBuf> {
    let path = Path::new(value);
    if !path.is_absolute() || path.to_string_lossy().contains('\0') {
        return Err(ServiceError(
            ErrorCode::PathInvalid,
            "请输入完整的绝对目录路径。",
        ));
    }
    let canonical = path
        .canonicalize()
        .map_err(|_| ServiceError(ErrorCode::PathInvalid, "目录不存在或无法访问。"))?;
    if !canonical.is_dir() {
        return Err(ServiceError(ErrorCode::PathInvalid, "路径必须是目录。"));
    }
    Ok(canonical)
}
pub fn path_text(path: &Path) -> Result<String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or(ServiceError(ErrorCode::PathInvalid, "路径编码不受支持。"))
}

fn snapshot_before_migration(data_directory: &Path, database: &Path) -> Result<()> {
    if !database.is_file() {
        return Ok(());
    }
    let source = rusqlite::Connection::open_with_flags(
        database,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let has_history: bool = source.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM sqlite_schema
            WHERE type='table' AND name='schema_migrations'
        )",
        [],
        |row| row.get(0),
    )?;
    let version: i64 = if has_history {
        source.query_row(
            "SELECT coalesce(max(version),0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?
    } else {
        // Databases created before migration history existed are migrated from
        // their live schema. Snapshot that image before `Database::open` can
        // create the history table or alter anything.
        0
    };
    let version = u32::try_from(version)
        .map_err(|_| ServiceError(ErrorCode::DatabaseError, "数据库迁移版本超出支持范围。"))?;
    if version >= crate::database::SCHEMA_VERSION {
        return Ok(());
    }

    let directory = data_directory.join("database-backups");
    match std::fs::symlink_metadata(&directory) {
        Ok(metadata) if scanner::linked(&metadata) || !metadata.is_dir() => {
            return Err(permission("迁移安全快照目录不能是链接或特殊文件。"));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir(&directory)
                .map_err(|_| permission("无法创建迁移安全快照目录。"))?;
        }
        Err(_) => return Err(permission("迁移安全快照目录无法访问。")),
    }
    let directory = directory
        .canonicalize()
        .map_err(|_| permission("迁移安全快照目录无法访问。"))?;
    let canonical_data_directory = data_directory
        .canonicalize()
        .map_err(|_| permission("软件数据目录无法访问。"))?;
    if directory.parent() != Some(canonical_data_directory.as_path()) {
        return Err(permission("迁移安全快照目录越出数据目录。"));
    }

    let stem = format!(
        "before-migration-v{}-to-v{}-{}",
        version,
        crate::database::SCHEMA_VERSION,
        id()
    );
    let temporary = directory.join(format!(".{stem}.partial"));
    let destination = directory.join(format!("{stem}.sqlite3"));
    let result = (|| -> Result<()> {
        let mut target = rusqlite::Connection::open(&temporary)?;
        {
            let backup = rusqlite::backup::Backup::new(&source, &mut target)?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            loop {
                if backup.step(128)? == rusqlite::backup::StepResult::Done {
                    break;
                }
                if std::time::Instant::now() > deadline {
                    return Err(ServiceError(
                        ErrorCode::DatabaseError,
                        "迁移前数据库安全快照超时。",
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        target.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
        drop(target);
        // This is a preservation copy, not an imported database. Validate its
        // physical integrity without attempting domain conversion first: even a
        // conversion failure must leave the original-version snapshot available.
        {
            let snapshot = rusqlite::Connection::open_with_flags(
                &temporary,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;
            snapshot.pragma_update(None, "trusted_schema", false)?;
            let integrity: String =
                snapshot.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
            if integrity != "ok"
                || snapshot
                    .prepare("PRAGMA foreign_key_check")?
                    .query([])?
                    .next()?
                    .is_some()
            {
                return Err(ServiceError(
                    ErrorCode::DatabaseError,
                    "迁移前数据库安全快照校验失败。",
                ));
            }
        }
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&temporary)
            .and_then(|file| file.sync_all())
            .map_err(|_| permission("迁移前数据库安全快照无法同步。"))?;
        if destination.exists() {
            return Err(permission("迁移前数据库安全快照目标已存在。"));
        }
        std::fs::rename(&temporary, &destination)
            .map_err(|_| permission("迁移前数据库安全快照无法发布。"))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// Return a Chinese display label for a scraped source tag.
///
/// Providers do not expose a stable localized tag field. Keep the display
/// contract deterministic and offline: Chinese labels pass through, while the
/// common English VNDB/Bangumi labels are mapped locally. Unknown non-Chinese
/// labels are omitted instead of leaking English into the UI.
pub fn localized_source_tag(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if metadata_text::is_chinese_description(value) {
        return Some(value.to_owned());
    }
    let key = value
        .to_ascii_lowercase()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                ' '
            }
        })
        .collect::<String>();
    let translated = match key.split_whitespace().collect::<Vec<_>>().as_slice() {
        ["high", "school", "student", "protagonist"] => "高中生主角",
        ["musical", "environment"] => "音乐环境",
        ["instrumentalist", "protagonist"] => "乐器演奏主角",
        ["protagonist", "s", "childhood", "friend", "as", "a", "heroine"]
        | ["protagonist", "childhood", "friend", "as", "a", "heroine"] => "主角的青梅竹马女主",
        ["protagonist", "s", "cousin", "as", "a", "heroine"]
        | ["protagonist", "cousin", "as", "a", "heroine"] => "主角的表亲女主",
        ["ojousama", "heroine"] => "大小姐女主",
        ["singer", "heroine"] => "歌手女主",
        ["transfer", "student", "heroine"] => "转学生女主",
        ["female", "protagonist"] => "女性主角",
        ["male", "protagonist"] => "男性主角",
        ["multiple", "protagonists"] => "多主角",
        ["slice", "of", "life"] => "日常",
        ["science", "fiction"] | ["sci", "fi"] => "科幻",
        ["sexual", "content"] => "性内容",
        ["all", "ages"] => "全年龄",
        ["school", "life"] => "校园生活",
        ["little", "sister"] => "妹妹",
        ["older", "sister"] => "姐姐",
        ["school", "girl"] => "女学生",
        ["school", "boy"] => "男学生",
        ["magical", "girl"] => "魔法少女",
        ["rich", "girl"] => "大小姐",
        ["school", "club"] => "校园社团",
        ["protagonist", "childhood", "friend"] => "主角的青梅竹马",
        ["childhood", "friend"] => "青梅竹马",
        ["high", "school"] => "高中",
        ["school"] => "校园",
        ["romance"] => "恋爱",
        ["comedy"] => "喜剧",
        ["drama"] => "剧情",
        ["fantasy"] => "奇幻",
        ["mystery"] => "悬疑",
        ["action"] => "动作",
        ["horror"] => "恐怖",
        ["supernatural"] => "超自然",
        ["psychological"] => "心理",
        ["tragedy"] => "悲剧",
        ["yuri"] => "百合",
        ["yaoi"] => "耽美",
        ["music"] => "音乐",
        ["adult"] => "成人",
        ["student"] => "学生",
        ["teacher"] => "教师",
        ["maid"] => "女仆",
        ["tsundere"] => "傲娇",
        ["yandere"] => "病娇",
        ["kuudere"] => "冷娇",
        ["meganekko"] => "眼镜娘",
        ["idol"] => "偶像",
        ["singer"] => "歌手",
        ["musician"] => "音乐家",
        ["artist"] => "艺术家",
        ["writer"] => "作家",
        ["detective"] => "侦探",
        ["nurse"] => "护士",
        ["doctor"] => "医生",
        ["sister"] => "姐妹",
        ["cousin"] => "表亲",
        ["princess"] => "公主",
        ["ojousama"] => "大小姐",
        ["loli"] => "萝莉",
        ["lolicon"] => "恋童",
        ["club"] => "社团",
        _ => return None,
    };
    Some(translated.to_owned())
}

/// Shared production state for backend services.
///
/// Lock hierarchy: `operation_gate` is the outermost gate, followed by
/// `launch_lock`, then save/transfer/backup managers and provider-specific
/// locks. A long network/login operation must release earlier locks first, or
/// run in a worker, so foreground commands remain responsive.
#[derive(Clone)]
pub struct Backend {
    pub db: Arc<Mutex<Database>>,
    pub operation_gate: Arc<std::sync::RwLock<()>>,
    pub translation_snapshot: Option<(translation::Settings, Option<String>)>,
    pub app_settings_snapshot: Option<app_settings::Settings>,
    pub process_controls: Arc<Mutex<process_selection::Controls>>,
    pub active_playtime: Arc<Mutex<std::collections::HashMap<String, u64>>>,
    pub backups: Arc<Mutex<application_backup::Manager>>,
    pub metadata_refresh: Arc<Mutex<metadata_refresh::Manager>>,
    pub metadata_snapshot: Option<metadata_sources::Config>,
    pub metadata_deadline: Option<std::time::Instant>,
    pub metadata_field_selection: bool,
    pub import_batch: Option<String>,
    pub metadata_supplement: bool,
    pub metadata_searches: Arc<Mutex<metadata_search::Searches>>,
    pub metadata_search_cancelled: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub scans: Arc<scanner::ScanManager>,
    pub data_directory: PathBuf,
    pub assets: asset_store::AssetStore,
    pub launch_lock: Arc<Mutex<()>>,
    pub bangumi_lock: Arc<Mutex<()>>,
    pub translation_lock: Arc<Mutex<()>>,
    pub hikarifield_lock: Arc<Mutex<()>>,
    pub hikarifield_worker: Arc<Mutex<()>>,
    pub hikarifield_downloads: Arc<Mutex<hikarifield::Manager>>,
    pub hikarinagi_lock: Arc<Mutex<()>>,
    pub hikarinagi_account_lock: Arc<Mutex<()>>,
    pub hikarinagi_login: Arc<Mutex<hikarinagi_account::LoginFlow>>,
    pub nextmoe_account_lock: Arc<Mutex<()>>,
    pub nextmoe_login: Arc<Mutex<nextmoe_account::LoginFlow>>,
    pub nextmoe_token: Arc<Mutex<Option<nextmoe_account::Credential>>>,
    pub vndb_lock: Arc<Mutex<()>>,
    pub account_sync_lock: Arc<Mutex<()>>,
    pub cloud_sync: Arc<cloud_sync::Manager>,
    pub cover_lock: Arc<Mutex<()>>,
    pub screenshot_lock: Arc<Mutex<()>>,
    pub saves: Arc<Mutex<saves::types::SaveManager>>,
    pub transfers: Arc<Mutex<transfer::TransferManager>>,
    pub prepared_imports: Arc<Mutex<import_metadata::PreparedImports>>,
    _data_lock: Arc<std::fs::File>,
}
impl Backend {
    pub fn unbind_metadata(
        &self,
        request: &crate::domain::requests::UnbindMetadataRequest,
    ) -> Result<()> {
        if !request.confirmed || !metadata_sources::PROVIDERS.contains(&request.provider.as_str()) {
            return Err(invalid("解绑资料需要确认且来源必须是支持的刮削源。"));
        }
        let _guard = self
            .launch_lock
            .lock()
            .map_err(|_| ServiceError(ErrorCode::InternalError, "数据库服务需要重新启动。"))?;
        let mut db = self.database()?;
        let backups = self.data_directory.join("database-backups");
        std::fs::create_dir_all(&backups).map_err(|_| {
            ServiceError(
                ErrorCode::PermissionDenied,
                "无法创建数据库安全快照，已保留资料。",
            )
        })?;
        db.snapshot_to(&backups.join(format!("before-unbind-{}.sqlite3", id())))?;
        db.unbind_metadata(&request.game_id, &request.provider)
    }
    pub fn remove_local_installation(&self, id: &str) -> Result<crate::domain::models::GameDetail> {
        let _launch = self
            .launch_lock
            .lock()
            .map_err(|_| invalid("启动服务需要重新启动。"))?;
        self.database()?.remove_local_installation(id)
    }
    pub fn remove_installation(&self, id: &str) -> Result<crate::domain::models::GameDetail> {
        let _launch = self
            .launch_lock
            .lock()
            .map_err(|_| invalid("启动服务需要重新启动。"))?;
        let mut db = self.database()?;
        let installation = db.installation(id)?;
        if self
            .hikarifield_downloads
            .lock()
            .map_err(|_| invalid("下载服务需要重启。"))?
            .tasks
            .iter()
            .any(|task| {
                task.game_id == installation.game_id
                    && matches!(task.status.as_str(), "queued" | "running")
            })
        {
            return Err(invalid("请先完成或取消此游戏的下载，再移除版本。"));
        }
        if db
            .setting::<serde_json::Value>("saves.restore.pending")?
            .is_some()
        {
            return Err(invalid("存档恢复未完成，请完成回滚后再移除版本。"));
        }
        db.remove_installation(id)
    }
    pub fn remove_record(&self, id: &str, collection: bool) -> Result<bool> {
        let _launch = self
            .launch_lock
            .lock()
            .map_err(|_| ServiceError(ErrorCode::InternalError, "启动服务需要重新启动。"))?;
        if !collection
            && self
                .hikarifield_downloads
                .lock()
                .map_err(|_| invalid("下载服务需要重启。"))?
                .tasks
                .iter()
                .any(|t| t.game_id == id && matches!(t.status.as_str(), "queued" | "running"))
        {
            return Err(invalid("请先完成或取消此游戏的下载，再移除库记录。"));
        }

        let mut db = self.database()?;
        if db
            .setting::<serde_json::Value>("saves.restore.pending")?
            .is_some()
        {
            return Err(invalid("存档恢复未完成，请重新启动完成回滚后再移除记录。"));
        }
        if collection {
            db.get_collection(id)?;
        } else {
            db.get_game(id)?;
            if db.has_open_session(id)? {
                return Err(ServiceError(
                    ErrorCode::Conflict,
                    "游戏正在运行，结束后再移除库记录。",
                ));
            }
        }
        let backups = self.data_directory.join("database-backups");
        std::fs::create_dir_all(&backups).map_err(|_| {
            ServiceError(
                ErrorCode::PermissionDenied,
                "无法创建数据库安全快照，已保留原记录。",
            )
        })?;
        db.snapshot_to(&backups.join(format!("before-remove-{}.sqlite3", self::id())))?;
        if collection {
            db.delete_collection_record(id)
        } else {
            db.remove_game_record(id)
        }
    }
    pub fn open(data_directory: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&data_directory).map_err(|_| {
            ServiceError(
                ErrorCode::PermissionDenied,
                "无法创建 exe 旁 data 目录，请将程序放在可写目录。",
            )
        })?;
        let data_directory = data_directory
            .canonicalize()
            .map_err(|_| ServiceError(ErrorCode::PathInvalid, "无法访问便携数据目录。"))?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(data_directory.join("app.lock"))
            .map_err(|_| {
                ServiceError(
                    ErrorCode::PermissionDenied,
                    "便携数据目录无法写入，请移动程序到可写目录。",
                )
            })?;
        lock.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => {
                ServiceError(ErrorCode::Conflict, "NekoBox 已在运行。")
            }
            std::fs::TryLockError::Error(_) => ServiceError(
                ErrorCode::PermissionDenied,
                "无法锁定便携数据目录，请检查目录权限与文件系统支持。",
            ),
        })?;
        let database_path = data_directory.join("galgame-manager.sqlite3");
        snapshot_before_migration(&data_directory, &database_path)?;
        let mut db = Database::open(database_path).map_err(|error| {
            let diagnostic = format!(
                "NekoBox {}\nDatabase open/migration failed. Keep the original database and database-backups.\n{}\n",
                env!("CARGO_PKG_VERSION"), error,
            );
            if std::fs::write(data_directory.join("database-open-error.log"), diagnostic).is_ok() {
                ServiceError(ErrorCode::DatabaseError,
                    "数据库打开或升级失败，详情见数据目录中的 database-open-error.log。请保留原数据库。")
            } else {
                error.into()
            }
        })?;
        let title_language = db
            .setting::<app_settings::Settings>(app_settings::KEY)?
            .unwrap_or_default()
            .primary_title_language;
        db.project_titles(title_language)?;
        #[cfg(not(test))]
        translation::pin_existing_endpoint(&data_directory, &db)?;
        transfer::apply_pending(&mut db, &data_directory)?;
        db.recover_interrupted()?;
        let cloud_sync = cloud_sync::Manager::load(&db)?;
        let assets = asset_store::AssetStore::new(&data_directory)?;
        let mut backend = Self {
            db: Arc::new(Mutex::new(db)),
            scans: Arc::new(scanner::ScanManager::default()),
            data_directory,
            assets,
            launch_lock: Arc::new(Mutex::new(())),
            bangumi_lock: Arc::new(Mutex::new(())),
            translation_lock: Arc::new(Mutex::new(())),
            hikarifield_lock: Arc::new(Mutex::new(())),
            hikarifield_worker: Arc::new(Mutex::new(())),
            hikarifield_downloads: Arc::new(Mutex::new(hikarifield::Manager::default())),
            hikarinagi_lock: Arc::new(Mutex::new(())),
            hikarinagi_account_lock: Arc::new(Mutex::new(())),
            hikarinagi_login: Arc::new(Mutex::new(hikarinagi_account::LoginFlow::default())),
            nextmoe_account_lock: Arc::new(Mutex::new(())),
            nextmoe_login: Arc::new(Mutex::new(nextmoe_account::LoginFlow::default())),
            nextmoe_token: Arc::new(Mutex::new(None)),
            vndb_lock: Arc::new(Mutex::new(())),
            account_sync_lock: Arc::new(Mutex::new(())),
            cloud_sync: Arc::new(cloud_sync),
            cover_lock: Arc::new(Mutex::new(())),
            screenshot_lock: Arc::new(Mutex::new(())),
            saves: Arc::new(Mutex::new(saves::types::SaveManager::default())),
            transfers: Arc::new(Mutex::new(transfer::TransferManager::default())),
            translation_snapshot: None,
            app_settings_snapshot: None,
            process_controls: Arc::new(Mutex::new(process_selection::Controls::new())),
            active_playtime: Arc::new(Mutex::new(std::collections::HashMap::new())),
            operation_gate: Arc::new(std::sync::RwLock::new(())),
            backups: Arc::new(Mutex::new(application_backup::Manager::default())),
            metadata_refresh: Arc::new(Mutex::new(metadata_refresh::Manager::default())),
            metadata_snapshot: None,
            metadata_deadline: None,
            metadata_field_selection: false,
            import_batch: None,
            metadata_supplement: false,
            metadata_searches: Arc::new(Mutex::new(metadata_search::Searches::default())),
            metadata_search_cancelled: None,
            prepared_imports: Arc::new(Mutex::new(import_metadata::PreparedImports::default())),
            _data_lock: Arc::new(lock),
        };
        backend.recover_cloud_saves()?;
        backend.recover_save_restore()?;
        application_backup::recover(&backend)?;
        backend.retire_legacy_account()?;
        // Recovery may roll the database back to a safety snapshot. Reload
        // scope-bound status after the final database image is in place.
        backend.cloud_sync = Arc::new({
            let database = backend.database()?;
            cloud_sync::Manager::load(&database)?
        });
        #[cfg(not(test))]
        network::configure(app_settings::get(&backend)?);
        Ok(backend)
    }
    // Clean the active library only, after any startup recovery has finished.
    fn retire_legacy_account(&self) -> Result<()> {
        let pending = self.database()?.retire_legacy_account()?;
        if pending {
            #[cfg(not(test))]
            {
                use credential::{NativeVault, Vault};
                if NativeVault::new(self, "dev.galgame.manager.nekobox_account.refresh")
                    .and_then(|vault| vault.delete())
                    .is_err()
                {
                    eprintln!("旧版账号凭据清理未完成，下次启动时重试。");
                    return Ok(());
                }
            }
            self.database()?.finish_account_cleanup()?;
        }
        Ok(())
    }
    pub fn database(&self) -> Result<std::sync::MutexGuard<'_, Database>> {
        self.ensure_search_active()?;
        let db = self
            .db
            .lock()
            .map_err(|_| ServiceError(ErrorCode::InternalError, "数据库服务需要重新启动。"))?;
        self.ensure_search_active()?;
        Ok(db)
    }
    pub fn status(&self) -> Result<BackendStatus> {
        let db = self.database()?;
        Ok(BackendStatus {
            data_directory: path_text(&self.data_directory)?,
            schema_version: db.schema_version()?,
            portable: true,
            last_scan_task_id: db.setting("scan.last_task")?,
        })
    }
}
/// Startup failures remain queryable; a corrupt/unwritable DB never becomes a fake empty library.
pub struct BackendState(pub Result<Backend>);

#[cfg(test)]
mod instance_tests {
    use super::*;

    #[test]
    fn occupied_directory_blocks_startup_before_database_creation_and_recovers() {
        let directory = std::env::temp_dir().join(format!("nekobox-instance-{}", id()));
        std::fs::create_dir_all(&directory).unwrap();
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(directory.join("app.lock"))
            .unwrap();
        lock.try_lock().unwrap();
        let error = Backend::open(directory.clone()).err().unwrap();
        assert_eq!(error.0, ErrorCode::Conflict);
        assert_eq!(error.1, "NekoBox 已在运行。");
        assert!(!directory.join("galgame-manager.sqlite3").exists());
        drop(lock);
        let backend = Backend::open(directory.clone()).unwrap();
        assert!(backend.status().is_ok());
        drop(backend);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn migration_snapshot_covers_databases_without_migration_history() {
        let directory = std::env::temp_dir().join(format!("nekobox-migration-snapshot-{}", id()));
        std::fs::create_dir_all(&directory).unwrap();
        let backend = Backend::open(directory.clone()).unwrap();
        drop(backend);
        let database = directory.join("galgame-manager.sqlite3");
        rusqlite::Connection::open(&database)
            .unwrap()
            .execute_batch("DROP TABLE schema_migrations")
            .unwrap();

        snapshot_before_migration(&directory, &database).unwrap();

        let snapshots = std::fs::read_dir(directory.join("database-backups"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>();
        assert_eq!(snapshots.len(), 1);
        let expected_prefix = format!(
            "before-migration-v0-to-v{}-",
            crate::database::SCHEMA_VERSION
        );
        assert!(snapshots[0]
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(expected_prefix.as_str()));
        let snapshot = rusqlite::Connection::open_with_flags(
            &snapshots[0],
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        assert_eq!(
            snapshot
                .query_row("PRAGMA quick_check", [], |row| row.get::<_, String>(0))
                .unwrap(),
            "ok"
        );
        assert!(snapshot
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .query([])
            .unwrap()
            .next()
            .unwrap()
            .is_none());
        drop(snapshot);
        std::fs::remove_dir_all(directory).unwrap();
    }
    fn old_schema_fixture(label: &str) -> (PathBuf, rusqlite::Connection) {
        let directory = std::env::temp_dir().join(format!("nekobox-upgrade-{label}-{}", id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("galgame-manager.sqlite3");
        let mut db = Database::open(&path).unwrap();
        db.rollback_empty(2).unwrap();
        drop(db);
        let connection = rusqlite::Connection::open(&path).unwrap();
        connection
            .execute(
                "INSERT INTO games(id,title,status) VALUES('old-game','Old game','completed')",
                [],
            )
            .unwrap();
        (directory, connection)
    }

    #[test]
    fn old_schema_upgrade_handles_status_smart_collection() {
        let (directory, connection) = old_schema_fixture("smart");
        let query = serde_json::json!({"page":1,"page_size":20,"search":"",
            "statuses":["completed"],"sources":[],"tag_ids":[],"favorite":null,
            "collection_id":null,"sort":"added_at","direction":"desc"});
        connection
            .execute(
                "INSERT INTO smart_filters(id,name,query_json) VALUES('smart','Completed',?1)",
                [query.to_string()],
            )
            .unwrap();
        connection.execute("INSERT INTO collections(id,name,kind,smart_filter_id) VALUES('collection','Completed','smart','smart')", []).unwrap();
        drop(connection);
        let verified =
            Database::verified_snapshot(&directory.join("galgame-manager.sqlite3")).unwrap();
        assert_eq!(
            verified
                .get_collection("collection")
                .unwrap()
                .summary
                .game_count,
            1
        );
        drop(verified);
        let backend = Backend::open(directory.clone()).unwrap();
        assert_eq!(
            backend
                .database()
                .unwrap()
                .get_collection("collection")
                .unwrap()
                .summary
                .game_count,
            1
        );
        drop(backend);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn old_schema_upgrade_preserves_deleted_game_policy_settings() {
        let (directory, connection) = old_schema_fixture("deleted");
        // Released versions removed metadata.locked but left these settings
        // behind after deleting a game.
        connection.execute("INSERT INTO settings(id,key,value_json) VALUES('orphan-policy','metadata.priority.deleted-game','[\"vndb\"]')", []).unwrap();
        drop(connection);
        let backend = Backend::open(directory.clone()).unwrap();
        let archived: Vec<String> = backend
            .database()
            .unwrap()
            .setting("legacy.orphaned.v4.orphan-policy.metadata.priority.deleted-game")
            .unwrap()
            .unwrap();
        assert_eq!(archived, vec!["vndb"]);
        assert_eq!(
            backend
                .database()
                .unwrap()
                .get_game("old-game")
                .unwrap()
                .summary
                .title,
            "Old game"
        );
        drop(backend);
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn old_schema_upgrade_failure_keeps_original_snapshot_and_diagnostic() {
        let (directory, connection) = old_schema_fixture("failure");
        connection.execute("INSERT INTO settings(id,key,value_json) VALUES('bad-policy','metadata.priority.old-game','{}')", []).unwrap();
        // If an unrelated legacy row is archived before the invalid row fails,
        // the whole migration must roll back, including that archival rename.
        connection.execute("INSERT INTO settings(id,key,value_json) VALUES('orphan-policy','metadata.priority.deleted-game','[]')", []).unwrap();
        drop(connection);
        let error = Backend::open(directory.clone()).err().unwrap();
        assert!(error.1.contains("database-open-error.log"));
        let diagnostic =
            std::fs::read_to_string(directory.join("database-open-error.log")).unwrap();
        assert!(
            diagnostic.contains("metadata.priority.old-game"),
            "{diagnostic}"
        );
        let snapshots = std::fs::read_dir(directory.join("database-backups"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>();
        assert_eq!(snapshots.len(), 1);
        for path in [
            directory.join("galgame-manager.sqlite3"),
            snapshots[0].clone(),
        ] {
            let db = rusqlite::Connection::open_with_flags(
                path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap();
            assert_eq!(
                db.query_row("SELECT max(version) FROM schema_migrations", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                2
            );
            assert_eq!(
                db.query_row("SELECT count(*) FROM games WHERE id='old-game'", [], |r| {
                    r.get::<_, i64>(0)
                })
                .unwrap(),
                1
            );
            assert_eq!(
                db.query_row(
                    "SELECT count(*) FROM settings WHERE key='metadata.priority.deleted-game'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
                1
            );
        }
        std::fs::remove_dir_all(directory).unwrap();
    }
}
