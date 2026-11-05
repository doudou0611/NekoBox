//! Versioned application packages; selective data, bounded attachments and restart recovery.
use super::*;
use super::{
    credential::{NativeVault, Vault},
    saves::files,
};
use crate::database::application_backup::{selected, Data, CATEGORIES};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{Cursor, Read, Write},
    time::{Duration, Instant},
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};
#[path = "application_backup/streaming.rs"]
mod streaming;
pub const KEY: &str = "backup.config";
/// Portable library facts and resources. Device paths, original screenshots,
/// installed source files, fonts and save-file trees are deliberately absent.
pub const EXPORT_CATEGORIES: [&str; 11] = [
    "metadata",
    "covers",
    "playtime",
    "groups",
    "personal",
    "settings",
    "identity",
    "domain_state",
    "custom_fields",
    "assets",
    "supplemental_data",
];
pub const FULL_BACKUP_CATEGORIES: [&str; 16] = [
    "metadata",
    "covers",
    "playtime",
    "groups",
    "personal",
    "settings",
    "identity",
    "domain_state",
    "custom_fields",
    "assets",
    "supplemental_data",
    "device_config",
    "fonts",
    "screenshots",
    "save_archives",
    "current_saves",
];
pub const LEGACY_FULL_BACKUP_CATEGORIES: [&str; 15] = [
    "metadata",
    "covers",
    "playtime",
    "groups",
    "personal",
    "settings",
    "identity",
    "domain_state",
    "custom_fields",
    "assets",
    "device_config",
    "fonts",
    "screenshots",
    "save_archives",
    "current_saves",
];
fn full_backup_categories() -> Vec<String> {
    let mut values = FULL_BACKUP_CATEGORIES
        .iter()
        .map(|value| (*value).to_owned())
        .collect::<Vec<_>>();
    values.sort();
    values.dedup();
    values
}
const PENDING: &str = "backup.restore.pending";
const JOURNAL: &str = "backup.restore.journal";
const PENDING_FILE: &str = "pending.json";
const JOURNAL_FILE: &str = "journal.json";
const JOURNAL_COMMITTED_FILE: &str = "journal.committed.json";
const RESTORE_STATE_LIMIT: u64 = 1024 * 1024;
const LIMIT: u64 = 2 * 1024 * 1024 * 1024;
const SERVICES: [&str; 8] = [
    "dev.galgame.manager.bangumi",
    "dev.galgame.manager.translation",
    "dev.galgame.manager.translation.endpoint",
    "dev.galgame.manager.hikarinagi",
    "dev.galgame.manager.hikarinagi.account",
    "dev.galgame.manager.vndb",
    "dev.galgame.manager.webdav",
    "dev.galgame.manager.backup.password",
];
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomaticDestination {
    #[default]
    Local,
    SyncDrive,
    Webdav,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupMode {
    #[default]
    LibraryExport,
    FullBackup,
}

impl BackupMode {
    fn categories(self) -> Vec<String> {
        match self {
            Self::LibraryExport => EXPORT_CATEGORIES.iter().map(|s| s.to_string()).collect(),
            Self::FullBackup => full_backup_categories(),
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub categories: Vec<String>,
    pub directory: String,
    pub automatic: bool,
    pub automatic_destination: AutomaticDestination,
    pub automatic_directory: String,
    pub on_startup: bool,
    pub on_game_exit: bool,
    pub interval_minutes: u32,
    pub retention: u32,
    #[serde(default = "default_max_archive_gib")]
    pub max_archive_gib: u64,
    pub upload_local: bool,
    pub mode: BackupMode,
    pub webdav_url: String,
    pub webdav_directory: String,
    pub webdav_username: String,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            categories: BackupMode::FullBackup.categories(),
            directory: String::new(),
            automatic: false,
            automatic_destination: AutomaticDestination::Local,
            automatic_directory: String::new(),
            on_startup: false,
            on_game_exit: false,
            interval_minutes: 0,
            retention: 10,
            max_archive_gib: default_max_archive_gib(),
            upload_local: false,
            mode: BackupMode::FullBackup,
            webdav_url: String::new(),
            webdav_directory: String::new(),
            webdav_username: String::new(),
        }
    }
}
const fn default_max_archive_gib() -> u64 {
    64
}
#[derive(Serialize)]
pub struct ConfigView {
    #[serde(flatten)]
    pub config: Config,
    pub has_webdav_password: bool,
}
#[derive(Deserialize)]
pub struct SaveConfig {
    #[serde(flatten)]
    pub config: Config,
    pub webdav_password: Option<String>,
    #[serde(default)]
    pub confirmed_cleanup: bool,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u32,
    pub schema_version: u32,
    pub app_version: String,
    pub backup_id: String,
    pub created_at: String,
    pub reason: String,
    pub categories: Vec<String>,
    pub files: BTreeMap<String, saves::types::FileStamp>,
    pub current_save_paths: BTreeMap<String, String>,
    #[serde(default)]
    pub mode: BackupMode,
    #[serde(default = "complete_by_default")]
    pub complete: bool,
    #[serde(default)]
    pub missing_items: Vec<String>,
    #[serde(default)]
    pub file_count: u64,
    #[serde(default)]
    pub total_bytes: u64,
}
fn complete_by_default() -> bool {
    true
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Backup {
    pub backup_id: String,
    pub path: String,
    pub created_at: String,
    pub reason: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub categories: Vec<String>,
    pub encrypted: bool,
    #[serde(default)]
    pub mode: BackupMode,
    #[serde(default)]
    pub file_count: u64,
    #[serde(default)]
    pub total_bytes: u64,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Status {
    pub running: bool,
    pub phase: String,
    pub message: String,
    pub last_backup: Option<Backup>,
    pub pending_restore: bool,
    pub cloud_status: String,
    pub last_upload_at: Option<String>,
}
#[derive(Default)]
pub struct Manager {
    pub state: Status,
    pub previews: HashMap<String, PreviewState>,
    automatic_queue: std::collections::VecDeque<&'static str>,
    automatic_worker: bool,
}
pub struct PreviewState {
    pub preview: RestorePreview,
    pub sha256: String,
    pub package: PreviewPackage,
    pub source: std::path::PathBuf,
    pub password: String,
    pub expires: Instant,
}
pub enum PreviewPackage {
    Legacy(Vec<u8>),
    Disk(Box<streaming::PreparedBackup>),
}
#[derive(Deserialize)]
pub struct CreateRequest {
    #[serde(skip)]
    pub categories: Vec<String>,
    pub directory: String,
    #[serde(skip)]
    pub password: Option<String>,
    #[serde(default)]
    pub mode: BackupMode,
}
#[derive(Deserialize)]
pub struct DeleteRequest {
    pub backup_id: String,
    pub path: String,
    pub confirmed: bool,
}
#[derive(Serialize)]
pub struct DeleteResult {
    pub trash_path: String,
}
#[derive(Deserialize)]
pub struct PreviewRequest {
    pub path: String,
    #[serde(skip)]
    pub password: Option<String>,
}
#[derive(Clone, Serialize)]
pub struct RestorePreview {
    pub preview_id: String,
    pub confirmation_token: String,
    pub created_at: String,
    pub categories: Vec<String>,
    pub game_count: usize,
    pub attachment_count: usize,
    pub size_bytes: u64,
    pub save_paths: BTreeMap<String, String>,
    pub mode: BackupMode,
    pub complete: bool,
    pub missing_items: Vec<String>,
    pub file_count: u64,
    pub total_bytes: u64,
}
#[derive(Deserialize)]
pub struct ConfirmRequest {
    pub preview_id: String,
    pub confirmation_token: String,
    pub confirmed: bool,
    pub categories: Vec<String>,
    pub save_destinations: BTreeMap<String, String>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Pending {
    file: String,
    sha256: String,
    categories: Vec<String>,
    save_destinations: BTreeMap<String, String>,
    current_manifests: BTreeMap<String, saves::types::Manifest>,
    #[serde(default)]
    max_archive_gib: Option<u64>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Swap {
    target: String,
    stage: String,
    original: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct Journal {
    committed: bool,
    #[serde(default)]
    credentials: bool,
    swaps: Vec<Swap>,
    safety_file: String,
    #[serde(default)]
    attachments: Vec<JournalAttachment>,
}
#[derive(Clone, Serialize, Deserialize)]
struct JournalAttachment {
    relative: String,
    size_bytes: u64,
    sha256: String,
}
pub struct Package {
    pub manifest: Manifest,
    pub data: Data,
    pub attachments: BTreeMap<String, Vec<u8>>,
    pub credentials: BTreeMap<String, Option<String>>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PackageFormat {
    Legacy,
    Disk,
}

fn package_format_and_manifest(
    path: &Path,
    max_manifest_bytes: u64,
) -> Result<(PackageFormat, Option<Manifest>)> {
    let mut file = fs::File::open(path).map_err(io)?;
    let mut magic = [0_u8; 8];
    let count = file.read(&mut magic).map_err(io)?;
    if count == magic.len() && &magic == b"GMBKENC1" {
        return Ok((PackageFormat::Legacy, None));
    }
    drop(file);

    let mut zip = ZipArchive::new(fs::File::open(path).map_err(io)?)
        .map_err(|_| invalid("不是有效的软件备份包。"))?;
    let mut entry = zip
        .by_name("manifest.json")
        .map_err(|_| invalid("备份缺少清单。"))?;
    if entry.is_dir() || entry.is_symlink() || entry.size() > max_manifest_bytes {
        return Err(invalid("备份清单无效或过大。"));
    }
    let expected = entry.size();
    let mut bytes = Vec::with_capacity(expected as usize);
    entry
        .by_ref()
        .take(expected.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() as u64 != expected {
        return Err(invalid("备份清单大小不匹配。"));
    }
    #[derive(Deserialize)]
    struct VersionProbe {
        version: u32,
    }
    let probe: VersionProbe =
        serde_json::from_slice(&bytes).map_err(|_| invalid("备份清单无效。"))?;
    let format = match probe.version {
        1 => PackageFormat::Legacy,
        2 | 3 => PackageFormat::Disk,
        _ => return Err(invalid("备份版本或标识不兼容。")),
    };
    let manifest: Manifest =
        serde_json::from_slice(&bytes).map_err(|_| invalid("备份清单无效。"))?;
    Ok((format, Some(manifest)))
}

fn package_digest(
    path: &Path,
    format: PackageFormat,
    policy: streaming::DiskBackupPolicy,
) -> Result<saves::types::FileStamp> {
    files::digest(
        path,
        match format {
            PackageFormat::Legacy => LIMIT,
            PackageFormat::Disk => policy.max_archive_bytes,
        },
    )
}
fn legacy_package_is_encrypted(path: &Path) -> Result<bool> {
    let mut file = fs::File::open(path).map_err(io)?;
    let mut magic = [0_u8; 8];
    let count = file.read(&mut magic).map_err(io)?;
    Ok(count == magic.len() && &magic == b"GMBKENC1")
}
pub(crate) fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn io(_: impl std::fmt::Display) -> ServiceError {
    ServiceError(
        ErrorCode::PermissionDenied,
        "备份文件无法访问或写入，请检查权限和磁盘空间。",
    )
}
fn restore_directory(b: &Backend) -> Result<PathBuf> {
    let directory = b.data_directory.join("application-restores");
    match fs::symlink_metadata(&directory) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            return Err(permission("恢复状态目录不能是链接或特殊文件。"));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&directory).map_err(io)?;
        }
        Err(_) => return Err(permission("无法访问恢复状态目录。")),
    }
    let directory = directory
        .canonicalize()
        .map_err(|_| permission("无法访问恢复状态目录。"))?;
    if directory.parent() != Some(b.data_directory.as_path()) {
        return Err(permission("恢复状态目录越出软件数据目录。"));
    }
    Ok(directory)
}
fn restore_state_path(b: &Backend, name: &str) -> Result<PathBuf> {
    Ok(restore_directory(b)?.join(name))
}
fn read_restore_state<T: serde::de::DeserializeOwned>(
    b: &Backend,
    name: &str,
) -> Result<Option<T>> {
    let path = restore_state_path(b, name)?;
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            return Err(permission("恢复状态记录不能是链接或特殊文件。"));
        }
        Ok(metadata) if metadata.len() > RESTORE_STATE_LIMIT => {
            return Err(invalid("恢复状态记录过大。"));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(permission("无法访问恢复状态记录。")),
    }
    let bytes = fs::read(&path).map_err(io)?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| invalid("恢复状态记录损坏，已停止自动恢复。"))
}
fn write_restore_state<T: Serialize>(b: &Backend, name: &str, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec(value)
        .map_err(|_| ServiceError(ErrorCode::InternalError, "恢复状态无法编码。"))?;
    if bytes.len() as u64 > RESTORE_STATE_LIMIT {
        return Err(invalid("恢复状态记录过大。"));
    }
    let path = restore_state_path(b, name)?;
    if path.exists() {
        let current = fs::read(&path).map_err(io)?;
        if current == bytes {
            return Ok(());
        }
        return Err(permission("恢复状态记录已存在且内容不同，已停止覆盖。"));
    }
    atomic_write(&path, &bytes)
}
fn remove_restore_state(b: &Backend, name: &str) -> Result<()> {
    let path = restore_state_path(b, name)?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(permission("无法清理恢复状态记录。")),
    }
}
fn pending_restore(b: &Backend) -> Result<Option<Pending>> {
    match read_restore_state(b, PENDING_FILE)? {
        Some(value) => Ok(Some(value)),
        None => b.database()?.setting(PENDING),
    }
}
fn recovery_journal(b: &Backend) -> Result<Option<Journal>> {
    match read_restore_state(b, JOURNAL_FILE)? {
        Some(value) => Ok(Some(value)),
        None => b.database()?.setting(JOURNAL),
    }
}
fn journal_is_committed(b: &Backend, journal: &Journal) -> Result<bool> {
    if journal.committed {
        return Ok(true);
    }
    Ok(read_restore_state::<bool>(b, JOURNAL_COMMITTED_FILE)?.unwrap_or(false))
}
fn categories(values: &[String]) -> Result<()> {
    if values.is_empty()
        || values.len() > CATEGORIES.len() + 1
        || values
            .iter()
            .any(|s| !CATEGORIES.contains(&s.as_str()) && s != "credentials")
        || values
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            != values.len()
    {
        return Err(invalid("请选择有效且不重复的备份类别。"));
    }
    Ok(())
}
fn bounded(path: &Path) -> Result<Vec<u8>> {
    files::ancestors(path)?;
    if fs::metadata(path).map_err(io)?.len() > LIMIT {
        return Err(invalid("备份包超过 2 GB 限制。"));
    }
    fs::read(path).map_err(io)
}
fn managed_directory(b: &Backend) -> Result<PathBuf> {
    let p = b.data_directory.join("application-backups");
    fs::create_dir_all(&p).map_err(io)?;
    files::ancestors(&p)?;
    Ok(p)
}
fn default_directory(b: &Backend, c: &Config) -> Result<PathBuf> {
    if c.directory.is_empty() {
        managed_directory(b)
    } else {
        absolute_directory(&c.directory)
    }
}
fn automatic_directory(b: &Backend, c: &Config) -> Result<PathBuf> {
    match c.automatic_destination {
        AutomaticDestination::SyncDrive => {
            let root = b
                .cloud_save_root()?
                .ok_or_else(|| invalid("请先在设置中选择同步盘根目录。"))?;
            let root = files::directory(&root)?;
            let directory = root.join("Backup");
            fs::create_dir_all(&directory).map_err(io)?;
            files::ancestors(&directory)?;
            Ok(directory)
        }
        AutomaticDestination::Local if !c.automatic_directory.is_empty() => {
            absolute_directory(&c.automatic_directory)
        }
        _ => default_directory(b, c),
    }
}
fn credential_values(b: &Backend) -> Result<BTreeMap<String, Option<String>>> {
    SERVICES
        .into_iter()
        .map(|s| Ok((s.into(), NativeVault::new(b, s)?.read()?)))
        .collect()
}
fn write_credentials(b: &Backend, values: &BTreeMap<String, Option<String>>) -> Result<()> {
    if values.keys().any(|s| !SERVICES.contains(&s.as_str())) {
        return Err(invalid("备份包含未知凭据。"));
    }
    for (s, v) in values {
        let vault = NativeVault::new(b, s)?;
        if let Some(v) = v {
            vault.write(v)?
        } else {
            vault.delete()?
        }
    }
    Ok(())
}
pub fn get_config(b: &Backend) -> Result<ConfigView> {
    let mut config: Config = b.database()?.setting(KEY)?.unwrap_or_default();
    config.categories = BackupMode::FullBackup.categories();
    let stored: Option<serde_json::Value> = b.database()?.setting(KEY)?;
    if config.upload_local
        && stored
            .as_ref()
            .is_some_and(|v| v.get("automatic_destination").is_none())
    {
        config.automatic_destination = AutomaticDestination::Webdav;
    }
    Ok(ConfigView {
        config,
        has_webdav_password: NativeVault::new(b, "dev.galgame.manager.webdav")?
            .read()?
            .is_some(),
    })
}
pub fn save_config(b: &Backend, mut q: SaveConfig) -> Result<ConfigView> {
    q.config.categories = q.config.mode.categories();
    q.config.upload_local = q.config.automatic_destination == AutomaticDestination::Webdav;
    if !(1..=100).contains(&q.config.retention)
        || q.config.interval_minutes > 10080
        || !(3..=256).contains(&q.config.max_archive_gib)
        || q.config.automatic && !q.confirmed_cleanup
    {
        return Err(invalid("自动备份保留数量或清理确认无效。"));
    }
    if q.config.automatic
        && !q.config.on_startup
        && !q.config.on_game_exit
        && q.config.interval_minutes == 0
    {
        return Err(invalid("请为自动备份至少选择一个触发时机。"));
    }
    if q.config.upload_local && q.config.webdav_url.is_empty() {
        return Err(invalid("同步本地备份前请配置 WebDAV 地址。"));
    }
    default_directory(b, &q.config)?;
    if q.config.automatic {
        automatic_directory(b, &q.config)?;
    }
    if !q.config.webdav_url.is_empty() {
        super::webdav::base(&q.config)?;
    }
    let old = b.database()?.setting::<Config>(KEY)?.unwrap_or_default();
    if (old.webdav_url != q.config.webdav_url || old.webdav_username != q.config.webdav_username)
        && q.webdav_password.is_none()
        && NativeVault::new(b, "dev.galgame.manager.webdav")?
            .read()?
            .is_some()
    {
        return Err(invalid(
            "更换 WebDAV 地址时请输入对应密码，避免向新地址发送旧凭据。",
        ));
    }
    if q.webdav_password.as_ref().is_some_and(|v| v.len() > 8192) {
        return Err(invalid("WebDAV 密码过长。"));
    }
    let webdav=q.webdav_password.map(|password|if password.is_empty(){String::new()}else{serde_json::json!({"url":q.config.webdav_url,"username":q.config.webdav_username,"password":password}).to_string()});
    let updates = [
        ("dev.galgame.manager.webdav", webdav),
        ("dev.galgame.manager.backup.password", Some(String::new())),
    ];
    let mut previous = Vec::new();
    let operation = (|| -> Result<()> {
        for (service, value) in updates {
            if let Some(value) = value {
                let vault = NativeVault::new(b, service)?;
                previous.push((service, vault.read()?));
                if value.is_empty() {
                    vault.delete()?;
                } else {
                    vault.write(&value)?;
                }
            }
        }
        b.database()?.put_setting(KEY, &q.config)?;
        Ok(())
    })();
    if let Err(error) = operation {
        for (service, value) in previous.into_iter().rev() {
            let vault = NativeVault::new(b, service)?;
            if let Some(v) = value {
                vault.write(&v)?;
            } else {
                vault.delete()?;
            }
        }
        return Err(error);
    }
    get_config(b)
}
fn add(entries: &mut BTreeMap<String, Vec<u8>>, name: String, bytes: Vec<u8>) -> Result<()> {
    if !files::valid_name(&name) || entries.contains_key(&name) {
        return Err(invalid("备份附件路径无效或重复。"));
    }
    if entries.values().map(|v| v.len() as u64).sum::<u64>() + bytes.len() as u64 > LIMIT {
        return Err(invalid("所选内容超过 2 GB 限制。"));
    }
    entries.insert(name, bytes);
    Ok(())
}
fn capture(b: &Backend, chosen: Vec<String>, reason: &str) -> Result<Package> {
    categories(&chosen)?;
    let mut data = b.database()?.export_application_data(&chosen)?;
    if !selected(&chosen, "covers") {
        strip_custom_artwork(&mut data)?;
    }
    let mut attachments = BTreeMap::new();
    let mut current_save_paths = BTreeMap::new();
    // Only referenced content is captured, never the entire application directory.
    if selected(&chosen, "fonts") {
        for row in data.tables.get("settings").into_iter().flatten() {
            if row.get("key").and_then(serde_json::Value::as_str) != Some(super::fonts::KEY) {
                continue;
            }
            let library: Vec<super::fonts::FontEntry> = row
                .get("value_json")
                .and_then(serde_json::Value::as_str)
                .and_then(|value| serde_json::from_str(value).ok())
                .ok_or_else(|| invalid("字体库记录无效。"))?;
            for font in library {
                add(
                    &mut attachments,
                    format!("fonts/{}", font.filename),
                    super::fonts::read_cached(b, &font.filename)?,
                )?;
            }
        }
    }
    if selected(&chosen, "covers") {
        let mut paths = std::collections::BTreeSet::new();
        for table in ["games", "collections"] {
            for r in data.tables.get(table).into_iter().flatten() {
                if let Some(p) = r.get("cover_path").and_then(serde_json::Value::as_str) {
                    if !p.is_empty() {
                        paths.insert(p.to_owned());
                    }
                }
            }
        }
        for r in data.tables.get("metadata_records").into_iter().flatten() {
            if r.get("field_name").and_then(serde_json::Value::as_str) == Some("cover_path") {
                if let Some(p) = r
                    .get("value_json")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|s| serde_json::from_str::<String>(s).ok())
                {
                    paths.insert(p);
                }
            }
        }
        paths.extend(custom_artwork_paths(&data)?);
        for path in data.collection_covers.values().flatten() {
            paths.insert(path.clone());
        }
        for p in paths {
            import_metadata::validate_cover(b, &p)?;
            let path = b.data_directory.join(&p);
            add(&mut attachments, p, bounded(&path)?)?;
        }
    }
    if selected(&chosen, "screenshots") {
        for r in data.tables.get_mut("screenshots").into_iter().flatten() {
            let raw = r
                .get("absolute_path")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| invalid("截图路径无效。"))?;
            let path = Path::new(raw);
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .filter(|e| {
                    ["png", "jpg", "jpeg", "webp", "gif"].contains(&e.to_ascii_lowercase().as_str())
                })
                .ok_or_else(|| invalid("截图类型无效。"))?;
            let bytes = bounded(path)?;
            if bytes.len() > 64 * 1024 * 1024 {
                return Err(invalid("截图超过 64 MB。"));
            }
            image::load_from_memory(&bytes).map_err(|_| invalid("截图内容无效。"))?;
            let name = format!(
                "backup-screenshots/{}.{}",
                hash(&bytes),
                ext.to_ascii_lowercase()
            );
            attachments.entry(name.clone()).or_insert(bytes);
            r.insert("absolute_path".into(), serde_json::Value::String(name));
            r.insert("thumbnail_path".into(), serde_json::Value::Null);
        }
    }
    if selected(&chosen, "save_archives") {
        for r in data.tables.get("save_snapshots").into_iter().flatten() {
            let path = r
                .get("archive_path")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| invalid("快照路径无效。"))?;
            let relative = Path::new(path)
                .strip_prefix(&b.data_directory)
                .map_err(|_| invalid("快照不在软件管理目录中。"))?
                .to_str()
                .ok_or_else(|| invalid("快照路径编码无效。"))?
                .replace('\\', "/");
            if !relative.starts_with("save-backups/") {
                return Err(invalid("快照路径边界无效。"));
            }
            let bytes = bounded(Path::new(path))?;
            if r.get("sha256").and_then(serde_json::Value::as_str) != Some(hash(&bytes).as_str()) {
                return Err(invalid("存档快照已改变。"));
            }
            add(&mut attachments, relative, bytes)?;
        }
    }
    if selected(&chosen, "current_saves") {
        for r in data.tables.get("save_profiles").into_iter().flatten() {
            let profile = r["id"].as_str().ok_or_else(|| invalid("存档配置无效。"))?;
            let source = r["source_path"]
                .as_str()
                .ok_or_else(|| invalid("存档路径无效。"))?;
            if b.database()?
                .has_open_session(r["game_id"].as_str().unwrap_or_default())?
            {
                return Err(invalid("实际存档备份请先关闭游戏。"));
            }
            let configured = b.database()?.save_profile(profile)?;
            if configured.source_path != source {
                return Err(invalid("备份期间存档配置发生变化。"));
            }
            let root = super::saves::checked_source(b, &configured)?;
            if root.starts_with(&b.data_directory) || b.data_directory.starts_with(&root) {
                return Err(invalid("存档目录与软件数据目录重叠。"));
            }
            let before = files::manifest(&root)?;
            for (name, stamp) in &before {
                let bytes = bounded(&root.join(name))?;
                if stamp.sha256 != hash(&bytes) {
                    return Err(invalid("备份期间存档发生改变。"));
                }
                add(
                    &mut attachments,
                    format!("current-saves/{profile}/{name}"),
                    bytes,
                )?;
            }
            if files::manifest(&root)? != before {
                return Err(invalid("备份期间存档发生改变。"));
            }
            current_save_paths.insert(profile.into(), source.into());
        }
    }
    let credentials = if selected(&chosen, "credentials") {
        credential_values(b)?
    } else {
        BTreeMap::new()
    };
    let manifest = Manifest {
        version: 1,
        schema_version: crate::database::SCHEMA_VERSION,
        app_version: env!("CARGO_PKG_VERSION").into(),
        backup_id: id(),
        created_at: now(),
        reason: reason.into(),
        categories: chosen.clone(),
        files: BTreeMap::new(),
        current_save_paths,
        mode: if chosen.iter().any(|category| {
            [
                "screenshots",
                "save_archives",
                "current_saves",
                "device_config",
                "fonts",
            ]
            .contains(&category.as_str())
        }) {
            BackupMode::FullBackup
        } else {
            BackupMode::LibraryExport
        },
        complete: true,
        missing_items: Vec::new(),
        file_count: 0,
        total_bytes: 0,
    };
    Ok(Package {
        manifest,
        data,
        attachments,
        credentials,
    })
}
pub fn encode(mut pack: Package, _password: Option<&str>) -> Result<Vec<u8>> {
    if selected(&pack.manifest.categories, "credentials") || !pack.credentials.is_empty() {
        return Err(invalid("数据导出不包含登录与 API 凭证。"));
    }
    add(
        &mut pack.attachments,
        "data.json".into(),
        serde_json::to_vec(&pack.data).map_err(io)?,
    )?;
    pack.manifest.files = pack
        .attachments
        .iter()
        .map(|(n, b)| {
            (
                n.clone(),
                saves::types::FileStamp {
                    size_bytes: b.len() as u64,
                    sha256: hash(b),
                },
            )
        })
        .collect();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    zip.start_file("manifest.json", options).map_err(io)?;
    zip.write_all(&serde_json::to_vec(&pack.manifest).map_err(io)?)
        .map_err(io)?;
    for (name, bytes) in pack.attachments {
        zip.start_file(name, options).map_err(io)?;
        zip.write_all(&bytes).map_err(io)?;
    }
    let bytes = zip.finish().map_err(io)?.into_inner();
    Ok(bytes)
}

pub fn decode(bytes: &[u8], password: Option<&str>) -> Result<Package> {
    if bytes.len() as u64 > LIMIT {
        return Err(invalid("备份包大小超限。"));
    }
    let plain = backup_crypto::open(bytes, password.unwrap_or_default())?;
    let mut zip =
        ZipArchive::new(Cursor::new(plain)).map_err(|_| invalid("不是有效的软件备份包。"))?;
    if zip.len() > 20000 {
        return Err(invalid("备份条目过多。"));
    }
    let mut entries = BTreeMap::new();
    let mut total = 0u64;
    let mut seen = std::collections::HashSet::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(io)?;
        let name = f.name().to_owned();
        if f.is_dir()
            || f.is_symlink()
            || !files::valid_name(&name)
            || !seen.insert(name.to_lowercase())
            || f.size() > LIMIT
            || total.saturating_add(f.size()) > LIMIT
        {
            return Err(invalid("备份包含不安全或过大的条目。"));
        }
        let expected = f.size();
        let mut value = Vec::new();
        f.by_ref()
            .take(expected + 1)
            .read_to_end(&mut value)
            .map_err(io)?;
        if value.len() as u64 != expected {
            return Err(invalid("备份条目大小不匹配。"));
        }
        total += expected;
        entries.insert(name, value);
    }
    let manifest: Manifest = serde_json::from_slice(
        &entries
            .remove("manifest.json")
            .ok_or_else(|| invalid("缺少备份清单。"))?,
    )
    .map_err(|_| invalid("备份清单无效。"))?;
    if manifest.version != 1
        || !(1..=crate::database::SCHEMA_VERSION).contains(&manifest.schema_version)
        || uuid::Uuid::parse_str(&manifest.backup_id).is_err()
        || chrono::DateTime::parse_from_rfc3339(&manifest.created_at).is_err()
    {
        return Err(invalid("备份版本或标识不兼容。"));
    }
    categories(&manifest.categories)?;
    if selected(&manifest.categories, "credentials") && !backup_crypto::encrypted(bytes) {
        return Err(invalid("含凭据的包必须加密。"));
    }
    if entries.len() != manifest.files.len() {
        return Err(invalid("备份附件清单不一致。"));
    }
    for (name, stamp) in &manifest.files {
        if !entries
            .get(name)
            .is_some_and(|b| b.len() as u64 == stamp.size_bytes && hash(b) == stamp.sha256)
        {
            return Err(invalid("备份完整性校验失败。"));
        }
        let allowed = name == "data.json"
            || name == "credentials.json" && selected(&manifest.categories, "credentials")
            || name.starts_with("covers/") && selected(&manifest.categories, "covers")
            || name
                .strip_prefix("fonts/")
                .is_some_and(super::fonts::valid_filename)
                && selected(&manifest.categories, "fonts")
            || name.starts_with("backup-screenshots/")
                && selected(&manifest.categories, "screenshots")
            || name.starts_with("save-backups/") && selected(&manifest.categories, "save_archives")
            || name.starts_with("current-saves/")
                && selected(&manifest.categories, "current_saves");
        if !allowed {
            return Err(invalid("附件超出所选类别。"));
        }
    }
    let data: Data = serde_json::from_slice(
        &entries
            .remove("data.json")
            .ok_or_else(|| invalid("缺少备份数据。"))?,
    )
    .map_err(|_| invalid("备份记录无效。"))?;
    let credentials: BTreeMap<String, Option<String>> = entries
        .remove("credentials.json")
        .map(|b| serde_json::from_slice(&b))
        .transpose()
        .map_err(|_| invalid("凭据数据无效。"))?
        .unwrap_or_default();
    if selected(&manifest.categories, "credentials")
        && (credentials.len() != SERVICES.len()
            || SERVICES.iter().any(|s| !credentials.contains_key(*s)))
    {
        return Err(invalid("凭证类别清单不完整。"));
    }
    validate_package_references(&manifest, &data, &entries)?;
    let mut check = Database::in_memory()?;
    check.restore_application_data(&data, &manifest.categories)?;
    Ok(Package {
        manifest,
        data,
        attachments: entries,
        credentials,
    })
}
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or_else(|| invalid("目标路径无效。"))?;
    files::ancestors(parent)?;
    let tmp = parent.join(format!(".{}.partial", id()));
    let result: Result<()> = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(io)?;
        file.write_all(bytes).map_err(io)?;
        file.sync_all().map_err(io)?;
        if path.exists() {
            return Err(invalid("目标文件已经存在，未覆盖。"));
        }
        fs::rename(&tmp, path).map_err(io)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
fn copy_file_checked(
    source: &Path,
    destination: &Path,
    expected_size: u64,
    expected_sha256: &str,
) -> Result<()> {
    files::ancestors(source)?;
    let parent = destination
        .parent()
        .ok_or_else(|| invalid("恢复包目标路径无效。"))?;
    files::ancestors(parent)?;
    let temporary = parent.join(format!(".{}.partial", id()));
    let result = (|| {
        let mut input = fs::File::open(source).map_err(io)?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(io)?;
        let stamp = {
            use std::io::Read;
            let mut hash = Sha256::new();
            let mut size = 0u64;
            let mut buffer = [0u8; 64 * 1024];
            loop {
                let read = input.read(&mut buffer).map_err(io)?;
                if read == 0 {
                    break;
                }
                size = size
                    .checked_add(read as u64)
                    .ok_or_else(|| invalid("备份包大小溢出。"))?;
                if size > expected_size {
                    return Err(invalid("备份包在确认后已改变。"));
                }
                output.write_all(&buffer[..read]).map_err(io)?;
                hash.update(&buffer[..read]);
            }
            saves::types::FileStamp {
                size_bytes: size,
                sha256: format!("{:x}", hash.finalize()),
            }
        };
        output.sync_all().map_err(io)?;
        if stamp.size_bytes != expected_size || stamp.sha256 != expected_sha256 {
            return Err(invalid("备份包在确认后已改变。"));
        }
        if destination.exists() {
            return Err(invalid("恢复临时包目标已被占用。"));
        }
        fs::rename(&temporary, destination).map_err(io)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}
pub fn create(b: &Backend, mut q: CreateRequest) -> Result<Backup> {
    q.categories = q.mode.categories();
    q.password = None;
    create_with(b, q, "manual")
}
fn disk_policy(b: &Backend) -> Result<streaming::DiskBackupPolicy> {
    let config: Config = b.database()?.setting(KEY)?.unwrap_or_default();
    if !(3..=256).contains(&config.max_archive_gib) {
        return Err(invalid("完整备份大小上限需要设置为 3～256 GiB。"));
    }
    disk_policy_gib(config.max_archive_gib)
}
fn disk_policy_gib(max_archive_gib: u64) -> Result<streaming::DiskBackupPolicy> {
    const GIB: u64 = 1024 * 1024 * 1024;
    const MAX_JSON_BYTES: u64 = 128 * 1024 * 1024;
    if !(3..=256).contains(&max_archive_gib) {
        return Err(invalid("完整备份大小上限需要设置为 3～256 GiB。"));
    }
    let max_bytes = max_archive_gib
        .checked_mul(GIB)
        .ok_or_else(|| invalid("完整备份大小上限超出范围。"))?;
    Ok(streaming::DiskBackupPolicy::new(
        super::backup_archive::Limits::new(100_000, max_bytes, max_bytes),
        max_bytes,
        MAX_JSON_BYTES,
    ))
}
pub(crate) fn webdav_max_archive_bytes(b: &Backend) -> Result<u64> {
    Ok(disk_policy(b)?.max_archive_bytes)
}
pub(crate) fn webdav_preflight_downloaded(
    b: &Backend,
    archive_path: &Path,
    password: Option<&str>,
) -> Result<Backup> {
    let policy = disk_policy(b)?;
    let (format, _) = package_format_and_manifest(archive_path, policy.max_json_bytes)?;
    let stamp = package_digest(archive_path, format, policy)?;
    match format {
        PackageFormat::Disk => {
            let downloaded = streaming::preflight_downloaded_disk(b, archive_path, policy)?;
            let mut backup = downloaded.backup;
            backup.path = path_text(archive_path)?;
            Ok(backup)
        }
        PackageFormat::Legacy => {
            let bytes = bounded(archive_path)?;
            let pack = decode(&bytes, password)?;
            Ok(Backup {
                backup_id: pack.manifest.backup_id,
                path: path_text(archive_path)?,
                created_at: pack.manifest.created_at,
                reason: "cloud_download".into(),
                size_bytes: stamp.size_bytes,
                sha256: stamp.sha256,
                categories: pack.manifest.categories,
                encrypted: backup_crypto::encrypted(&bytes),
                mode: pack.manifest.mode,
                file_count: pack.manifest.file_count,
                total_bytes: pack.manifest.total_bytes,
            })
        }
    }
}
fn create_with(b: &Backend, q: CreateRequest, reason: &str) -> Result<Backup> {
    {
        let mut m = b.backups.lock().map_err(|_| invalid("备份服务不可用。"))?;
        if m.state.running {
            return Err(invalid("已有备份或云任务正在进行。"));
        }
        m.state.running = true;
        m.state.phase = "packing".into();
        m.state.message = "正在导出游戏库与附件".into();
    }
    let result: Result<Backup> = (|| {
        if q.mode == BackupMode::FullBackup {
            super::asset_registry::verify_legacy_assets(b)?;
            let info = streaming::create_disk(b, q, reason, disk_policy(b)?)?;
            let mut history: Vec<Backup> =
                b.database()?.setting("backup.history")?.unwrap_or_default();
            history.insert(0, info.clone());
            history.truncate(10000);
            b.database()?.put_setting("backup.history", &history)?;
            return Ok(info);
        }
        let dir = if q.directory.is_empty() {
            let c: Config = b.database()?.setting(KEY)?.unwrap_or_default();
            if reason == "manual" {
                default_directory(b, &c)?
            } else {
                automatic_directory(b, &c)?
            }
        } else {
            absolute_directory(&q.directory)?
        };
        if selected(&q.categories, "credentials") || q.password.is_some() {
            return Err(invalid("数据导出不支持凭证或密码加密。"));
        }
        super::asset_registry::verify_legacy_assets(b)?;
        let pack = capture(b, q.categories.clone(), reason)?;
        let mut manifest = pack.manifest.clone();
        manifest.mode = q.mode;
        manifest.file_count = pack.attachments.len() as u64;
        manifest.total_bytes = pack
            .attachments
            .values()
            .map(|bytes| bytes.len() as u64)
            .sum();
        let bytes = encode(pack, q.password.as_deref())?;
        decode(&bytes, q.password.as_deref())?;
        let path = dir.join(format!("GalgameManager-{}.gmbak", manifest.backup_id));
        atomic_write(&path, &bytes)?;
        let info = Backup {
            backup_id: manifest.backup_id,
            path: path_text(&path)?,
            created_at: manifest.created_at,
            reason: reason.into(),
            size_bytes: bytes.len() as u64,
            sha256: hash(&bytes),
            categories: manifest.categories,
            encrypted: backup_crypto::encrypted(&bytes),
            mode: manifest.mode,
            file_count: manifest.file_count,
            total_bytes: manifest.total_bytes,
        };
        let mut history: Vec<Backup> = b.database()?.setting("backup.history")?.unwrap_or_default();
        history.insert(0, info.clone());
        history.truncate(10000);
        b.database()?.put_setting("backup.history", &history)?;
        Ok(info)
    })();
    if let Ok(mut m) = b.backups.lock() {
        m.state.running = false;
        m.state.phase = "idle".into();
        match &result {
            Ok(v) => {
                m.state.last_backup = Some(v.clone());
                m.state.message = "本地备份已完成".into();
            }
            Err(e) => m.state.message = e.1.into(),
        }
    }
    if let Ok(info) = &result {
        let config: Config = b.database()?.setting(KEY)?.unwrap_or_default();
        if reason != "manual"
            && (config.upload_local || config.automatic_destination == AutomaticDestination::Webdav)
        {
            let _ = super::webdav::upload(
                b,
                super::webdav::LocalRequest {
                    backup_id: info.backup_id.clone(),
                },
            );
        }
        if reason != "manual" {
            if let Err(error) = prune(b, &config) {
                if let Ok(mut manager) = b.backups.lock() {
                    manager.state.message = format!("本地备份已完成，旧包清理失败：{}", error.1);
                }
            }
        }
    }
    result
}
pub fn list(b: &Backend) -> Result<Vec<Backup>> {
    let manager = b.backups.lock().map_err(|_| invalid("备份服务不可用。"))?;
    let mut history: Vec<Backup> = b.database()?.setting("backup.history")?.unwrap_or_default();
    if !manager.state.running {
        let config: Config = b.database()?.setting(KEY)?.unwrap_or_default();
        let policy = disk_policy(b)?;
        let mut directories = std::collections::BTreeSet::new();
        directories.insert(managed_directory(b)?);
        if let Ok(path) = default_directory(b, &config) {
            directories.insert(path);
        }
        if let Ok(path) = automatic_directory(b, &config) {
            directories.insert(path);
        }
        if let Some(root) = b.cloud_save_root()? {
            directories.insert(PathBuf::from(root).join("Backup"));
        }
        let mut added = false;
        for directory in directories {
            let Ok(entries) = fs::read_dir(directory) else {
                continue;
            };
            for entry in entries.take(1000).flatten() {
                let path = entry.path();
                if path.extension().and_then(|v| v.to_str()) != Some("gmbak")
                    || history.iter().any(|v| Path::new(&v.path) == path)
                {
                    continue;
                }
                let Ok((format, probed_manifest)) =
                    package_format_and_manifest(&path, policy.max_json_bytes)
                else {
                    continue;
                };
                let Ok(stamp) = package_digest(&path, format, policy) else {
                    continue;
                };
                let manifest = match format {
                    PackageFormat::Disk => probed_manifest,
                    PackageFormat::Legacy => bounded(&path)
                        .and_then(|bytes| decode(&bytes, None))
                        .ok()
                        .map(|pack| pack.manifest),
                };
                let Some(manifest) = manifest else {
                    continue;
                };
                if path.file_name().and_then(|v| v.to_str())
                    != Some(format!("GalgameManager-{}.gmbak", manifest.backup_id).as_str())
                {
                    continue;
                }
                history.push(Backup {
                    backup_id: manifest.backup_id,
                    path: path_text(&path)?,
                    created_at: manifest.created_at,
                    reason: manifest.reason,
                    size_bytes: stamp.size_bytes,
                    sha256: stamp.sha256,
                    categories: manifest.categories,
                    encrypted: false,
                    mode: manifest.mode,
                    file_count: manifest.file_count,
                    total_bytes: manifest.total_bytes,
                });
                added = true;
            }
        }
        if added {
            history.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            history.truncate(10000);
            b.database()?.put_setting("backup.history", &history)?;
        }
    }
    Ok(history
        .into_iter()
        .filter(|v| Path::new(&v.path).is_file())
        .collect())
}
pub fn delete(b: &Backend, q: DeleteRequest) -> Result<DeleteResult> {
    if !q.confirmed {
        return Err(invalid("删除备份需要确认。"));
    }
    // Keep history changes and file moves exclusive with create/upload/download/prune.
    let mut manager = b.backups.lock().map_err(|_| invalid("备份服务不可用。"))?;
    if manager.state.running {
        return Err(invalid("已有备份或云任务正在进行，请完成后再删除。"));
    }
    if pending_restore(b)?.is_some() || recovery_journal(b)?.is_some() {
        return Err(invalid("恢复任务尚未完成，请先取消待恢复或完成恢复。"));
    }
    let mut history: Vec<Backup> = b.database()?.setting("backup.history")?.unwrap_or_default();
    let index = history
        .iter()
        .position(|v| v.backup_id == q.backup_id && v.path == q.path)
        .ok_or_else(missing)?;
    let item = &history[index];
    let sha256 = item.sha256.clone();
    let path = Path::new(&item.path);
    if !path.is_absolute()
        || uuid::Uuid::parse_str(&item.backup_id).is_err()
        || path.file_name().and_then(|v| v.to_str())
            != Some(format!("GalgameManager-{}.gmbak", item.backup_id).as_str())
    {
        return Err(invalid("备份路径与登记记录不匹配，未删除。"));
    }
    files::ancestors(path)?;
    if !fs::metadata(path).map_err(io)?.is_file() {
        return Err(invalid("备份路径不是普通文件，未删除。"));
    }
    let policy = disk_policy(b)?;
    let (format, _) = package_format_and_manifest(path, policy.max_json_bytes)?;
    let stamp = package_digest(path, format, policy)?;
    if stamp.sha256 != item.sha256 {
        return Err(invalid("备份文件已改变，未删除，请检查原文件。"));
    }
    // Same-volume rename preserves encrypted bytes and needs no password or extra copy.
    let trash_root = path
        .parent()
        .ok_or_else(|| invalid("备份路径无效。"))?
        .join(".trash");
    fs::create_dir_all(&trash_root).map_err(io)?;
    files::ancestors(&trash_root)?;
    let trash_dir = trash_root.join(id());
    fs::create_dir(&trash_dir).map_err(io)?;
    let trash = trash_dir.join(path.file_name().ok_or_else(|| invalid("备份名称无效。"))?);
    let trash_path = path_text(&trash)?;
    let database = b.database()?;
    fs::rename(path, &trash).map_err(io)?;
    let original = item.path.clone();
    history.remove(index);
    if let Err(error) = database.put_setting("backup.history", &history) {
        if fs::rename(&trash, &original).is_err() {
            return Err(invalid(
                "备份列表更新失败，文件保留在原备份目录的 .trash 中。",
            ));
        }
        return Err(error);
    }
    if manager
        .state
        .last_backup
        .as_ref()
        .is_some_and(|v| v.path == original)
    {
        manager.state.last_backup = history
            .iter()
            .find(|v| Path::new(&v.path).is_file())
            .cloned();
    }
    manager.previews.retain(|_, v| v.sha256 != sha256);
    manager.state.message = "本地备份已移入回收目录，云端备份保留".into();
    Ok(DeleteResult { trash_path })
}
pub fn status(b: &Backend) -> Result<Status> {
    let mut state = b
        .backups
        .lock()
        .map_err(|_| invalid("备份服务不可用。"))?
        .state
        .clone();
    state.pending_restore = pending_restore(b)?.is_some();
    if state.message.is_empty() {
        state.message = b
            .database()?
            .setting::<String>("backup.restore.result")?
            .unwrap_or_default();
    }
    Ok(state)
}
fn prune(b: &Backend, c: &Config) -> Result<()> {
    let manager = b.backups.lock().map_err(|_| invalid("备份服务不可用。"))?;
    if manager.state.running {
        return Ok(());
    }
    let mut history: Vec<Backup> = b.database()?.setting("backup.history")?.unwrap_or_default();
    let mut count = 0;
    let mut removed = std::collections::HashSet::new();
    let policy = disk_policy(b)?;
    for item in &history {
        if !["startup", "game_exit", "interval"].contains(&item.reason.as_str()) {
            continue;
        }
        let directory = automatic_directory(b, c)?;
        if Path::new(&item.path).parent() != Some(directory.as_path()) {
            continue;
        }
        if (c.upload_local || c.automatic_destination == AutomaticDestination::Webdav)
            && b.database()?
                .setting::<String>(&format!("backup.uploaded.{}", item.backup_id))?
                .is_none()
        {
            continue;
        }
        count += 1;
        if count <= c.retention {
            continue;
        }
        let path = Path::new(&item.path);
        if path.file_name().and_then(|s| s.to_str())
            != Some(format!("GalgameManager-{}.gmbak", item.backup_id).as_str())
        {
            continue;
        }
        if let Ok((format, _)) = package_format_and_manifest(path, policy.max_json_bytes) {
            if package_digest(path, format, policy).is_ok_and(|stamp| stamp.sha256 == item.sha256) {
                fs::remove_file(path).map_err(io)?;
                removed.insert(item.backup_id.clone());
            }
        }
    }
    history.retain(|v| !removed.contains(&v.backup_id));
    b.database()?.put_setting("backup.history", &history)
}
pub fn preview(b: &Backend, q: PreviewRequest) -> Result<RestorePreview> {
    if !Path::new(&q.path).is_absolute() {
        return Err(invalid("请选择绝对备份路径。"));
    }
    let path = Path::new(&q.path);
    let policy = disk_policy(b)?;
    let (format, probed_manifest) = package_format_and_manifest(path, policy.max_json_bytes)?;
    let package_stamp = package_digest(path, format, policy)?;
    let (package, manifest, data, attachment_count, size_bytes) = match format {
        PackageFormat::Disk => {
            let prepared = streaming::preflight_disk(b, path, policy)?;
            let preview_manifest = prepared.manifest.clone();
            let preview_data = prepared.data.clone();
            (
                PreviewPackage::Disk(Box::new(prepared)),
                preview_manifest,
                preview_data,
                0,
                package_stamp.size_bytes,
            )
        }
        PackageFormat::Legacy => {
            let bytes = bounded(path)?;
            let pack = decode(&bytes, q.password.as_deref())?;
            let attachment_count = pack.attachments.len();
            (
                PreviewPackage::Legacy(bytes),
                pack.manifest,
                pack.data,
                attachment_count,
                package_stamp.size_bytes,
            )
        }
    };
    if let Some(probed) = probed_manifest {
        if probed.backup_id != manifest.backup_id {
            return Err(invalid("备份清单在读取期间发生变化。"));
        }
    }
    let attachment_count = if attachment_count == 0 && matches!(&package, PreviewPackage::Disk(_)) {
        manifest.files.len().saturating_sub(1)
    } else {
        attachment_count
    };
    let preview = RestorePreview {
        preview_id: id(),
        confirmation_token: id(),
        created_at: manifest.created_at,
        categories: manifest.categories,
        game_count: data.tables.get("games").map_or(0, Vec::len),
        attachment_count,
        size_bytes,
        save_paths: manifest.current_save_paths,
        mode: manifest.mode,
        complete: manifest.complete,
        missing_items: manifest.missing_items,
        file_count: manifest.file_count,
        total_bytes: manifest.total_bytes,
    };
    let mut m = b.backups.lock().map_err(|_| invalid("备份服务不可用。"))?;
    m.previews.retain(|_, v| v.expires > Instant::now());
    if m.previews.len() > 8 {
        return Err(invalid("恢复预览过多。"));
    }
    m.previews.insert(
        preview.preview_id.clone(),
        PreviewState {
            preview: preview.clone(),
            sha256: package_stamp.sha256,
            package,
            source: path.to_owned(),
            password: q.password.unwrap_or_default(),
            expires: Instant::now() + Duration::from_secs(600),
        },
    );
    Ok(preview)
}
fn validate_save_target(b: &Backend, root: &Path, _data: &Data) -> Result<()> {
    if root.starts_with(&b.data_directory) || b.data_directory.starts_with(root) {
        return Err(invalid("存档恢复目录不能与软件数据目录重叠。"));
    }
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    if b.database()?.installation_paths()?.iter().any(|raw| {
        let path = Path::new(raw);
        path.canonicalize()
            .unwrap_or_else(|_| path.to_path_buf())
            .starts_with(&root)
    }) {
        return Err(invalid("不能把整个游戏安装目录作为存档恢复目标。"));
    }
    Ok(())
}
pub fn confirm(b: &Backend, q: ConfirmRequest) -> Result<bool> {
    categories(&q.categories)?;
    if !q.confirmed {
        return Err(invalid("恢复需要确认。"));
    }
    let mut gate = b.backups.lock().map_err(|_| invalid("备份服务不可用。"))?;
    b.database()?.ensure_recovery_idle_except(None)?;
    let state = gate
        .previews
        .remove(&q.preview_id)
        .ok_or_else(|| invalid("恢复预览已失效。"))?;
    if state.expires < Instant::now()
        || state.preview.confirmation_token != q.confirmation_token
        || q.categories
            .iter()
            .any(|c| !state.preview.categories.contains(c))
    {
        return Err(invalid("恢复确认与预览不匹配。"));
    }
    let data = match &state.package {
        PreviewPackage::Legacy(bytes) => decode(bytes, Some(&state.password))?.data,
        PreviewPackage::Disk(prepared) => prepared.data.clone(),
    };
    let mut current_manifests = BTreeMap::new();
    let mut destinations = BTreeMap::new();
    if selected(&q.categories, "current_saves") {
        for profile in state.preview.save_paths.keys() {
            let raw = q
                .save_destinations
                .get(profile)
                .ok_or_else(|| invalid("请为每个实际存档确认恢复目录。"))?;
            let linked = b.cloud_save_status(profile).ok().and_then(|s| s.binding);
            let root = if let Some(link) = linked {
                if raw != &link.source && raw != &link.target {
                    return Err(invalid(
                        "已连接同步盘的存档需先解除连接，才能更改恢复位置。",
                    ));
                }
                let configured = b.database()?.save_profile(profile)?;
                super::saves::checked_source(b, &configured)?
            } else {
                files::directory(raw)?
            };
            validate_save_target(b, &root, &data)?;
            current_manifests.insert(profile.clone(), files::manifest(&root)?);
            destinations.insert(profile.clone(), path_text(&root)?);
        }
        let values = destinations.values().map(Path::new).collect::<Vec<_>>();
        if values.iter().enumerate().any(|(i, a)| {
            values
                .iter()
                .enumerate()
                .any(|(j, b)| i != j && (a.starts_with(b) || b.starts_with(a)))
        }) {
            return Err(invalid("实际存档恢复目录不能相互重叠。"));
        }
    }
    let dir = b.data_directory.join("application-restores");
    fs::create_dir_all(&dir).map_err(io)?;
    files::ancestors(&dir)?;
    let name = format!("{}.gmbak", id());
    let staged = dir.join(&name);
    match &state.package {
        PreviewPackage::Legacy(bytes) => atomic_write(&staged, bytes)?,
        PreviewPackage::Disk(_) => copy_file_checked(
            &state.source,
            &staged,
            state.preview.size_bytes,
            &state.sha256,
        )?,
    }
    if matches!(&state.package, PreviewPackage::Legacy(_)) && legacy_package_is_encrypted(&staged)?
    {
        NativeVault::new(b, "dev.galgame.manager.restore.password")?.write(&state.password)?;
    }
    let pending = Pending {
        file: name,
        sha256: state.sha256,
        categories: q.categories,
        save_destinations: destinations,
        current_manifests,
        max_archive_gib: Some(disk_policy(b)?.max_archive_bytes / (1024 * 1024 * 1024)),
    };
    b.database()?.ensure_recovery_idle_except(None)?;
    write_restore_state(b, PENDING_FILE, &pending)?;
    Ok(true)
}
pub fn cancel_restore(b: &Backend) -> Result<bool> {
    let pending = pending_restore(b)?;
    remove_restore_state(b, PENDING_FILE)?;
    remove_restore_state(b, JOURNAL_COMMITTED_FILE)?;
    b.database()?.delete_setting(PENDING)?;
    if let Some(pending) = pending {
        if !pending.file.contains(['/', '\\']) {
            let _ = fs::remove_file(restore_directory(b)?.join(pending.file));
        }
    }
    let _ = NativeVault::new(b, "dev.galgame.manager.restore.password")?.delete();
    Ok(true)
}
fn legacy_attachment_category(name: &str, chosen: &[String]) -> Option<&'static str> {
    let category = if name.starts_with("assets/") {
        "assets"
    } else if name.starts_with("fonts/") {
        "fonts"
    } else if name.starts_with("covers/") {
        "covers"
    } else if name.starts_with("backup-screenshots/") {
        "screenshots"
    } else if name.starts_with("save-backups/") {
        "save_archives"
    } else {
        return None;
    };
    selected(chosen, category).then_some(category)
}
fn legacy_new_attachment_plan(
    backend: &Backend,
    pack: &Package,
    chosen: &[String],
) -> Result<Vec<JournalAttachment>> {
    let mut planned = Vec::new();
    for (name, bytes) in &pack.attachments {
        if name.starts_with("current-saves/")
            || legacy_attachment_category(name, chosen).is_none()
            || backend.data_directory.join(name).exists()
        {
            continue;
        }
        planned.push(JournalAttachment {
            relative: name.clone(),
            size_bytes: bytes.len() as u64,
            sha256: hash(bytes),
        });
    }
    Ok(planned)
}
fn restore_assets(b: &Backend, pack: &mut Package, chosen: &[String]) -> Result<()> {
    if !selected(chosen, "covers") {
        strip_custom_artwork(&mut pack.data)?;
    }
    for (name, bytes) in &pack.attachments {
        if name.starts_with("current-saves/") {
            continue;
        }
        let Some(category) = legacy_attachment_category(name, chosen) else {
            continue;
        };
        if category == "fonts" {
            let filename = name
                .strip_prefix("fonts/")
                .ok_or_else(|| invalid("字体附件路径无效。"))?;
            if !super::fonts::valid_filename(filename)
                || bytes.len() as u64 > super::fonts::LIMIT
                || filename.split('.').next() != Some(hash(bytes).as_str())
                || ttf_parser::Face::parse(bytes, 0).is_err()
            {
                return Err(invalid("字体附件无效或完整性校验失败。"));
            }
        }
        if category == "covers" || category == "screenshots" {
            let filename = Path::new(name)
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or_else(|| invalid("图片文件名无效。"))?;
            if filename != hash(bytes) || bytes.len() > 64 * 1024 * 1024 {
                return Err(invalid("图片哈希或大小无效。"));
            }
            image::load_from_memory(bytes).map_err(|_| invalid("图片内容无效。"))?;
        }
        let path = b.data_directory.join(name);
        fs::create_dir_all(path.parent().unwrap()).map_err(io)?;
        files::ancestors(path.parent().unwrap())?;
        if path.exists() {
            if bounded(&path)? != *bytes {
                return Err(invalid("已有附件与备份不同，未覆盖。"));
            }
        } else {
            atomic_write(&path, bytes)?;
        }
    }
    if selected(chosen, "screenshots") {
        for row in pack
            .data
            .tables
            .get_mut("screenshots")
            .into_iter()
            .flatten()
        {
            let relative = row["absolute_path"]
                .as_str()
                .ok_or_else(|| invalid("截图路径无效。"))?;
            if !relative.starts_with("backup-screenshots/")
                || !pack.attachments.contains_key(relative)
            {
                return Err(invalid("截图附件缺失。"));
            }
            let path = b.data_directory.join(relative);
            let absolute = path_text(&path)?;
            let thumbnail = super::thumbnails::generate(&b.data_directory, &path)?;
            row.insert("absolute_path".into(), serde_json::Value::String(absolute));
            row.insert(
                "thumbnail_path".into(),
                serde_json::Value::String(thumbnail),
            );
        }
    }
    if selected(chosen, "save_archives") {
        for row in pack
            .data
            .tables
            .get_mut("save_snapshots")
            .into_iter()
            .flatten()
        {
            let profile = row["profile_id"]
                .as_str()
                .ok_or_else(|| invalid("存档归属无效。"))?;
            let snapshot = row["id"]
                .as_str()
                .ok_or_else(|| invalid("存档标识无效。"))?;
            uuid::Uuid::parse_str(profile)
                .and_then(|_| uuid::Uuid::parse_str(snapshot))
                .map_err(|_| invalid("存档标识不是合法 UUID。"))?;
            let relative = format!("save-backups/{profile}/{snapshot}.zip");
            if !pack.attachments.contains_key(&relative) {
                return Err(invalid("存档快照附件缺失。"));
            }
            row.insert(
                "archive_path".into(),
                serde_json::Value::String(path_text(&b.data_directory.join(relative))?),
            );
        }
    }
    Ok(())
}
fn journal_path(b: &Backend, name: &str) -> Result<PathBuf> {
    if !name.starts_with("safety-") || !name.ends_with(".sqlite3") || name.contains(['/', '\\']) {
        return Err(invalid("恢复安全快照路径无效。"));
    }
    Ok(b.data_directory.join("application-restores").join(name))
}
fn rollback(b: &Backend, j: &Journal) -> Result<()> {
    for swap in j.swaps.iter().rev() {
        let target = Path::new(&swap.target);
        let original = Path::new(&swap.original);
        let stage = Path::new(&swap.stage);
        let parent = target.parent().ok_or_else(|| invalid("恢复目录无效。"))?;
        if original.parent() != Some(parent)
            || stage.parent() != Some(parent)
            || !original
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(".gm-original-"))
            || !stage
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(".gm-restore-"))
        {
            return Err(invalid("恢复日志目录边界无效。"));
        }
        if original.exists() {
            files::ancestors(original)?;
            if target.exists() {
                files::ancestors(target)?;
                fs::remove_dir_all(target).map_err(io)?;
            }
            fs::rename(original, target).map_err(io)?;
        }
        if stage.exists() {
            files::ancestors(stage)?;
            fs::remove_dir_all(stage).map_err(io)?;
        }
    }
    let path = journal_path(b, &j.safety_file)?;
    let db = Database::verified_snapshot(&path)?;
    b.database()?.restore_verified_snapshot(&db)?;
    for attachment in &j.attachments {
        if !files::valid_name(&attachment.relative) {
            return Err(invalid("恢复回滚附件路径无效。"));
        }
        let referenced = b
            .database()?
            .application_backup_asset_is_referenced(&attachment.sha256)?;
        if referenced {
            continue;
        }
        let path = b.data_directory.join(&attachment.relative);
        if path.exists() {
            files::plain(&path)?;
            if fs::metadata(&path).map_err(io)?.len() == attachment.size_bytes
                && files::digest(&path, attachment.size_bytes)?.sha256 == attachment.sha256
            {
                fs::remove_file(path).map_err(io)?;
            }
        }
    }
    if j.credentials {
        if let Some(old) = NativeVault::new(b, "dev.galgame.manager.restore.credentials")?.read()? {
            let old = serde_json::from_str(&old).map_err(|_| invalid("凭据回滚状态无效。"))?;
            write_credentials(b, &old)?;
        }
    }
    remove_restore_state(b, JOURNAL_FILE)?;
    remove_restore_state(b, JOURNAL_COMMITTED_FILE)?;
    b.database()?.delete_setting(JOURNAL)?;
    Ok(())
}
pub fn recover(b: &Backend) -> Result<()> {
    let existing = recovery_journal(b)?;
    if let Some(journal) = existing {
        if !journal_is_committed(b, &journal)? {
            let interrupted_pending = pending_restore(b).ok().flatten();
            rollback(b, &journal)?;
            remove_restore_state(b, PENDING_FILE)?;
            b.database()?.delete_setting(PENDING)?;
            if let Some(pending) = interrupted_pending {
                if !pending.file.contains(['/', '\\']) {
                    let _ = fs::remove_file(restore_directory(b)?.join(pending.file));
                }
            }
            b.database()?.put_setting(
                "backup.restore.result",
                &"中断的恢复已回滚，待恢复任务已取消。",
            )?;
        } else {
            cleanup_swaps(&journal)?;
            remove_restore_state(b, JOURNAL_FILE)?;
            remove_restore_state(b, JOURNAL_COMMITTED_FILE)?;
            b.database()?.delete_setting(JOURNAL)?;
            b.database()?.delete_setting(PENDING)?;
            remove_restore_state(b, PENDING_FILE)?;
        }
    }
    let pending = pending_restore(b)?;
    let Some(pending) = pending else {
        return Ok(());
    };
    let outcome = (|| -> Result<()> {
        if pending.file.contains(['/', '\\'])
            || !pending.file.ends_with(".gmbak")
            || uuid::Uuid::parse_str(pending.file.trim_end_matches(".gmbak")).is_err()
        {
            return Err(invalid("待恢复包标识无效。"));
        }
        let archive_path = b
            .data_directory
            .join("application-restores")
            .join(&pending.file);
        let max_archive_gib = match pending.max_archive_gib {
            Some(value) => value,
            None => {
                b.database()?
                    .setting::<Config>(KEY)?
                    .unwrap_or_default()
                    .max_archive_gib
            }
        };
        let policy = disk_policy_gib(max_archive_gib)?;
        let (format, probed_manifest) =
            package_format_and_manifest(&archive_path, policy.max_json_bytes)?;
        let stamp = package_digest(&archive_path, format, policy)?;
        if stamp.sha256 != pending.sha256 {
            return Err(invalid("待恢复包已改变。"));
        }
        let mut disk = match format {
            PackageFormat::Disk => Some(streaming::preflight_disk(b, &archive_path, policy)?),
            PackageFormat::Legacy => None,
        };
        if let (Some(probed), Some(prepared)) = (&probed_manifest, &disk) {
            if probed.backup_id != prepared.manifest.backup_id {
                return Err(invalid("备份清单在恢复期间发生变化。"));
            }
        }
        let mut pack = if disk.is_none() {
            let bytes = bounded(&archive_path)?;
            let password = if backup_crypto::encrypted(&bytes) {
                NativeVault::new(b, "dev.galgame.manager.restore.password")?
                    .read()?
                    .ok_or_else(|| invalid("无法读取恢复密码。"))?
            } else {
                String::new()
            };
            Some(decode(&bytes, Some(&password))?)
        } else {
            None
        };
        let safety_file = format!("safety-{}.sqlite3", id());
        b.database()?.snapshot_to(&journal_path(b, &safety_file)?)?;
        let attachments = if let Some(prepared) = disk.as_ref() {
            streaming::new_attachment_plan(b, prepared, &pending.categories)?
                .into_iter()
                .map(|(relative, size_bytes, sha256)| JournalAttachment {
                    relative,
                    size_bytes,
                    sha256,
                })
                .collect()
        } else if let Some(pack) = pack.as_ref() {
            legacy_new_attachment_plan(b, pack, &pending.categories)?
        } else {
            return Err(invalid("恢复包状态无效。"));
        };
        let mut journal = Journal {
            committed: false,
            credentials: selected(&pending.categories, "credentials"),
            swaps: Vec::new(),
            safety_file,
            attachments,
        };
        if selected(&pending.categories, "credentials") {
            let old = credential_values(b)?;
            NativeVault::new(b, "dev.galgame.manager.restore.credentials")?
                .write(&serde_json::to_string(&old).map_err(io)?)?;
        }
        let apply = (|| -> Result<()> {
            if selected(&pending.categories, "current_saves") {
                for (profile, destination) in &pending.save_destinations {
                    let root = files::directory(destination)?;
                    validate_save_target(
                        b,
                        &root,
                        disk.as_ref()
                            .map(|pack| &pack.data)
                            .or_else(|| pack.as_ref().map(|pack| &pack.data))
                            .ok_or_else(|| invalid("恢复包状态无效。"))?,
                    )?;
                    let expected = pending
                        .current_manifests
                        .get(profile)
                        .ok_or_else(|| invalid("缺少存档确认状态。"))?;
                    if files::manifest(&root)? != *expected {
                        return Err(invalid("确认后实际存档发生变化，恢复已停止。"));
                    }
                    let parent = root.parent().ok_or_else(|| invalid("存档目标无效。"))?;
                    let transaction = id();
                    let stage = parent.join(format!(".gm-restore-{transaction}"));
                    let original = parent.join(format!(".gm-original-{transaction}"));
                    fs::create_dir(&stage).map_err(io)?;
                    let safety = b
                        .data_directory
                        .join("application-restores")
                        .join(format!("save-safety-{transaction}.zip"));
                    files::write_archive(&root, &safety, expected)?;
                    if let Some(prepared) = &disk {
                        streaming::stage_current_save(prepared, profile, &stage)?;
                    } else if let Some(pack) = &pack {
                        let prefix = format!("current-saves/{profile}/");
                        for (name, bytes) in &pack.attachments {
                            if let Some(relative) = name.strip_prefix(&prefix) {
                                if !files::valid_name(relative) {
                                    return Err(invalid("存档相对路径无效。"));
                                }
                                let path = stage.join(relative);
                                fs::create_dir_all(path.parent().unwrap()).map_err(io)?;
                                files::ancestors(path.parent().unwrap())?;
                                let mut file = fs::File::create(path).map_err(io)?;
                                file.write_all(bytes).map_err(io)?;
                                file.sync_all().map_err(io)?;
                            }
                        }
                    } else {
                        return Err(invalid("恢复包状态无效。"));
                    }
                    // Recheck immediately before replacing this explicitly approved directory.
                    if files::manifest(&root)? != *expected {
                        return Err(invalid("实际存档在恢复准备期间发生变化。"));
                    }
                    journal.swaps.push(Swap {
                        target: path_text(&root)?,
                        stage: path_text(&stage)?,
                        original: path_text(&original)?,
                    });
                }
            }
            // Persist the complete swap plan before the first destructive
            // rename. The journal is immutable from this point until cleanup.
            write_restore_state(b, JOURNAL_FILE, &journal)?;
            for swap in &journal.swaps {
                let root = Path::new(&swap.target);
                let stage = Path::new(&swap.stage);
                let original = Path::new(&swap.original);
                if !root.is_dir() || !stage.is_dir() || original.exists() {
                    return Err(invalid("存档恢复暂存状态无效。"));
                }
                if root.parent() != original.parent() || root.parent() != stage.parent() {
                    return Err(invalid("存档恢复目录边界无效。"));
                }
                if let Some(parent) = root.parent() {
                    fs::rename(root, original).map_err(io)?;
                    fs::rename(stage, root).map_err(io)?;
                    #[cfg(unix)]
                    fs::File::open(parent)
                        .and_then(|file| file.sync_all())
                        .map_err(io)?;
                    #[cfg(not(unix))]
                    let _ = parent;
                }
            }
            let data = if let Some(prepared) = &mut disk {
                streaming::restore_assets_from_disk(b, prepared, &pending.categories)?;
                prepared.data.subset(&pending.categories)?
            } else if let Some(pack) = &mut pack {
                restore_assets(b, pack, &pending.categories)?;
                if selected(&pending.categories, "credentials") {
                    write_credentials(b, &pack.credentials)?;
                }
                pack.data.subset(&pending.categories)?
            } else {
                return Err(invalid("恢复包状态无效。"));
            };
            let mut restored_paths = BTreeMap::new();
            if selected(&pending.categories, "current_saves") {
                for (id, path) in &pending.save_destinations {
                    let source = b
                        .cloud_save_status(id)
                        .ok()
                        .and_then(|s| s.binding)
                        .filter(|v| &v.target == path)
                        .map_or_else(|| path.clone(), |v| v.source);
                    restored_paths.insert(id.clone(), source);
                }
            }
            b.database()?.restore_application_data_with_save_paths(
                &data,
                &pending.categories,
                &restored_paths,
            )?;
            super::cloud_sync::pause_automatic_after_restore(b)?;
            Ok(())
        })();
        if let Err(error) = apply {
            rollback(b, &journal)?;
            return Err(error);
        }
        // The marker is durable before old save trees are removed. A crash
        // before this point rolls back; a crash after it completes cleanup.
        write_restore_state(b, JOURNAL_COMMITTED_FILE, &true)?;
        cleanup_swaps(&journal)?;
        b.database()?.delete_setting(JOURNAL)?;
        b.database()?.delete_setting(PENDING)?;
        remove_restore_state(b, JOURNAL_FILE)?;
        remove_restore_state(b, JOURNAL_COMMITTED_FILE)?;
        remove_restore_state(b, PENDING_FILE)?;
        let _ = NativeVault::new(b, "dev.galgame.manager.restore.password")?.delete();
        let _ = NativeVault::new(b, "dev.galgame.manager.restore.credentials")?.delete();
        b.database()?.put_setting(
            "backup.restore.result",
            &"所选内容已恢复，恢复前安全快照已保留。",
        )?;
        Ok(())
    })();
    if let Err(error) = outcome {
        let _ = b
            .database()
            .and_then(|db| db.put_setting("backup.restore.result", &error.1));
        if recovery_journal(b)?.is_some() {
            // Rollback or committed cleanup did not finish. Keep the external
            // journal and confirmed package so the next startup retries.
            return Err(error);
        }
        b.database()?.delete_setting(PENDING)?;
        let _ = remove_restore_state(b, PENDING_FILE);
        let _ = remove_restore_state(b, JOURNAL_FILE);
        let _ = remove_restore_state(b, JOURNAL_COMMITTED_FILE);
        let _ = b.database()?.delete_setting(JOURNAL);
        if !pending.file.contains(['/', '\\']) {
            let _ = fs::remove_file(
                b.data_directory
                    .join("application-restores")
                    .join(pending.file),
            );
        }
        return Ok(());
    }
    Ok(())
}
fn cleanup_swaps(j: &Journal) -> Result<()> {
    for s in &j.swaps {
        let original = Path::new(&s.original);
        let target = Path::new(&s.target);
        let stage = Path::new(&s.stage);
        if original.parent() != target.parent()
            || stage.parent() != target.parent()
            || !original
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(".gm-original-"))
            || !stage
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(".gm-restore-"))
        {
            return Err(invalid("恢复清理目录边界无效。"));
        }
        if original.exists() {
            files::ancestors(original)?;
            fs::remove_dir_all(original).map_err(io)?;
        }
    }
    Ok(())
}
pub fn trigger(b: &Backend, reason: &'static str) {
    let Ok(mut manager) = b.backups.lock() else {
        return;
    };
    if !manager.automatic_queue.contains(&reason) {
        manager.automatic_queue.push_back(reason);
    }
    if manager.automatic_worker {
        return;
    }
    manager.automatic_worker = true;
    drop(manager);
    let b = b.clone();
    std::thread::spawn(move || loop {
        let reason = {
            let Ok(mut manager) = b.backups.lock() else {
                return;
            };
            if manager.state.running {
                drop(manager);
                std::thread::sleep(Duration::from_millis(500));
                continue;
            }
            let Some(reason) = manager.automatic_queue.pop_front() else {
                manager.automatic_worker = false;
                return;
            };
            reason
        };
        let result = (|| -> Result<()> {
            let config: Config = b.database()?.setting(KEY)?.unwrap_or_default();
            if !config.automatic
                || reason == "startup" && !config.on_startup
                || reason == "game_exit" && !config.on_game_exit
                || reason == "interval" && config.interval_minutes == 0
            {
                return Ok(());
            }
            b.database()?.put_setting("backup.last_attempt", &now())?;
            create_with(
                &b,
                CreateRequest {
                    categories: Vec::new(),
                    directory: String::new(),
                    password: None,
                    mode: config.mode,
                },
                reason,
            )?;
            b.database()?.put_setting("backup.last_auto", &now())?;
            Ok(())
        })();
        if let Err(error) = result {
            if let Ok(mut manager) = b.backups.lock() {
                if error.1 == "已有备份或云任务正在进行。" {
                    if !manager.automatic_queue.contains(&reason) {
                        manager.automatic_queue.push_front(reason);
                    }
                } else {
                    manager.state.message = error.1.into();
                }
            }
        }
    });
}
pub fn scheduler(b: &Backend) {
    trigger(b, "startup");
    let b = b.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(15));
        let state = (|| -> Result<bool> {
            let config: Config = b.database()?.setting(KEY)?.unwrap_or_default();
            if !config.automatic || config.interval_minutes == 0 {
                return Ok(false);
            }
            let last: Option<String> = b.database()?.setting("backup.last_attempt")?;
            let elapsed = last
                .and_then(|v| chrono::DateTime::parse_from_rfc3339(&v).ok())
                .map(|v| (chrono::Utc::now() - v.with_timezone(&chrono::Utc)).num_seconds())
                .unwrap_or(i64::MAX);
            Ok(elapsed >= i64::from(config.interval_minutes) * 60)
        })();
        if matches!(state, Ok(true)) {
            trigger(&b, "interval");
        }
    });
}

fn custom_artwork_paths(data: &Data) -> Result<Vec<String>> {
    let mut paths = Vec::new();
    for row in data.tables.get("settings").into_iter().flatten() {
        if row.get("key").and_then(serde_json::Value::as_str) == Some(app_settings::KEY) {
            let settings: app_settings::Settings = serde_json::from_str(
                row.get("value_json")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| invalid("应用偏好无效。"))?,
            )
            .map_err(|_| invalid("应用偏好无效。"))?;
            settings.validate()?;
            paths.extend(
                settings
                    .artwork_compositions
                    .values()
                    .filter_map(|c| c.image.as_ref().map(|image| image.path.clone())),
            );
        }
    }
    Ok(paths)
}
fn strip_custom_artwork(data: &mut Data) -> Result<()> {
    for row in data.tables.get_mut("settings").into_iter().flatten() {
        if row.get("key").and_then(serde_json::Value::as_str) == Some(app_settings::KEY) {
            let mut value: app_settings::Settings = serde_json::from_str(
                row.get("value_json")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| invalid("应用偏好无效。"))?,
            )
            .map_err(|_| invalid("应用偏好无效。"))?;
            for composition in value.artwork_compositions.values_mut() {
                composition.image = None;
            }
            row.insert(
                "value_json".into(),
                serde_json::to_string(&value)
                    .map_err(|_| invalid("应用偏好无效。"))?
                    .into(),
            );
        }
    }
    Ok(())
}

fn validate_package_references(
    manifest: &Manifest,
    data: &Data,
    attachments: &BTreeMap<String, Vec<u8>>,
) -> Result<()> {
    if custom_artwork_paths(data)?
        .iter()
        .any(|path| !attachments.contains_key(path))
    {
        return Err(invalid("自定义背景附件缺失。"));
    }
    if data
        .collection_covers
        .values()
        .flatten()
        .any(|p| !attachments.contains_key(p))
    {
        return Err(invalid("分组封面附件缺失。"));
    }
    for table in ["games", "collections"] {
        for row in data.tables.get(table).into_iter().flatten() {
            if let Some(path) = row.get("cover_path").and_then(serde_json::Value::as_str) {
                if !attachments.contains_key(path) {
                    return Err(invalid("封面附件缺失。"));
                }
            }
        }
    }
    for row in data.tables.get("screenshots").into_iter().flatten() {
        if !row
            .get("absolute_path")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|p| p.starts_with("backup-screenshots/") && attachments.contains_key(p))
        {
            return Err(invalid("截图附件缺失或不受管理。"));
        }
    }
    for row in data.tables.get("save_snapshots").into_iter().flatten() {
        let profile = row["profile_id"]
            .as_str()
            .ok_or_else(|| invalid("存档归属无效。"))?;
        let snapshot = row["id"]
            .as_str()
            .ok_or_else(|| invalid("存档 ID 无效。"))?;
        uuid::Uuid::parse_str(profile)
            .and_then(|_| uuid::Uuid::parse_str(snapshot))
            .map_err(|_| invalid("存档 ID 无效。"))?;
        let bytes = attachments
            .get(&format!("save-backups/{profile}/{snapshot}.zip"))
            .ok_or_else(|| invalid("存档快照附件缺失。"))?;
        if row["sha256"].as_str() != Some(hash(bytes).as_str())
            || row["size_bytes"].as_u64() != Some(bytes.len() as u64)
        {
            return Err(invalid("存档快照校验失败。"));
        }
        let mut zip =
            ZipArchive::new(Cursor::new(bytes)).map_err(|_| invalid("存档 ZIP 格式无效。"))?;
        if zip.len() > 10000 {
            return Err(invalid("存档 ZIP 条目过多。"));
        }
        let mut names = std::collections::HashSet::new();
        let mut total = 0u64;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(io)?;
            if entry.is_dir()
                || entry.is_symlink()
                || !files::valid_name(entry.name())
                || !names.insert(entry.name().to_lowercase())
            {
                return Err(invalid("存档 ZIP 含不安全条目。"));
            }
            let stamp = files::digest_reader(&mut entry, 128 * 1024 * 1024)?;
            total += stamp.size_bytes;
            if total > files::MAX_TOTAL {
                return Err(invalid("存档 ZIP 大小超限。"));
            }
        }
    }
    for (name, bytes) in attachments {
        if name.starts_with("covers/") || name.starts_with("backup-screenshots/") {
            if Path::new(name).file_stem().and_then(|s| s.to_str()) != Some(hash(bytes).as_str())
                || bytes.len() > 64 * 1024 * 1024
            {
                return Err(invalid("图片哈希或大小无效。"));
            }
            image::load_from_memory(bytes).map_err(|_| invalid("图片内容无效。"))?;
        }
        if let Some(relative) = name.strip_prefix("current-saves/") {
            let Some((profile, _)) = relative.split_once('/') else {
                return Err(invalid("实际存档附件归属无效。"));
            };
            if !manifest.current_save_paths.contains_key(profile) {
                return Err(invalid("实际存档附件缺少配置归属。"));
            }
        }
    }
    if manifest.current_save_paths.keys().any(|id| {
        !data
            .tables
            .get("save_profiles")
            .into_iter()
            .flatten()
            .any(|r| r["id"].as_str() == Some(id.as_str()))
    }) {
        return Err(invalid("实际存档配置不存在。"));
    }
    for row in data.tables.get("settings").into_iter().flatten() {
        let Some(key) = row["key"].as_str() else {
            return Err(invalid("设置键无效。"));
        };
        let raw = row["value_json"]
            .as_str()
            .ok_or_else(|| invalid("设置数据类型无效。"))?;
        validate_persistent_setting(key, raw)?;
    }
    Ok(())
}

pub(crate) fn validate_persistent_setting(key: &str, raw: &str) -> Result<()> {
    match key {
        "app.preferences" => serde_json::from_str::<app_settings::Settings>(raw)
            .map_err(|_| invalid("应用偏好无效。"))?
            .validate()?,
        "metadata.translation" => translation::validate(
            &serde_json::from_str(raw).map_err(|_| invalid("翻译设置无效。"))?,
        )?,
        "metadata.sources" => serde_json::from_str::<metadata_sources::Config>(raw)
            .map_err(|_| invalid("来源设置无效。"))?
            .validate()?,
        "backup.config" => {
            let c: Config = serde_json::from_str(raw).map_err(|_| invalid("备份配置无效。"))?;
            categories(&c.categories)?;
            if !(1..=100).contains(&c.retention)
                || c.interval_minutes > 10080
                || !(3..=256).contains(&c.max_archive_gib)
            {
                return Err(invalid("备份配置参数无效。"));
            }
            if !c.webdav_url.is_empty() {
                super::webdav::base(&c)?;
            }
        }
        "metadata.hikarinagi" => {
            serde_json::from_str::<super::hikarinagi_settings::Settings>(raw)
                .map_err(|_| invalid("Hikarinagi 来源设置无效。"))?;
        }
        key if key.starts_with("metadata.locked.") => {
            serde_json::from_str::<bool>(raw).map_err(|_| invalid("资料冻结状态无效。"))?;
        }
        key if key.starts_with("hikarifield.game.") => {
            let ownership: super::hikarifield::Ownership =
                serde_json::from_str(raw).map_err(|_| invalid("HikariField 游戏关联无效。"))?;
            if ownership.app.id == 0 || ownership.app.id > i64::MAX as u64 {
                return Err(invalid("HikariField 游戏标识无效。"));
            }
        }
        key if key.starts_with("metadata.priority.") => {
            serde_json::from_str::<Vec<String>>(raw)
                .map_err(|_| invalid("资料来源优先级无效。"))?;
        }
        key if key.starts_with("metadata.generated_title.") => {
            serde_json::from_str::<bool>(raw).map_err(|_| invalid("生成标题状态无效。"))?;
        }
        key if key.starts_with("launch.tools.") => {
            serde_json::from_str::<(Option<bool>, Option<bool>)>(raw)
                .map_err(|_| invalid("启动工具配置无效。"))?;
        }
        key if key.starts_with("playtime.corrections.") => {
            serde_json::from_str::<Vec<super::playtime::Correction>>(raw)
                .map_err(|_| invalid("游玩修正记录无效。"))?;
        }
        key if key.starts_with("cloud_sync.") => {
            super::cloud_sync::validate_persistent_setting(key, raw)?;
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_backup_keeps_font_bytes_and_preferences_together() {
        let root = root();
        let source = Backend::open(root.join("source")).unwrap();
        let fixture = include_bytes!("fonts/tests/fixtures/demo.ttf");
        let original = root.join("demo.ttf");
        fs::write(&original, fixture).unwrap();
        let fonts = super::super::fonts::import(
            &source,
            super::super::fonts::ImportFontRequest {
                path: original.to_string_lossy().into_owned(),
            },
        )
        .unwrap();
        let font = &fonts[0];
        let mut settings = app_settings::get(&source).unwrap();
        settings.typography.body_font_id = Some(font.id.clone());
        settings.typography.text_scale = 130;
        app_settings::save(&source, settings).unwrap();
        let chosen = BackupMode::FullBackup.categories();
        let pack = capture(&source, chosen.clone(), "manual").unwrap();
        let portable = capture(&source, BackupMode::LibraryExport.categories(), "manual").unwrap();
        let portable_settings = portable.data.tables["settings"]
            .iter()
            .find(|row| row["key"].as_str() == Some(app_settings::KEY))
            .and_then(|row| row["value_json"].as_str())
            .and_then(|raw| serde_json::from_str::<app_settings::Settings>(raw).ok())
            .unwrap();
        assert!(portable_settings.typography.body_font_id.is_none());
        assert!(portable_settings.typography.title_font_id.is_none());
        assert!(portable
            .data
            .tables
            .get("settings")
            .into_iter()
            .flatten()
            .all(|row| row["key"].as_str() != Some(super::super::fonts::KEY)));
        assert_eq!(
            pack.attachments[&format!("fonts/{}", font.filename)],
            fixture
        );
        let bytes = encode(pack, None).unwrap();
        let mut recovered = decode(&bytes, None).unwrap();
        let target = Backend::open(root.join("target")).unwrap();
        restore_assets(&target, &mut recovered, &chosen).unwrap();
        target
            .database()
            .unwrap()
            .restore_application_data(&recovered.data, &chosen)
            .unwrap();
        assert_eq!(
            super::super::fonts::read_cached(&target, &font.filename).unwrap(),
            fixture
        );
        assert_eq!(
            app_settings::get(&target)
                .unwrap()
                .typography
                .body_font_id
                .as_deref(),
            Some(font.id.as_str())
        );
        assert_eq!(
            app_settings::get(&target).unwrap().typography.text_scale,
            130
        );
        assert!(capture(&source, vec!["metadata".into()], "manual")
            .unwrap()
            .attachments
            .keys()
            .all(|name| !name.starts_with("fonts/")));
        drop(target);
        drop(source);
        fs::remove_dir_all(root).unwrap();
    }
    fn root() -> PathBuf {
        let p = std::env::temp_dir().join(format!("gm-app-backup-{}", id()));
        fs::create_dir_all(&p).unwrap();
        p.canonicalize().unwrap()
    }
    fn test_backup(b: &Backend, root: &Path) -> Backup {
        create(
            b,
            CreateRequest {
                categories: vec!["metadata".into()],
                directory: root.to_str().unwrap().into(),
                password: None,
                mode: BackupMode::LibraryExport,
            },
        )
        .unwrap()
    }
    fn deletion(item: &Backup, confirmed: bool) -> DeleteRequest {
        DeleteRequest {
            backup_id: item.backup_id.clone(),
            path: item.path.clone(),
            confirmed,
        }
    }
    #[test]
    fn package_format_detection_keeps_legacy_and_disk_paths_separate() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        let legacy = test_backup(&b, &root);
        let policy = disk_policy(&b).unwrap();
        let (format, manifest) =
            package_format_and_manifest(Path::new(&legacy.path), policy.max_json_bytes).unwrap();
        assert_eq!(format, PackageFormat::Legacy);
        assert_eq!(manifest.unwrap().version, 1);

        let full = create(
            &b,
            CreateRequest {
                categories: BackupMode::FullBackup.categories(),
                directory: path_text(&root).unwrap(),
                password: None,
                mode: BackupMode::FullBackup,
            },
        )
        .unwrap();
        let (format, manifest) =
            package_format_and_manifest(Path::new(&full.path), policy.max_json_bytes).unwrap();
        assert_eq!(format, PackageFormat::Disk);
        assert_eq!(manifest.unwrap().version, 3);

        let encrypted = root.join(format!("GalgameManager-{}.gmbak", id()));
        fs::write(&encrypted, b"GMBKENC1retired").unwrap();
        let (format, manifest) =
            package_format_and_manifest(&encrypted, policy.max_json_bytes).unwrap();
        assert_eq!(format, PackageFormat::Legacy);
        assert!(manifest.is_none());

        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn delete_rolls_back_the_file_move_when_history_cannot_be_updated() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        let item = test_backup(&b, &root);
        let original = fs::read(&item.path).unwrap();
        let connection =
            rusqlite::Connection::open(b.data_directory.join("galgame-manager.sqlite3")).unwrap();
        connection.execute_batch("CREATE TRIGGER reject_backup_deletion BEFORE UPDATE ON settings WHEN OLD.key = 'backup.history' BEGIN SELECT RAISE(ABORT, 'fixture history failure'); END;").unwrap();
        assert!(delete(&b, deletion(&item, true)).is_err());
        assert_eq!(fs::read(&item.path).unwrap(), original);
        assert_eq!(list(&b).unwrap().len(), 1);
        assert_eq!(status(&b).unwrap().last_backup.unwrap().path, item.path);
        connection
            .execute_batch("DROP TRIGGER reject_backup_deletion;")
            .unwrap();
        delete(&b, deletion(&item, true)).unwrap();
        assert!(list(&b).unwrap().is_empty());
        drop(connection);
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn delete_preserves_encrypted_bytes_without_requesting_the_password() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        let mut item = test_backup(&b, &root);
        let original = fs::read(&item.path).unwrap();
        let mut encrypted = b"GMBKENC1".to_vec();
        encrypted.extend(&original);
        fs::write(&item.path, &encrypted).unwrap();
        item.sha256 = hash(&encrypted);
        item.encrypted = true;
        item.size_bytes = encrypted.len() as u64;
        b.database()
            .unwrap()
            .put_setting("backup.history", &vec![item.clone()])
            .unwrap();
        let result = delete(&b, deletion(&item, true)).unwrap();
        let bytes = fs::read(result.trash_path).unwrap();
        assert_eq!(bytes, encrypted);
        assert_eq!(&bytes[8..], original.as_slice());
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn delete_requires_confirmation_and_moves_only_the_selected_copy() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        let item = test_backup(&b, &root);
        let original = fs::read(&item.path).unwrap();
        let cloud_dir = root.join("cloud-copy");
        fs::create_dir(&cloud_dir).unwrap();
        let mut copy = item.clone();
        copy.path = path_text(&cloud_dir.join(Path::new(&item.path).file_name().unwrap())).unwrap();
        fs::write(&copy.path, &original).unwrap();
        copy.reason = "cloud_download".into();
        b.database()
            .unwrap()
            .put_setting("backup.history", &vec![item.clone(), copy.clone()])
            .unwrap();
        b.database()
            .unwrap()
            .put_setting(&format!("backup.uploaded.{}", item.backup_id), &"uploaded")
            .unwrap();
        assert!(delete(&b, deletion(&item, false)).is_err());
        let mut unknown = deletion(&item, true);
        unknown.path = root.join("unregistered.gmbak").to_str().unwrap().into();
        assert!(delete(&b, unknown).is_err());
        assert_eq!(list(&b).unwrap().len(), 2);
        let result = delete(&b, deletion(&item, true)).unwrap();
        assert!(!Path::new(&item.path).exists());
        assert_eq!(fs::read(&result.trash_path).unwrap(), original);
        assert!(Path::new(&result.trash_path).starts_with(root.join(".trash")));
        assert_eq!(fs::read(&copy.path).unwrap(), original);
        assert_eq!(list(&b).unwrap()[0].path, copy.path);
        assert_eq!(status(&b).unwrap().last_backup.unwrap().path, copy.path);
        assert!(b
            .database()
            .unwrap()
            .setting::<String>(&format!("backup.uploaded.{}", item.backup_id))
            .unwrap()
            .is_some());
        assert!(delete(&b, deletion(&item, true)).is_err());
        drop(b);
        let b = Backend::open(root.join("data")).unwrap();
        assert_eq!(list(&b).unwrap().len(), 1);
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn delete_protects_running_tasks_pending_restore_and_restore_journal() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        let item = test_backup(&b, &root);
        b.backups.lock().unwrap().state.running = true;
        assert!(delete(&b, deletion(&item, true)).is_err());
        b.backups.lock().unwrap().state.running = false;
        let preview = preview(
            &b,
            PreviewRequest {
                path: item.path.clone(),
                password: None,
            },
        )
        .unwrap();
        confirm(
            &b,
            ConfirmRequest {
                preview_id: preview.preview_id,
                confirmation_token: preview.confirmation_token,
                confirmed: true,
                categories: vec!["metadata".into()],
                save_destinations: BTreeMap::new(),
            },
        )
        .unwrap();
        assert!(delete(&b, deletion(&item, true)).is_err());
        let pending = read_restore_state::<Pending>(&b, PENDING_FILE)
            .unwrap()
            .unwrap();
        assert!(pending.file.ends_with(".gmbak"));
        cancel_restore(&b).unwrap();
        assert!(!restore_state_path(&b, PENDING_FILE).unwrap().exists());
        b.database()
            .unwrap()
            .put_setting(
                JOURNAL,
                &Journal {
                    committed: false,
                    credentials: false,
                    swaps: vec![],
                    safety_file: String::new(),
                    attachments: vec![],
                },
            )
            .unwrap();
        assert!(delete(&b, deletion(&item, true)).is_err());
        b.database().unwrap().delete_setting(JOURNAL).unwrap();
        assert!(Path::new(&item.path).exists());
        assert_eq!(list(&b).unwrap().len(), 1);
        delete(&b, deletion(&item, true)).unwrap();
        assert!(status(&b).unwrap().last_backup.is_none());
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn delete_invalidates_unconfirmed_preview_and_rejects_changed_files() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        let item = test_backup(&b, &root);
        let preview = preview(
            &b,
            PreviewRequest {
                path: item.path.clone(),
                password: None,
            },
        )
        .unwrap();
        let original = fs::read(&item.path).unwrap();
        fs::write(&item.path, b"changed").unwrap();
        assert!(delete(&b, deletion(&item, true)).is_err());
        assert_eq!(fs::read(&item.path).unwrap(), b"changed");
        assert_eq!(list(&b).unwrap().len(), 1);
        fs::write(&item.path, original).unwrap();
        delete(&b, deletion(&item, true)).unwrap();
        assert!(confirm(
            &b,
            ConfirmRequest {
                preview_id: preview.preview_id,
                confirmation_token: preview.confirmation_token,
                confirmed: true,
                categories: vec!["metadata".into()],
                save_destinations: BTreeMap::new(),
            }
        )
        .is_err());
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn malformed_external_journal_blocks_destructive_actions_with_a_precise_error() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        let item = test_backup(&b, &root);
        let journal = restore_state_path(&b, JOURNAL_FILE).unwrap();
        fs::write(&journal, b"{malformed").unwrap();

        let error = delete(&b, deletion(&item, true))
            .err()
            .expect("malformed journal must block deletion");
        assert!(error.1.contains("恢复状态记录损坏"));
        assert!(journal.exists());
        assert!(Path::new(&item.path).exists());

        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn delete_rejects_linked_backup_and_linked_trash_directory() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        let item = test_backup(&b, &root);
        let target = root.join("keep.gmbak");
        fs::rename(&item.path, &target).unwrap();
        std::os::unix::fs::symlink(&target, &item.path).unwrap();
        assert!(delete(&b, deletion(&item, true)).is_err());
        assert!(target.exists());
        fs::remove_file(&item.path).unwrap();
        fs::rename(&target, &item.path).unwrap();
        let elsewhere = root.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join(".trash")).unwrap();
        assert!(delete(&b, deletion(&item, true)).is_err());
        assert!(Path::new(&item.path).exists());
        assert_eq!(fs::read_dir(elsewhere).unwrap().count(), 0);
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn missing_sync_root_fails_without_falling_back_or_removing_manual_backup() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        let manual = create(
            &b,
            CreateRequest {
                categories: vec![],
                directory: path_text(&root).unwrap(),
                password: None,
                mode: BackupMode::LibraryExport,
            },
        )
        .unwrap();
        let config = Config {
            automatic_destination: AutomaticDestination::SyncDrive,
            ..Config::default()
        };
        b.database().unwrap().put_setting(KEY, &config).unwrap();
        assert!(create_with(
            &b,
            CreateRequest {
                categories: BackupMode::LibraryExport.categories(),
                directory: String::new(),
                password: None,
                mode: BackupMode::LibraryExport,
            },
            "startup"
        )
        .is_err());
        assert!(Path::new(&manual.path).is_file());
        assert_eq!(list(&b).unwrap().len(), 1);
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn automatic_destination_and_discovered_history_share_sync_backup_folder() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        let sync = root.join("sync");
        let local = root.join("local");
        fs::create_dir(&sync).unwrap();
        fs::create_dir(&local).unwrap();
        b.set_cloud_save_root(super::saves::cloud::SetRoot {
            path: path_text(&sync).unwrap(),
        })
        .unwrap();
        let mut config = Config {
            automatic_destination: AutomaticDestination::SyncDrive,
            automatic: true,
            retention: 1,
            ..Config::default()
        };
        b.database().unwrap().put_setting(KEY, &config).unwrap();
        let manual = create(
            &b,
            CreateRequest {
                categories: vec![],
                directory: path_text(&local).unwrap(),
                password: None,
                mode: BackupMode::LibraryExport,
            },
        )
        .unwrap();
        let first = create_with(
            &b,
            CreateRequest {
                categories: BackupMode::LibraryExport.categories(),
                directory: String::new(),
                password: None,
                mode: BackupMode::LibraryExport,
            },
            "startup",
        )
        .unwrap();
        assert_eq!(
            Path::new(&first.path).parent(),
            Some(sync.join("Backup").as_path())
        );
        let next = create_with(
            &b,
            CreateRequest {
                categories: BackupMode::LibraryExport.categories(),
                directory: String::new(),
                password: None,
                mode: BackupMode::LibraryExport,
            },
            "interval",
        )
        .unwrap();
        assert!(!Path::new(&first.path).exists());
        assert!(Path::new(&manual.path).exists());
        // Simulate an automatic package arriving from a second computer.
        let pack = capture(&b, BackupMode::LibraryExport.categories(), "startup").unwrap();
        let incoming = sync
            .join("Backup")
            .join(format!("GalgameManager-{}.gmbak", pack.manifest.backup_id));
        fs::write(&incoming, encode(pack, None).unwrap()).unwrap();
        let history = list(&b).unwrap();
        assert!(history
            .iter()
            .any(|v| v.path == manual.path && v.reason == "manual"));
        assert!(history
            .iter()
            .any(|v| v.path == next.path && v.reason == "interval"));
        assert!(history
            .iter()
            .any(|v| Path::new(&v.path) == incoming && v.reason == "startup"));
        assert_eq!(list(&b).unwrap().len(), history.len());
        config.automatic_destination = AutomaticDestination::Local;
        config.automatic_directory = path_text(&local).unwrap();
        assert_eq!(automatic_directory(&b, &config).unwrap(), local);
        config.automatic_destination = AutomaticDestination::Webdav;
        assert_eq!(
            automatic_directory(&b, &config).unwrap(),
            b.data_directory.join("application-backups")
        );
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn fixed_export_ignores_old_selection_and_excludes_secrets_and_live_saves() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        let config = Config {
            categories: vec!["credentials".into()],
            ..Config::default()
        };
        b.database().unwrap().put_setting(KEY, &config).unwrap();
        let backup = create(
            &b,
            CreateRequest {
                categories: vec!["credentials".into(), "current_saves".into()],
                directory: root.to_str().unwrap().into(),
                password: Some("retired-password".into()),
                mode: BackupMode::LibraryExport,
            },
        )
        .unwrap();
        let bytes = fs::read(&backup.path).unwrap();
        assert!(bytes.starts_with(b"PK"));
        assert!(!backup.encrypted);
        assert_eq!(backup.categories, BackupMode::LibraryExport.categories());
        let pack = decode(&bytes, None).unwrap();
        assert!(pack.credentials.is_empty());
        assert!(pack.manifest.current_save_paths.is_empty());
        assert!(!pack
            .attachments
            .keys()
            .any(|name| name == "credentials.json"
                || name.starts_with("current-saves/")
                || name.starts_with("save-backups/")));
        assert!(decode(b"GMBKENC1retired", None).is_err());
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn generated_title_flags_export_to_sync_drive_and_restore() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        let sync = root.join("sync");
        fs::create_dir(&sync).unwrap();
        b.set_cloud_save_root(super::saves::cloud::SetRoot {
            path: path_text(&sync).unwrap(),
        })
        .unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                "C:/missing/game",
                "Imported game",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "fixture",
            )
            .unwrap();
        let key = format!("metadata.generated_title.{game}");
        for generated in [true, false] {
            b.database().unwrap().put_setting(&key, &generated).unwrap();
            b.database()
                .unwrap()
                .put_setting(
                    KEY,
                    &Config {
                        automatic_destination: AutomaticDestination::SyncDrive,
                        ..Config::default()
                    },
                )
                .unwrap();
            let backup = create_with(
                &b,
                CreateRequest {
                    categories: BackupMode::LibraryExport.categories(),
                    directory: String::new(),
                    password: None,
                    mode: BackupMode::LibraryExport,
                },
                "interval",
            )
            .unwrap();
            assert_eq!(
                Path::new(&backup.path).parent(),
                Some(sync.join("Backup").as_path())
            );
            assert!(list(&b)
                .unwrap()
                .iter()
                .any(|entry| entry.path == backup.path));
            let destination = root.join(format!("restored-{generated}"));
            let restored = Backend::open(destination.clone()).unwrap();
            let preview = preview(
                &restored,
                PreviewRequest {
                    path: backup.path,
                    password: None,
                },
            )
            .unwrap();
            confirm(
                &restored,
                ConfirmRequest {
                    preview_id: preview.preview_id,
                    confirmation_token: preview.confirmation_token,
                    confirmed: true,
                    categories: vec!["metadata".into()],
                    save_destinations: BTreeMap::new(),
                },
            )
            .unwrap();
            drop(restored);
            let reopened = Backend::open(destination).unwrap();
            assert_eq!(
                reopened.database().unwrap().setting::<bool>(&key).unwrap(),
                Some(generated)
            );
            assert_eq!(
                reopened
                    .database()
                    .unwrap()
                    .get_game(&game)
                    .unwrap()
                    .summary
                    .title,
                "Imported game"
            );
            drop(reopened);
        }
        for invalid in [r#""true""#, "{}", "null", "1"] {
            assert!(validate_persistent_setting(&key, invalid).is_err());
        }
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn hf_package_restores_over_another_machine_before_account_resync() {
        let root = root();
        let source = Backend::open(root.join("source")).unwrap();
        let app: super::super::hikarifield::App = serde_json::from_value(serde_json::json!({
            "id": 7, "tag": "fixture", "name": "Official title", "have": 1, "released": 1,
        }))
        .unwrap();
        source
            .database()
            .unwrap()
            .import_hf_app(10, &app, None)
            .unwrap();
        let game_id = source.database().unwrap().refresh_game_ids().unwrap()[0].clone();
        source
            .database()
            .unwrap()
            .update_game(&super::super::types::UpdateGameRequest {
                game_id: game_id.clone(),
                title: "A custom title".into(),
                status: crate::domain::protocol::GameStatus::Playing,
                favorite: true,
                hidden: false,
                user_rating: Some(8.5),
            })
            .unwrap();
        let backup = create(
            &source,
            CreateRequest {
                categories: BackupMode::LibraryExport.categories(),
                directory: root.to_str().unwrap().into(),
                password: None,
                mode: BackupMode::LibraryExport,
            },
        )
        .unwrap();
        let target = Backend::open(root.join("target")).unwrap();
        target
            .database()
            .unwrap()
            .import_hf_app(10, &app, None)
            .unwrap();
        let preview = preview(
            &target,
            PreviewRequest {
                path: backup.path,
                password: None,
            },
        )
        .unwrap();
        confirm(
            &target,
            ConfirmRequest {
                preview_id: preview.preview_id,
                confirmation_token: preview.confirmation_token,
                confirmed: true,
                categories: BackupMode::LibraryExport.categories(),
                save_destinations: BTreeMap::new(),
            },
        )
        .unwrap();
        drop(target);
        let target = Backend::open(root.join("target")).unwrap();
        assert!(!status(&target).unwrap().pending_restore);
        let mut db = target.database().unwrap();
        assert_eq!(db.transfer_counts().unwrap().games, 1);
        assert!(!db.import_hf_app(10, &app, None).unwrap());
        let game = db.get_game(&game_id).unwrap();
        assert_eq!(game.summary.title, "A custom title");
        assert_eq!(
            game.summary.status,
            crate::domain::protocol::GameStatus::Playing
        );
        assert!(game.summary.favorite);
        assert_eq!(game.summary.user_rating, Some(8.5));
        assert!(game.summary.hikari_field.unwrap().metadata_restored);
        assert_eq!(db.hf_ownership(&game_id).unwrap().owners, vec![10]);
        drop(db);
        drop(target);
        drop(source);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn custom_artwork_survives_backup_and_respects_omitted_images() {
        let root = root();
        let b = Backend::open(root.join("source")).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                "/fixture/custom-art",
                "custom",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "fixture",
            )
            .unwrap();
        let source = root.join("art.png");
        image::RgbImage::new(960, 540).save(&source).unwrap();
        let image = showroom_art::import_image(
            &b,
            showroom_art::ImportImage {
                game_id: game.clone(),
                path: source.to_string_lossy().into(),
            },
        )
        .unwrap();
        let mut settings = app_settings::get(&b).unwrap();
        settings.artwork_compositions.insert(
            game.clone(),
            app_settings::ArtworkComposition {
                image: Some(image.clone()),
                ..Default::default()
            },
        );
        app_settings::save(&b, settings).unwrap();
        let chosen = BackupMode::LibraryExport.categories();
        let pack = capture(&b, chosen.clone(), "manual").unwrap();
        assert!(pack.attachments.contains_key(&image.path));
        let bytes = encode(pack, None).unwrap();
        let mut recovered = decode(&bytes, None).unwrap();
        let target = Backend::open(root.join("target")).unwrap();
        restore_assets(&target, &mut recovered, &chosen).unwrap();
        target
            .database()
            .unwrap()
            .restore_application_data(&recovered.data, &chosen)
            .unwrap();
        assert!(target.data_directory.join(&image.path).exists());
        assert_eq!(
            app_settings::get(&target).unwrap().artwork_compositions[&game]
                .image
                .as_ref()
                .unwrap()
                .path,
            image.path
        );
        let without_images = capture(&b, vec!["settings".into()], "manual").unwrap();
        assert!(custom_artwork_paths(&without_images.data)
            .unwrap()
            .is_empty());
        drop(target);
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn real_package_roundtrip_restores_selected_records_after_restart() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                "C:/missing/game",
                "Test game",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "fixture",
            )
            .unwrap();
        let q = CreateRequest {
            categories: vec!["metadata".into(), "personal".into(), "playtime".into()],
            directory: root.to_str().unwrap().into(),
            password: None,
            mode: BackupMode::LibraryExport,
        };
        let backup = create(&b, q).unwrap();
        assert_eq!(
            hash(&bounded(Path::new(&backup.path)).unwrap()),
            backup.sha256
        );
        let preview = preview(
            &b,
            PreviewRequest {
                path: backup.path,
                password: None,
            },
        )
        .unwrap();
        confirm(
            &b,
            ConfirmRequest {
                preview_id: preview.preview_id,
                confirmation_token: preview.confirmation_token,
                confirmed: true,
                categories: vec!["metadata".into()],
                save_destinations: BTreeMap::new(),
            },
        )
        .unwrap();
        b.database().unwrap().remove_game_record(&game).unwrap();
        drop(b);
        let b = Backend::open(root.join("data")).unwrap();
        assert_eq!(
            b.database().unwrap().get_game(&game).unwrap().summary.title,
            "Test game"
        );
        assert!(!status(&b).unwrap().pending_restore);
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn actual_saves_and_screenshots_restore_without_the_original_game_files() {
        let root = root();
        let game_root = root.join("game");
        let save_root = root.join("save");
        fs::create_dir_all(&game_root).unwrap();
        fs::create_dir_all(&save_root).unwrap();
        fs::write(save_root.join("slot.dat"), b"original save").unwrap();
        let image = game_root.join("screenshot.png");
        image::RgbImage::new(4, 4).save(&image).unwrap();
        let image_bytes = fs::read(&image).unwrap();
        let b = Backend::open(root.join("data")).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                game_root.to_str().unwrap(),
                "Game",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "fixture",
            )
            .unwrap();
        let install = b
            .database()
            .unwrap()
            .get_game(&game)
            .unwrap()
            .summary
            .installations[0]
            .id
            .clone();
        b.database()
            .unwrap()
            .upsert_screenshot(&game, &install, image.to_str().unwrap(), None)
            .unwrap();
        let screenshot_id = b
            .database()
            .unwrap()
            .list_screenshots(&game, true)
            .unwrap()
            .into_iter()
            .find(|screenshot| screenshot.image_url == image.to_str().unwrap())
            .unwrap()
            .id;
        let managed = super::super::asset_registry::register_written_path(
            &b,
            crate::database::assets::AssetEntity::Screenshot,
            &screenshot_id,
            image.to_str().unwrap(),
            None,
        )
        .unwrap();
        let profile = b
            .configure_save_profile(saves::types::ConfigureProfile {
                id: None,
                install_id: install,
                source_path: save_root.to_str().unwrap().into(),
                backup_before_launch: false,
                backup_after_exit: false,
                retention_count: 10,
            })
            .unwrap();
        let chosen = vec![
            "metadata".into(),
            "screenshots".into(),
            "current_saves".into(),
        ];
        // Simulate a standard package produced by the previous selective exporter.
        let backup = create_with(
            &b,
            CreateRequest {
                categories: chosen.clone(),
                directory: root.to_str().unwrap().into(),
                password: None,
                mode: BackupMode::FullBackup,
            },
            "manual",
        )
        .unwrap();
        fs::write(save_root.join("slot.dat"), b"new save").unwrap();
        fs::write(save_root.join("extra.dat"), b"extra").unwrap();
        let p = preview(
            &b,
            PreviewRequest {
                path: backup.path,
                password: None,
            },
        )
        .unwrap();
        confirm(
            &b,
            ConfirmRequest {
                preview_id: p.preview_id,
                confirmation_token: p.confirmation_token,
                confirmed: true,
                categories: chosen,
                save_destinations: BTreeMap::from([(
                    profile.id,
                    save_root.to_str().unwrap().into(),
                )]),
            },
        )
        .unwrap();
        fs::remove_dir_all(&game_root).unwrap();
        drop(b);
        let b = Backend::open(root.join("data")).unwrap();
        assert_eq!(
            fs::read(save_root.join("slot.dat")).unwrap(),
            b"original save",
            "restore result: {:?}",
            status(&b).unwrap().message
        );
        assert!(!save_root.join("extra.dat").exists());
        assert!(!status(&b).unwrap().pending_restore);
        assert!(!restore_state_path(&b, PENDING_FILE).unwrap().exists());
        assert!(!restore_state_path(&b, JOURNAL_FILE).unwrap().exists());
        let data = b
            .database()
            .unwrap()
            .export_application_data(&["screenshots".into()])
            .unwrap();
        let restored = data.tables["screenshots"][0]["absolute_path"]
            .as_str()
            .unwrap();
        assert_eq!(fs::read(restored).unwrap(), image_bytes);
        let managed_record = b
            .database()
            .unwrap()
            .get_asset(&managed.sha256)
            .unwrap()
            .unwrap();
        assert_eq!(
            fs::read(b.data_directory.join(&managed_record.managed_relative_path)).unwrap(),
            image_bytes
        );
        let restored_data = b
            .database()
            .unwrap()
            .export_application_data(&["screenshots".into()])
            .unwrap();
        assert_eq!(
            restored_data.tables["screenshots"][0]["asset_sha256"],
            managed.sha256
        );
        assert!(fs::read_dir(root.join("data/application-restores"))
            .unwrap()
            .any(|e| e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("save-safety-")));
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn interrupted_external_swap_rolls_back_at_next_start() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        fs::create_dir_all(root.join("data/application-restores")).unwrap();
        let safety_file = format!("safety-{}.sqlite3", id());
        b.database()
            .unwrap()
            .snapshot_to(&journal_path(&b, &safety_file).unwrap())
            .unwrap();
        let target = root.join("save");
        let original = root.join(format!(".gm-original-{}", id()));
        let stage = root.join(format!(".gm-restore-{}", id()));
        fs::create_dir(&target).unwrap();
        fs::create_dir(&original).unwrap();
        fs::write(target.join("slot.dat"), b"partially restored").unwrap();
        fs::write(original.join("slot.dat"), b"before restore").unwrap();
        let journal = Journal {
            committed: false,
            credentials: false,
            safety_file,
            swaps: vec![Swap {
                target: target.to_str().unwrap().into(),
                original: original.to_str().unwrap().into(),
                stage: stage.to_str().unwrap().into(),
            }],
            attachments: vec![],
        };
        write_restore_state(&b, JOURNAL_FILE, &journal).unwrap();
        drop(b);
        let b = Backend::open(root.join("data")).unwrap();
        assert_eq!(
            fs::read(target.join("slot.dat")).unwrap(),
            b"before restore"
        );
        assert!(!original.exists());
        assert!(b
            .database()
            .unwrap()
            .setting::<Journal>(JOURNAL)
            .unwrap()
            .is_none());
        assert!(!restore_state_path(&b, JOURNAL_FILE).unwrap().exists());
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn failed_restore_removes_only_new_unreferenced_attachments() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        fs::create_dir_all(root.join("data/application-restores")).unwrap();
        fs::create_dir_all(b.data_directory.join("assets")).unwrap();
        let shared_sha = "11".repeat(32);
        let private_bytes = b"private restore attachment";
        let private_sha = hash(private_bytes);
        let shared = format!("assets/{shared_sha}");
        let private = format!("assets/{private_sha}");
        let connection =
            rusqlite::Connection::open(b.data_directory.join("galgame-manager.sqlite3")).unwrap();
        connection
            .execute(
                "INSERT INTO assets(
                    sha256,managed_relative_path,size_bytes,media_type,availability
                 ) VALUES(?1,?2,5,'image/png','available')",
                rusqlite::params![shared_sha, shared],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO games(id,title,cover_asset_sha256)
                 VALUES('shared-game','Shared',?1)",
                [&shared_sha],
            )
            .unwrap();
        drop(connection);
        let safety_file = format!("safety-{}.sqlite3", id());
        b.database()
            .unwrap()
            .snapshot_to(&journal_path(&b, &safety_file).unwrap())
            .unwrap();
        fs::write(b.data_directory.join(&shared), b"shared image").unwrap();
        fs::write(b.data_directory.join(&private), private_bytes).unwrap();
        let journal = Journal {
            committed: false,
            credentials: false,
            safety_file,
            swaps: vec![],
            attachments: vec![
                JournalAttachment {
                    relative: shared,
                    size_bytes: 12,
                    sha256: shared_sha,
                },
                JournalAttachment {
                    relative: private.clone(),
                    size_bytes: private_bytes.len() as u64,
                    sha256: private_sha,
                },
            ],
        };
        rollback(&b, &journal).unwrap();
        assert!(b
            .data_directory
            .join(format!("assets/{}", "11".repeat(32)))
            .is_file());
        assert!(!b.data_directory.join(private).exists());
    }
    #[test]
    fn committed_external_journal_finishes_cleanup_without_rolling_back() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        fs::create_dir_all(root.join("data/application-restores")).unwrap();
        let safety_file = format!("safety-{}.sqlite3", id());
        b.database()
            .unwrap()
            .snapshot_to(&journal_path(&b, &safety_file).unwrap())
            .unwrap();
        let target = root.join("save");
        let original = root.join(format!(".gm-original-{}", id()));
        let stage = root.join(format!(".gm-restore-{}", id()));
        fs::create_dir(&target).unwrap();
        fs::create_dir(&original).unwrap();
        fs::write(target.join("slot.dat"), b"restored").unwrap();
        fs::write(original.join("slot.dat"), b"before restore").unwrap();
        let journal = Journal {
            committed: false,
            credentials: false,
            safety_file,
            swaps: vec![Swap {
                target: path_text(&target).unwrap(),
                original: path_text(&original).unwrap(),
                stage: path_text(&stage).unwrap(),
            }],
            attachments: vec![],
        };
        write_restore_state(&b, JOURNAL_FILE, &journal).unwrap();
        write_restore_state(&b, JOURNAL_COMMITTED_FILE, &true).unwrap();
        drop(b);

        let b = Backend::open(root.join("data")).unwrap();
        assert_eq!(fs::read(target.join("slot.dat")).unwrap(), b"restored");
        assert!(!original.exists());
        assert!(!restore_state_path(&b, JOURNAL_FILE).unwrap().exists());
        assert!(!restore_state_path(&b, JOURNAL_COMMITTED_FILE)
            .unwrap()
            .exists());
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn malformed_future_and_traversal_packages_never_restore() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        let pack = capture(&b, vec!["metadata".into()], "manual").unwrap();
        let bytes = encode(pack, None).unwrap();
        assert!(decode(&bytes, None).is_ok());
        assert!(decode(&bytes[..bytes.len() / 2], None).is_err());
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        archive
            .start_file("../outside", SimpleFileOptions::default())
            .unwrap();
        archive.write_all(b"evil").unwrap();
        assert!(decode(&archive.finish().unwrap().into_inner(), None).is_err());
        let mut pack = capture(&b, vec!["metadata".into()], "manual").unwrap();
        pack.manifest.version = 999;
        assert!(decode(&encode(pack, None).unwrap(), None).is_err());
        assert!(!root.join("outside").exists());
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn automatic_retention_keeps_manual_packages_and_previous_valid_backup() {
        let root = root();
        let b = Backend::open(root.join("data")).unwrap();
        let config = Config {
            directory: root.to_str().unwrap().into(),
            categories: vec!["metadata".into()],
            retention: 1,
            ..Config::default()
        };
        b.database().unwrap().put_setting(KEY, &config).unwrap();
        let manual = create_with(
            &b,
            CreateRequest {
                categories: config.categories.clone(),
                directory: config.directory.clone(),
                password: None,
                mode: BackupMode::LibraryExport,
            },
            "manual",
        )
        .unwrap();
        let first = create_with(
            &b,
            CreateRequest {
                categories: config.categories.clone(),
                directory: config.directory.clone(),
                password: None,
                mode: BackupMode::LibraryExport,
            },
            "startup",
        )
        .unwrap();
        assert!(Path::new(&first.path).exists());
        assert!(create_with(
            &b,
            CreateRequest {
                categories: vec!["credentials".into()],
                directory: config.directory.clone(),
                password: None,
                mode: BackupMode::LibraryExport,
            },
            "startup"
        )
        .is_err());
        assert!(Path::new(&first.path).exists());
        let next = create_with(
            &b,
            CreateRequest {
                categories: config.categories,
                directory: config.directory,
                password: None,
                mode: BackupMode::LibraryExport,
            },
            "startup",
        )
        .unwrap();
        assert!(Path::new(&manual.path).exists());
        assert!(!Path::new(&first.path).exists());
        assert!(Path::new(&next.path).exists());
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod review_target_tests {
    use super::*;
    #[test]
    fn restoration_protects_locked_and_packaged_installations_and_allows_save_subdirectory() {
        let root = std::env::temp_dir().join(format!("gm-target-{}", id()));
        fs::create_dir_all(root.join("game/Save")).unwrap();
        let root = root.canonicalize().unwrap();
        let b = Backend::open(root.join("data")).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                root.join("game").to_str().unwrap(),
                "Game",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "fixture",
            )
            .unwrap();
        let data = b
            .database()
            .unwrap()
            .export_application_data(&["current_saves".into()])
            .unwrap();
        for locked in [false, true] {
            b.database()
                .unwrap()
                .put_setting(&format!("metadata.locked.{game}"), &locked)
                .unwrap();
            assert!(validate_save_target(&b, &root.join("game"), &data).is_err());
            assert!(validate_save_target(&b, &root, &data).is_err());
            assert!(validate_save_target(&b, &root.join("game/Save"), &data).is_ok());
        }
        b.database().unwrap().remove_game_record(&game).unwrap();
        assert!(validate_save_target(&b, &root.join("game"), &data).is_ok());
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
}
