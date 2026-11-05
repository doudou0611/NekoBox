//! Disk-backed application backup capture and preflight.
//!
//! This module owns archive mechanics for backup formats v2 and v3. The parent
//! module owns public commands, restore journals, external-save swaps and
//! compatibility with encrypted v1 packages.

use super::*;
use crate::{
    backend::{
        backup_archive,
        saves::{files, types::FileStamp},
    },
    database::{
        application_backup::{selected, Data},
        Database,
    },
    domain::protocol::ErrorCode,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::MutexGuard,
};
use zip::ZipArchive;

pub const FORMAT_VERSION: u32 = 3;
const MIN_DISK_FORMAT_VERSION: u32 = 2;
pub const MANIFEST_NAME: &str = "manifest.json";
pub const DATA_NAME: &str = "data.json";
pub const SCREENSHOT_PREFIX: &str = "backup-screenshots/";
pub const SAVE_PREFIX: &str = "save-backups/";
pub const CURRENT_SAVE_PREFIX: &str = "current-saves/";
const WORK_DIRECTORY: &str = "application-backup-work";
const STAGE_DIRECTORY: &str = "application-backup-stages";
const MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_FONT_BYTES: u64 = 128 * 1024 * 1024;
const MAX_TREE_DEPTH: usize = 32;
pub const DEFAULT_PACKAGE_LIMIT_BYTES: u64 = 64 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskBackupPolicy {
    pub archive: backup_archive::Limits,
    pub max_archive_bytes: u64,
    pub max_json_bytes: u64,
}

impl Default for DiskBackupPolicy {
    fn default() -> Self {
        Self {
            archive: backup_archive::Limits::new(
                100_000,
                DEFAULT_PACKAGE_LIMIT_BYTES,
                DEFAULT_PACKAGE_LIMIT_BYTES,
            ),
            max_archive_bytes: DEFAULT_PACKAGE_LIMIT_BYTES,
            max_json_bytes: 128 * 1024 * 1024,
        }
    }
}

impl DiskBackupPolicy {
    pub const fn new(
        archive: backup_archive::Limits,
        max_archive_bytes: u64,
        max_json_bytes: u64,
    ) -> Self {
        Self {
            archive,
            max_archive_bytes,
            max_json_bytes,
        }
    }

    fn validate(self) -> Result<()> {
        if self.archive.max_entries == 0
            || self.archive.max_total_bytes == 0
            || self.archive.max_file_bytes == 0
            || self.archive.max_file_bytes > self.archive.max_total_bytes
            || self.max_archive_bytes == 0
            || self.max_json_bytes == 0
        {
            return Err(invalid("磁盘备份大小限制无效。"));
        }
        Ok(())
    }
}

pub struct DiskPackage {
    pub manifest: Manifest,
    pub data: Data,
    pub attachments: BTreeMap<String, PathBuf>,
    expected: BTreeMap<String, FileStamp>,
    kinds: BTreeMap<String, AttachmentKind>,
    current_saves: BTreeMap<String, CurrentSave>,
}

pub struct PreparedBackup {
    pub manifest: Manifest,
    pub data: Data,
    pub attachments: BTreeMap<String, PathBuf>,
    pub archive: backup_archive::ArchiveInfo,
    pub stage: StageDirectory,
}

pub struct PreflightedDownload {
    pub backup: Backup,
}

#[derive(Debug)]
pub struct StageDirectory {
    path: Option<PathBuf>,
}

impl StageDirectory {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    pub fn path(&self) -> &Path {
        self.path.as_deref().expect("stage directory is active")
    }

    pub fn keep(mut self) -> PathBuf {
        self.path.take().expect("stage directory is active")
    }
}

impl Drop for StageDirectory {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

#[derive(Clone, Debug)]
struct CurrentSave {
    root: PathBuf,
    manifest: saves::types::Manifest,
    source_path: String,
}

#[derive(Clone, Debug)]
struct CapturedAsset {
    sha256: String,
    relative_path: String,
    size_bytes: u64,
    media_type: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AttachmentKind {
    Asset,
    Cover,
    Font,
    Screenshot,
    SaveArchive,
    CurrentSave,
}

#[derive(Default)]
struct Attachments {
    paths: BTreeMap<String, PathBuf>,
    expected: BTreeMap<String, FileStamp>,
    kinds: BTreeMap<String, AttachmentKind>,
}

impl Attachments {
    fn add(
        &mut self,
        name: String,
        path: PathBuf,
        expected: Option<FileStamp>,
        kind: AttachmentKind,
    ) -> Result<()> {
        if !files::valid_name(&name) || name == MANIFEST_NAME || name == DATA_NAME {
            return Err(invalid("备份附件路径无效或与保留文件冲突。"));
        }
        let metadata = fs::symlink_metadata(&path).map_err(io)?;
        if !metadata.is_file() {
            return Err(invalid("备份附件必须是普通文件。"));
        }
        files::ancestors(&path)?;
        let canonical = path
            .canonicalize()
            .map_err(|_| invalid("备份附件无法访问。"))?;
        if let Some(existing) = self.paths.get(&name) {
            let existing = existing
                .canonicalize()
                .map_err(|_| invalid("备份附件无法访问。"))?;
            if existing != canonical {
                return Err(invalid("备份附件路径重复但来源不同。"));
            }
            if let (Some(left), Some(right)) = (self.expected.get(&name), expected.as_ref()) {
                if left != right {
                    return Err(invalid("备份附件登记信息不一致。"));
                }
            }
            return Ok(());
        }
        if let Some(expected) = expected {
            self.expected.insert(name.clone(), expected);
        }
        self.kinds.insert(name.clone(), kind);
        self.paths.insert(name, canonical);
        Ok(())
    }
}

#[cfg(test)]
pub fn capture_disk(
    backend: &Backend,
    categories: &[String],
    reason: &str,
    mode: BackupMode,
    policy: DiskBackupPolicy,
) -> Result<DiskPackage> {
    let _launch = launch_guard(backend, categories)?;
    capture_disk_locked(backend, categories, reason, mode, policy)
}

#[cfg(test)]
pub fn write_disk_package(
    backend: &Backend,
    package: DiskPackage,
    destination: &Path,
    policy: DiskBackupPolicy,
) -> Result<Backup> {
    let _launch = launch_guard(backend, &package.manifest.categories)?;
    write_package_locked(backend, package, destination, policy)
}

pub fn create_disk(
    backend: &Backend,
    request: CreateRequest,
    reason: &str,
    policy: DiskBackupPolicy,
) -> Result<Backup> {
    if request.password.is_some() {
        return Err(invalid("v2/v3 磁盘备份不包含密码或加密凭据。"));
    }
    let categories = request.mode.categories();
    if selected(&categories, "credentials") {
        return Err(invalid("v2/v3 磁盘备份不包含登录与 API 凭证。"));
    }
    let directory = if request.directory.is_empty() {
        let config: Config = backend.database()?.setting(KEY)?.unwrap_or_default();
        if reason == "manual" {
            default_directory(backend, &config)?
        } else {
            automatic_directory(backend, &config)?
        }
    } else {
        absolute_directory(&request.directory)?
    };
    files::ancestors(&directory)?;

    let _launch = launch_guard(backend, &categories)?;
    let package = capture_disk_locked(backend, &categories, reason, request.mode, policy)?;
    let path = directory.join(format!(
        "GalgameManager-{}.gmbak",
        package.manifest.backup_id
    ));
    write_package_locked(backend, package, &path, policy)
}

fn launch_guard<'a>(
    backend: &'a Backend,
    categories: &[String],
) -> Result<Option<MutexGuard<'a, ()>>> {
    if !selected(categories, "current_saves") {
        return Ok(None);
    }
    backend
        .launch_lock
        .lock()
        .map(Some)
        .map_err(|_| invalid("启动服务需要重新启动。"))
}

fn capture_disk_locked(
    backend: &Backend,
    categories: &[String],
    reason: &str,
    mode: BackupMode,
    policy: DiskBackupPolicy,
) -> Result<DiskPackage> {
    policy.validate()?;
    super::categories(categories)?;
    if selected(categories, "credentials") {
        return Err(invalid("v2/v3 磁盘备份不包含登录与 API 凭证。"));
    }

    let mut data = snapshot_data(backend, categories)?;
    if !selected(categories, "covers") {
        strip_custom_artwork(&mut data)?;
    }
    let mut attachments = Attachments::default();
    collect_covers(backend, &data, categories, &mut attachments)?;
    collect_fonts(backend, &data, categories, &mut attachments)?;
    collect_screenshots(backend, &mut data, categories, policy, &mut attachments)?;
    collect_save_archives(backend, &data, categories, policy, &mut attachments)?;
    filter_referenced_assets(&mut data, categories)?;
    let mut missing = BTreeSet::new();
    collect_assets(backend, &data, categories, &mut attachments, &mut missing)?;
    let (current_saves, current_save_paths) =
        collect_current_saves(backend, &mut data, categories, policy, &mut attachments)?;
    validate_capture_data(&data, categories, &current_saves)?;
    let missing_items = missing.into_iter().collect::<Vec<_>>();

    Ok(DiskPackage {
        manifest: Manifest {
            version: FORMAT_VERSION,
            schema_version: crate::database::SCHEMA_VERSION,
            app_version: env!("CARGO_PKG_VERSION").into(),
            backup_id: id(),
            created_at: now(),
            reason: reason.into(),
            categories: categories.to_vec(),
            files: BTreeMap::new(),
            current_save_paths,
            mode,
            complete: missing_items.is_empty(),
            missing_items,
            file_count: 0,
            total_bytes: 0,
        },
        data,
        attachments: attachments.paths,
        expected: attachments.expected,
        kinds: attachments.kinds,
        current_saves,
    })
}

fn snapshot_data(backend: &Backend, categories: &[String]) -> Result<Data> {
    let mut work = WorkDirectory::new(backend)?;
    let path = work.path().join("records.sqlite3");
    {
        let database = backend.database()?;
        database.snapshot_to(&path)?;
    }
    freeze_running_sessions(&path)?;
    let data = {
        let snapshot = Database::verified_snapshot(&path)?;
        snapshot.export_application_data(categories)?
    };
    work.remove()?;
    Ok(data)
}

fn freeze_running_sessions(path: &Path) -> Result<()> {
    let mut connection = rusqlite::Connection::open(path)?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    let transaction = connection.transaction()?;
    let sessions = {
        let mut statement = transaction.prepare(
            "SELECT p.id,p.started_at,r.occurred_at,r.duration_seconds
             FROM play_sessions p
             LEFT JOIN play_session_runtime r ON r.session_id=p.id
             WHERE p.ended_at IS NULL
             ORDER BY p.id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<i64>>(3)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (session, started_at, checkpoint_at, checkpoint_duration) in sessions {
        transaction.execute(
            "DELETE FROM settings WHERE key=?1",
            [format!("playtime.checkpoint.{session}")],
        )?;
        let checkpoint = checkpoint_at
            .zip(checkpoint_duration)
            .filter(|(at, duration)| {
                *duration >= 0
                    && chrono::DateTime::parse_from_rfc3339(at).is_ok()
                    && chrono::DateTime::parse_from_rfc3339(&started_at)
                        .ok()
                        .zip(chrono::DateTime::parse_from_rfc3339(at).ok())
                        .is_some_and(|(start, end)| end >= start)
            });
        if let Some((ended_at, duration)) = checkpoint {
            transaction.execute(
                "UPDATE play_sessions
                 SET ended_at=?1,duration_seconds=?2,end_reason='app_interrupted',updated_at=?1
                 WHERE id=?3 AND ended_at IS NULL",
                rusqlite::params![ended_at, duration, session],
            )?;
        } else {
            transaction.execute(
                "DELETE FROM play_sessions WHERE id=?1 AND ended_at IS NULL",
                [&session],
            )?;
        }
        transaction.execute(
            "DELETE FROM play_session_runtime WHERE session_id=?1",
            [&session],
        )?;
    }
    transaction.commit()?;
    Ok(())
}

fn collect_assets(
    backend: &Backend,
    data: &Data,
    categories: &[String],
    attachments: &mut Attachments,
    missing: &mut BTreeSet<String>,
) -> Result<()> {
    if ![
        "assets",
        "covers",
        "screenshots",
        "save_archives",
        "supplemental_data",
    ]
    .iter()
    .any(|category| selected(categories, category))
    {
        return Ok(());
    }
    let supplemental_references = supplemental_media_references(data);
    for row in data.tables.get("assets").into_iter().flatten() {
        let path = row
            .get("managed_relative_path")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("资源登记路径无效。"))?;
        let sha256 = row
            .get("sha256")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("资源登记哈希无效。"))?;
        let size_bytes = row
            .get("size_bytes")
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid("资源登记大小无效。"))?;
        let source = match managed_path(backend, path) {
            Ok(path) => path,
            Err(error)
                if supplemental_references.contains_key(sha256)
                    && error.0 == ErrorCode::NotFound =>
            {
                record_missing_supplemental_assets(missing, &supplemental_references, sha256, path);
                continue;
            }
            Err(error) => return Err(error),
        };
        let regular = match fs::symlink_metadata(&source) {
            Ok(metadata) => metadata.is_file(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(io(error)),
        };
        if !regular {
            if supplemental_references.contains_key(sha256) {
                record_missing_supplemental_assets(missing, &supplemental_references, sha256, path);
                continue;
            }
            return Err(invalid("备份附件必须是普通文件。"));
        }
        attachments.add(
            path.to_owned(),
            source,
            Some(row_stamp(sha256, size_bytes)?),
            AttachmentKind::Asset,
        )?;
    }
    Ok(())
}

fn supplemental_media_references(data: &Data) -> BTreeMap<String, Vec<(String, String)>> {
    let mut references = BTreeMap::<String, Vec<(String, String)>>::new();
    for row in data
        .tables
        .get("supplemental_media_refs")
        .into_iter()
        .flatten()
    {
        let Some(sha256) = row.get("asset_sha256").and_then(Value::as_str) else {
            continue;
        };
        let snapshot = row
            .get("snapshot_id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let slot = row
            .get("slot_key")
            .and_then(Value::as_str)
            .unwrap_or_default();
        references
            .entry(sha256.to_owned())
            .or_default()
            .push((snapshot.to_owned(), slot.to_owned()));
    }
    references
}

fn record_missing_supplemental_assets(
    missing: &mut BTreeSet<String>,
    references: &BTreeMap<String, Vec<(String, String)>>,
    sha256: &str,
    path: &str,
) {
    for (snapshot, slot) in references.get(sha256).into_iter().flatten() {
        missing.insert(format!(
            "supplemental_media:{snapshot}:{slot}:{sha256}:{path}"
        ));
    }
}

fn filter_referenced_assets(data: &mut Data, categories: &[String]) -> Result<()> {
    let mut referenced = BTreeSet::new();
    let mut referenced_paths = BTreeSet::new();
    for records in data.tables.values() {
        for row in records {
            for (field, value) in row {
                if field == "asset_sha256" || field.ends_with("_asset_sha256") {
                    add_asset_reference(&mut referenced, Some(value));
                }
            }
        }
    }
    if selected(categories, "covers") {
        for table in ["games", "collections"] {
            for row in data.tables.get(table).into_iter().flatten() {
                if let Some(path) = row.get("cover_path").and_then(Value::as_str) {
                    add_path_asset_reference(&mut referenced, path);
                }
            }
        }
        for row in data.tables.get("metadata_records").into_iter().flatten() {
            if row.get("field_name").and_then(Value::as_str) != Some("cover_path") {
                continue;
            }
            if let Some(path) = row
                .get("value_json")
                .and_then(Value::as_str)
                .and_then(|value| serde_json::from_str::<String>(value).ok())
            {
                add_path_asset_reference(&mut referenced, &path);
            }
        }
        for path in custom_artwork_paths(data)? {
            add_path_asset_reference(&mut referenced, &path);
        }
        for path in data.collection_covers.values().flatten() {
            add_path_asset_reference(&mut referenced, path);
        }
    }
    if selected(categories, "fonts") {
        for row in data.tables.get("settings").into_iter().flatten() {
            if row.get("key").and_then(Value::as_str) != Some(super::super::fonts::KEY) {
                continue;
            }
            let library: Vec<super::super::fonts::FontEntry> = row
                .get("value_json")
                .and_then(Value::as_str)
                .and_then(|value| serde_json::from_str(value).ok())
                .ok_or_else(|| invalid("字体库记录无效。"))?;
            for font in library {
                if let Some((hash, _)) = font.filename.split_once('.') {
                    add_valid_asset_hash(&mut referenced, hash);
                }
            }
        }
    }
    if selected(categories, "screenshots") {
        for row in data.tables.get("screenshots").into_iter().flatten() {
            if let Some(path) = row.get("absolute_path").and_then(Value::as_str) {
                add_path_asset_reference(&mut referenced, path);
            }
        }
    }
    if selected(categories, "save_archives") {
        for row in data.tables.get("save_snapshots").into_iter().flatten() {
            if let Some(path) = row.get("archive_path").and_then(Value::as_str) {
                let normalized = path.replace('\\', "/");
                if let Some(relative) = normalized
                    .find(SAVE_PREFIX)
                    .map(|index| normalized[index..].to_owned())
                    .filter(|relative| files::valid_name(relative))
                {
                    referenced_paths.insert(relative);
                } else {
                    add_path_asset_reference(&mut referenced, path);
                }
            }
        }
    }
    if let Some(rows) = data.tables.get_mut("assets") {
        rows.retain(|row| {
            row.get("sha256")
                .and_then(Value::as_str)
                .is_some_and(|sha256| referenced.contains(sha256))
                || row
                    .get("managed_relative_path")
                    .and_then(Value::as_str)
                    .is_some_and(|path| referenced_paths.contains(path))
        });
    }
    Ok(())
}

fn add_asset_reference(referenced: &mut BTreeSet<String>, value: Option<&Value>) {
    if let Some(hash) = value.and_then(Value::as_str) {
        add_valid_asset_hash(referenced, hash);
    }
}

fn add_path_asset_reference(referenced: &mut BTreeSet<String>, path: &str) {
    let mut parts = path.split('/');
    if !matches!(parts.next(), Some("assets" | "covers")) {
        return;
    }
    let Some(name) = parts.next() else {
        return;
    };
    if parts.next().is_some() {
        return;
    }
    let hash = name.split_once('.').map_or(name, |(hash, _)| hash);
    add_valid_asset_hash(referenced, hash);
}

fn add_valid_asset_hash(referenced: &mut BTreeSet<String>, hash: &str) {
    if hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        referenced.insert(hash.to_owned());
    }
}

fn collect_covers(
    backend: &Backend,
    data: &Data,
    categories: &[String],
    attachments: &mut Attachments,
) -> Result<()> {
    if !selected(categories, "covers") {
        return Ok(());
    }
    let mut paths = BTreeSet::new();
    for table in ["games", "collections"] {
        for row in data.tables.get(table).into_iter().flatten() {
            if let Some(path) = row.get("cover_path").and_then(Value::as_str) {
                if !path.is_empty() {
                    paths.insert(path.to_owned());
                }
            }
        }
    }
    for row in data.tables.get("metadata_records").into_iter().flatten() {
        if row.get("field_name").and_then(Value::as_str) != Some("cover_path") {
            continue;
        }
        if let Some(path) = row
            .get("value_json")
            .and_then(Value::as_str)
            .and_then(|value| serde_json::from_str::<String>(value).ok())
        {
            paths.insert(path);
        }
    }
    paths.extend(custom_artwork_paths(data)?);
    paths.extend(data.collection_covers.values().flatten().cloned());
    for path in paths {
        attachments.add(
            path.clone(),
            managed_path(backend, &path)?,
            None,
            AttachmentKind::Cover,
        )?;
    }
    Ok(())
}

fn collect_fonts(
    backend: &Backend,
    data: &Data,
    categories: &[String],
    attachments: &mut Attachments,
) -> Result<()> {
    if !selected(categories, "fonts") {
        return Ok(());
    }
    for row in data.tables.get("settings").into_iter().flatten() {
        if row.get("key").and_then(Value::as_str) != Some(super::super::fonts::KEY) {
            continue;
        }
        let library: Vec<super::super::fonts::FontEntry> = row
            .get("value_json")
            .and_then(Value::as_str)
            .and_then(|value| serde_json::from_str(value).ok())
            .ok_or_else(|| invalid("字体库记录无效。"))?;
        for font in library {
            if !super::super::fonts::valid_filename(&font.filename) {
                return Err(invalid("字体缓存名称无效。"));
            }
            let name = format!("fonts/{}", font.filename);
            attachments.add(
                name.clone(),
                managed_path(backend, &name)?,
                None,
                AttachmentKind::Font,
            )?;
        }
    }
    Ok(())
}

fn captured_assets(data: &Data) -> Result<BTreeMap<String, CapturedAsset>> {
    let mut result = BTreeMap::new();
    for row in data.tables.get("assets").into_iter().flatten() {
        let sha256 = row
            .get("sha256")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("受管资源哈希无效。"))?;
        if !crate::database::assets::valid_sha256(sha256) {
            return Err(invalid("受管资源哈希无效。"));
        }
        let relative_path = row
            .get("managed_relative_path")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("受管资源路径无效。"))?;
        if !crate::database::assets::valid_relative_path(relative_path) {
            return Err(invalid("受管资源路径无效。"));
        }
        let size_bytes = row
            .get("size_bytes")
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid("受管资源大小无效。"))?;
        let media_type = row
            .get("media_type")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("受管资源类型无效。"))?;
        let asset = CapturedAsset {
            sha256: sha256.to_owned(),
            relative_path: relative_path.to_owned(),
            size_bytes,
            media_type: media_type.to_owned(),
        };
        if result.insert(sha256.to_owned(), asset).is_some() {
            return Err(invalid("受管资源哈希重复。"));
        }
    }
    Ok(result)
}

fn verified_asset_source(
    backend: &Backend,
    asset: &CapturedAsset,
    policy: DiskBackupPolicy,
    failure: &'static str,
) -> Result<(PathBuf, FileStamp)> {
    let path = backend
        .assets
        .resolve(&asset.relative_path)
        .map_err(|_| invalid(failure))?;
    if fs::metadata(&path).map_err(|_| invalid(failure))?.len() > policy.archive.max_file_bytes {
        return Err(invalid(failure));
    }
    let actual = backend
        .assets
        .verify(&asset.relative_path, &asset.sha256)
        .map_err(|_| invalid(failure))?;
    let stamp = FileStamp {
        size_bytes: actual.size_bytes,
        sha256: actual.sha256,
    };
    if stamp.size_bytes != asset.size_bytes {
        return Err(invalid(failure));
    }
    Ok((path, stamp))
}

fn screenshot_extension(path: &Path, media_type: &str) -> Result<String> {
    let by_media_type = match media_type {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/webp" => Some("webp"),
        "image/gif" => Some("gif"),
        _ => None,
    };
    if let Some(extension) = by_media_type {
        return Ok(extension.into());
    }
    if let Some(extension) = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|value| ["png", "jpg", "jpeg", "webp", "gif"].contains(&value.as_str()))
    {
        return Ok(extension);
    }
    Err(invalid("截图类型无效。"))
}

fn asset_binding(row: &BTreeMap<String, Value>) -> Result<Option<&str>> {
    match row.get("asset_sha256") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if value.is_empty() => Ok(None),
        Some(Value::String(value)) => Ok(Some(value)),
        Some(_) => Err(invalid("受管资源绑定字段无效。")),
    }
}

fn collect_screenshots(
    backend: &Backend,
    data: &mut Data,
    categories: &[String],
    policy: DiskBackupPolicy,
    attachments: &mut Attachments,
) -> Result<()> {
    if !selected(categories, "screenshots") {
        return Ok(());
    }
    let assets = captured_assets(data)?;
    for row in data.tables.get_mut("screenshots").into_iter().flatten() {
        let raw = row
            .get("absolute_path")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let binding = asset_binding(row)?.map(str::to_owned);
        let original = Path::new(&raw);
        let (source, extension, stamp) = if let Some(binding) = binding.as_deref() {
            let asset = assets
                .get(binding)
                .ok_or_else(|| invalid("截图受管资源登记缺失。"))?;
            if asset.sha256.as_str() != binding {
                return Err(invalid("截图受管资源哈希不一致。"));
            }
            let (source, stamp) =
                verified_asset_source(backend, asset, policy, "截图受管副本缺失或校验失败。")?;
            (
                source,
                screenshot_extension(original, &asset.media_type)?,
                stamp,
            )
        } else {
            let extension = screenshot_extension(original, "")?;
            if fs::metadata(original)
                .map_err(|_| invalid("截图文件缺失。"))?
                .len()
                > MAX_IMAGE_BYTES.min(policy.archive.max_file_bytes)
            {
                return Err(invalid("截图超过允许的大小限制。"));
            }
            let stamp = files::digest(original, policy.archive.max_file_bytes)?;
            (
                original.to_path_buf(),
                extension,
                FileStamp {
                    size_bytes: stamp.size_bytes,
                    sha256: stamp.sha256,
                },
            )
        };
        if stamp.size_bytes > MAX_IMAGE_BYTES.min(policy.archive.max_file_bytes) {
            return Err(invalid("截图超过允许的大小限制。"));
        }
        let name = format!("{SCREENSHOT_PREFIX}{}.{extension}", stamp.sha256);
        attachments.add(
            name.clone(),
            source,
            Some(stamp),
            AttachmentKind::Screenshot,
        )?;
        row.insert("absolute_path".into(), Value::String(name));
        row.insert("thumbnail_path".into(), Value::Null);
    }
    Ok(())
}

fn collect_save_archives(
    backend: &Backend,
    data: &Data,
    categories: &[String],
    policy: DiskBackupPolicy,
    attachments: &mut Attachments,
) -> Result<()> {
    if !selected(categories, "save_archives") {
        return Ok(());
    }
    let assets = captured_assets(data)?;
    for row in data.tables.get("save_snapshots").into_iter().flatten() {
        let profile = row
            .get("profile_id")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("历史存档归属无效。"))?;
        let snapshot = row
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("历史存档标识无效。"))?;
        let sha256 = row
            .get("sha256")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("历史存档哈希无效。"))?;
        let size_bytes = row
            .get("size_bytes")
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid("历史存档大小无效。"))?;
        let binding = asset_binding(row)?;
        if binding.is_some_and(|value| value != sha256) {
            return Err(invalid("历史存档受管资源哈希不一致。"));
        }
        let managed = if let Some(binding) = binding {
            Some(
                assets
                    .get(binding)
                    .ok_or_else(|| invalid("历史存档受管资源登记缺失。"))?,
            )
        } else {
            assets.values().find(|asset| asset.sha256 == sha256)
        };
        let (source, stamp) = if let Some(asset) = managed {
            verified_asset_source(backend, asset, policy, "历史存档受管副本缺失或校验失败。")?
        } else {
            let raw = row
                .get("archive_path")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("历史存档路径无效。"))?;
            let candidate = if Path::new(raw).is_absolute() {
                PathBuf::from(raw)
            } else {
                backend.data_directory.join(raw)
            };
            let candidate = candidate
                .canonicalize()
                .map_err(|_| invalid("历史存档不在软件数据目录中。"))?;
            let data_root = backend
                .data_directory
                .canonicalize()
                .map_err(|_| invalid("软件数据目录无法访问。"))?;
            let relative = candidate
                .strip_prefix(data_root)
                .map_err(|_| invalid("历史存档不在软件数据目录中。"))?
                .to_str()
                .ok_or_else(|| invalid("历史存档路径编码无效。"))?
                .replace('\\', "/");
            files::ancestors(&candidate)?;
            if !relative.starts_with(SAVE_PREFIX) || !files::valid_name(&relative) {
                return Err(invalid("历史存档路径边界无效。"));
            }
            let digest = files::digest(&candidate, policy.archive.max_file_bytes)?;
            (
                candidate,
                FileStamp {
                    size_bytes: digest.size_bytes,
                    sha256: digest.sha256,
                },
            )
        };
        let expected = row_stamp(sha256, size_bytes)?;
        if stamp != expected {
            return Err(invalid("历史存档内容与登记信息不一致。"));
        }
        let relative = format!("{SAVE_PREFIX}{profile}/{snapshot}.zip");
        if !files::valid_name(&relative) {
            return Err(invalid("历史存档路径边界无效。"));
        }
        attachments.add(
            relative.clone(),
            source,
            Some(stamp),
            AttachmentKind::SaveArchive,
        )?;
    }
    Ok(())
}

fn collect_current_saves(
    backend: &Backend,
    data: &mut Data,
    categories: &[String],
    policy: DiskBackupPolicy,
    attachments: &mut Attachments,
) -> Result<(BTreeMap<String, CurrentSave>, BTreeMap<String, String>)> {
    let mut captures = BTreeMap::new();
    let mut paths = BTreeMap::new();
    if !selected(categories, "current_saves") {
        return Ok((captures, paths));
    }
    for row in data.tables.get_mut("save_profiles").into_iter().flatten() {
        let profile = row
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("存档配置无效。"))?
            .to_owned();
        let game = row
            .get("game_id")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("存档游戏归属无效。"))?
            .to_owned();
        let source_path = row
            .get("source_path")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("存档路径无效。"))?
            .to_owned();
        if backend.database()?.has_open_session(&game)? {
            return Err(invalid("实际存档备份请先关闭游戏。"));
        }
        let configured = backend.database()?.save_profile(&profile)?;
        if !source_path.starts_with("portable-save/")
            && !same_directory(&source_path, &configured.source_path)
        {
            return Err(invalid("备份期间存档配置发生变化。"));
        }
        if selected(categories, "device_config") {
            row.insert(
                "source_path".into(),
                Value::String(configured.source_path.clone()),
            );
        }
        let root = super::super::saves::checked_source(backend, &configured)?;
        if root.starts_with(&backend.data_directory) || backend.data_directory.starts_with(&root) {
            return Err(invalid("存档目录与软件数据目录重叠。"));
        }
        let before = tree_manifest(&root, policy)?;
        for (name, stamp) in &before {
            attachments.add(
                format!("{CURRENT_SAVE_PREFIX}{profile}/{name}"),
                root.join(name),
                Some(FileStamp {
                    size_bytes: stamp.size_bytes,
                    sha256: stamp.sha256.clone(),
                }),
                AttachmentKind::CurrentSave,
            )?;
        }
        if backend.database()?.has_open_session(&game)? || tree_manifest(&root, policy)? != before {
            return Err(invalid("备份期间实际存档发生改变。"));
        }
        captures.insert(
            profile.clone(),
            CurrentSave {
                root,
                manifest: before,
                source_path: configured.source_path.clone(),
            },
        );
        paths.insert(profile, configured.source_path);
    }
    Ok((captures, paths))
}

fn same_directory(left: &str, right: &str) -> bool {
    left == right
        || Path::new(left)
            .canonicalize()
            .ok()
            .zip(Path::new(right).canonicalize().ok())
            .is_some_and(|(left, right)| left == right)
}

fn tree_manifest(root: &Path, policy: DiskBackupPolicy) -> Result<saves::types::Manifest> {
    files::ancestors(root)?;
    let mut result = saves::types::Manifest::new();
    let mut pending = vec![(root.to_owned(), 0usize)];
    let mut entries = 0usize;
    let mut total = 0u64;
    while let Some((directory, depth)) = pending.pop() {
        files::plain(&directory)?;
        for entry in fs::read_dir(directory).map_err(io)? {
            let path = entry.map_err(io)?.path();
            files::plain(&path)?;
            entries = entries
                .checked_add(1)
                .ok_or_else(|| invalid("实际存档条目数量溢出。"))?;
            if entries > policy.archive.max_entries || depth >= MAX_TREE_DEPTH {
                return Err(invalid("实际存档条目或目录深度超过限制。"));
            }
            let metadata = fs::symlink_metadata(&path).map_err(io)?;
            if metadata.is_dir() {
                pending.push((path, depth + 1));
                continue;
            }
            if !metadata.is_file() {
                return Err(invalid("实际存档包含不支持的特殊文件。"));
            }
            let name = path
                .strip_prefix(root)
                .map_err(io)?
                .to_str()
                .ok_or_else(|| invalid("实际存档文件名编码不受支持。"))?
                .replace('\\', "/");
            if !files::valid_name(&name)
                || result
                    .keys()
                    .any(|existing| existing.eq_ignore_ascii_case(&name))
            {
                return Err(invalid("实际存档包含不安全文件名或大小写冲突。"));
            }
            let stamp = backup_archive::stamp_entries(
                [backup_archive::Entry::file(&name, &path)],
                policy.archive,
            )?
            .remove(&name)
            .ok_or_else(|| invalid("实际存档校验失败。"))?;
            total = total
                .checked_add(stamp.size_bytes)
                .ok_or_else(|| invalid("实际存档大小溢出。"))?;
            if total > policy.archive.max_total_bytes {
                return Err(invalid("实际存档总大小超过限制。"));
            }
            result.insert(
                name,
                FileStamp {
                    size_bytes: stamp.size_bytes,
                    sha256: stamp.sha256,
                },
            );
        }
    }
    Ok(result)
}

fn write_package_locked(
    backend: &Backend,
    mut package: DiskPackage,
    destination: &Path,
    policy: DiskBackupPolicy,
) -> Result<Backup> {
    policy.validate()?;
    if package.manifest.version != FORMAT_VERSION {
        return Err(invalid("磁盘备份清单版本无效。"));
    }
    let data_bytes = serde_json::to_vec(&package.data).map_err(io)?;
    if data_bytes.len() as u64 > policy.max_json_bytes {
        return Err(invalid("备份数据 JSON 超过允许的大小限制。"));
    }
    let mut initial = Vec::with_capacity(package.attachments.len() + 1);
    initial.push(backup_archive::Entry::bytes(DATA_NAME, &data_bytes));
    for (name, path) in &package.attachments {
        initial.push(backup_archive::Entry::file(name, path));
    }
    let stamps = backup_archive::stamp_entries(initial, policy.archive)?;
    let checked_stamps = stamps
        .iter()
        .map(|(name, stamp)| {
            (
                name.clone(),
                FileStamp {
                    size_bytes: stamp.size_bytes,
                    sha256: stamp.sha256.clone(),
                },
            )
        })
        .collect::<BTreeMap<_, _>>();
    package.manifest.files = checked_stamps.clone();
    package.manifest.file_count =
        u64::try_from(stamps.len()).map_err(|_| invalid("备份附件数量超出范围。"))?;
    package.manifest.total_bytes = stamps.values().try_fold(0u64, |total, stamp| {
        total
            .checked_add(stamp.size_bytes)
            .ok_or_else(|| invalid("备份附件总大小溢出。"))
    })?;
    validate_source_contents(&package, &stamps, policy)?;
    if package.manifest.files != checked_stamps {
        return Err(invalid("备份清单与附件校验结果不一致。"));
    }

    let manifest_bytes = serde_json::to_vec(&package.manifest).map_err(io)?;
    if manifest_bytes.len() as u64 > policy.max_json_bytes {
        return Err(invalid("备份清单 JSON 超过允许的大小限制。"));
    }
    let mut entries = Vec::with_capacity(package.attachments.len() + 2);
    entries.push(backup_archive::Entry::bytes_checked(
        DATA_NAME,
        &data_bytes,
        stamps[DATA_NAME].clone(),
    ));
    for (name, path) in &package.attachments {
        entries.push(backup_archive::Entry::file_checked(
            name,
            path,
            stamps[name].clone(),
        ));
    }
    entries.push(backup_archive::Entry::bytes(MANIFEST_NAME, &manifest_bytes));
    let parent = destination
        .parent()
        .filter(|value| !value.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    files::plain(parent)?;
    if !fs::metadata(parent).map_err(io)?.is_dir() {
        return Err(invalid("备份发布目录不存在。"));
    }
    let staging = parent.join(format!(".nekobox-gmbak-staging-{}.partial", id()));
    let result = (|| -> Result<backup_archive::ArchiveInfo> {
        let archive = backup_archive::write_archive(&staging, entries, policy.archive)?;
        if archive.size_bytes > policy.max_archive_bytes {
            return Err(invalid("备份包超过允许的文件大小限制。"));
        }
        verify_current_saves(backend, &package, policy)?;
        backup_archive::publish_verified_archive(&staging, destination)?;
        Ok(archive)
    })();
    let archive = match result {
        Ok(archive) => archive,
        Err(error) => {
            let _ = fs::remove_file(&staging);
            return Err(error);
        }
    };

    backup_from_manifest(&package.manifest, destination, &archive)
}

fn backup_from_manifest(
    manifest: &Manifest,
    path: &Path,
    archive: &backup_archive::ArchiveInfo,
) -> Result<Backup> {
    Ok(Backup {
        backup_id: manifest.backup_id.clone(),
        path: path_text(path)?,
        created_at: manifest.created_at.clone(),
        reason: manifest.reason.clone(),
        size_bytes: archive.size_bytes,
        sha256: archive.sha256.clone(),
        categories: manifest.categories.clone(),
        encrypted: false,
        mode: manifest.mode,
        file_count: manifest.file_count,
        total_bytes: manifest.total_bytes,
    })
}

fn verify_current_saves(
    backend: &Backend,
    package: &DiskPackage,
    policy: DiskBackupPolicy,
) -> Result<()> {
    for (profile, current) in &package.current_saves {
        let configured = backend
            .database()?
            .save_profile(profile)
            .map_err(|_| invalid("实际存档配置已发生变化。"))?;
        if configured.source_path != current.source_path
            || backend.database()?.has_open_session(&configured.game_id)?
            || tree_manifest(&current.root, policy)? != current.manifest
        {
            return Err(invalid("备份完成前实际存档发生变化，备份未发布。"));
        }
    }
    Ok(())
}

fn validate_source_contents(
    package: &DiskPackage,
    stamps: &BTreeMap<String, backup_archive::FileStamp>,
    policy: DiskBackupPolicy,
) -> Result<()> {
    for (name, path) in &package.attachments {
        let stamp = stamps
            .get(name)
            .ok_or_else(|| invalid("备份附件缺少校验信息。"))?;
        let expected = package.expected.get(name);
        let checked = FileStamp {
            size_bytes: stamp.size_bytes,
            sha256: stamp.sha256.clone(),
        };
        if expected.is_some_and(|expected| expected != &checked) {
            return Err(invalid("备份附件在读取期间发生变化。"));
        }
        let kind = package
            .kinds
            .get(name)
            .ok_or_else(|| invalid("备份附件类型未知。"))?;
        validate_attachment(*kind, name, path, &checked, policy)?;
    }
    Ok(())
}

fn validate_attachment(
    kind: AttachmentKind,
    name: &str,
    path: &Path,
    stamp: &FileStamp,
    policy: DiskBackupPolicy,
) -> Result<()> {
    match kind {
        AttachmentKind::Cover | AttachmentKind::Screenshot => validate_image(name, path, stamp),
        AttachmentKind::Font => validate_font(name, path, stamp),
        AttachmentKind::SaveArchive => {
            validate_save_archive(path, stamp, policy)?;
            Ok(())
        }
        AttachmentKind::Asset | AttachmentKind::CurrentSave => Ok(()),
    }
}

fn validate_image(name: &str, path: &Path, stamp: &FileStamp) -> Result<()> {
    let filename = Path::new(name)
        .file_stem()
        .and_then(|value| value.to_str())
        .ok_or_else(|| invalid("图片文件名无效。"))?;
    if filename != stamp.sha256 || stamp.size_bytes > MAX_IMAGE_BYTES {
        return Err(invalid("图片哈希或大小无效。"));
    }
    let reader = image::ImageReader::open(path)
        .map_err(|_| invalid("图片内容无法读取。"))?
        .with_guessed_format()
        .map_err(|_| invalid("图片格式无法识别。"))?;
    let (width, height) = reader
        .into_dimensions()
        .map_err(|_| invalid("图片内容无效。"))?;
    if width == 0 || height == 0 {
        return Err(invalid("图片尺寸无效。"));
    }
    Ok(())
}

fn validate_font(name: &str, path: &Path, stamp: &FileStamp) -> Result<()> {
    let filename = name
        .strip_prefix("fonts/")
        .ok_or_else(|| invalid("字体附件路径无效。"))?;
    if !super::super::fonts::valid_filename(filename)
        || stamp.size_bytes > MAX_FONT_BYTES
        || filename.split('.').next() != Some(stamp.sha256.as_str())
    {
        return Err(invalid("字体附件哈希或大小无效。"));
    }
    let bytes = read_bounded(path, MAX_FONT_BYTES)?;
    ttf_parser::Face::parse(&bytes, 0).map_err(|_| invalid("字体附件内容无效。"))?;
    Ok(())
}

fn validate_save_archive(
    path: &Path,
    stamp: &FileStamp,
    policy: DiskBackupPolicy,
) -> Result<usize> {
    if stamp.size_bytes > policy.archive.max_file_bytes {
        return Err(invalid("历史存档包超过文件大小限制。"));
    }
    let mut archive = ZipArchive::new(File::open(path).map_err(io)?)
        .map_err(|_| invalid("历史存档 ZIP 格式无效。"))?;
    if archive.len() > policy.archive.max_entries {
        return Err(invalid("历史存档 ZIP 条目过多。"));
    }
    let mut names = HashSet::new();
    let mut total = 0u64;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|_| invalid("历史存档 ZIP 已损坏。"))?;
        if entry.is_dir()
            || entry.is_symlink()
            || !files::valid_name(entry.name())
            || !names.insert(entry.name().to_ascii_lowercase())
        {
            return Err(invalid("历史存档 ZIP 包含不安全条目。"));
        }
        let digest = files::digest_reader(&mut entry, policy.archive.max_file_bytes)?;
        total = total
            .checked_add(digest.size_bytes)
            .ok_or_else(|| invalid("历史存档 ZIP 展开大小溢出。"))?;
        if total > policy.archive.max_total_bytes {
            return Err(invalid("历史存档 ZIP 展开大小超过限制。"));
        }
    }
    Ok(archive.len())
}

pub fn preflight_disk(
    backend: &Backend,
    archive_path: &Path,
    policy: DiskBackupPolicy,
) -> Result<PreparedBackup> {
    policy.validate()?;
    files::ancestors(archive_path)?;
    let metadata = fs::metadata(archive_path).map_err(io)?;
    if !metadata.is_file() || metadata.len() > policy.max_archive_bytes {
        return Err(invalid("备份包不存在或超过允许的文件大小限制。"));
    }
    let verified = backup_archive::verify_archive(archive_path, policy.archive)?;
    let root = stage_root(backend)?;
    let destination = root.join(id());
    let extracted = backup_archive::extract_to_staging(
        archive_path,
        &destination,
        Some(&verified),
        policy.archive,
    )?;
    let stage = StageDirectory::new(destination);
    let manifest_bytes = read_json(stage.path().join(MANIFEST_NAME), policy.max_json_bytes)?;
    let manifest: Manifest =
        serde_json::from_slice(&manifest_bytes).map_err(|_| invalid("备份清单无效。"))?;
    let data_bytes = read_json(stage.path().join(DATA_NAME), policy.max_json_bytes)?;
    let data: Data = serde_json::from_slice(&data_bytes).map_err(|_| invalid("备份记录无效。"))?;
    validate_manifest(&manifest, &extracted)?;
    validate_disk_contents(stage.path(), &manifest, &data, &extracted, policy)?;

    let mut attachments = BTreeMap::new();
    for name in manifest.files.keys() {
        if name == DATA_NAME {
            continue;
        }
        let path = stage.path().join(name);
        files::ancestors(&path)?;
        attachments.insert(name.clone(), path);
    }
    Ok(PreparedBackup {
        manifest,
        data,
        attachments,
        archive: extracted,
        stage,
    })
}

/// Verify a package already downloaded to disk, consume its staging preview,
/// and return the backup descriptor used by history/UI. Verification and
/// extraction are streaming; only bounded JSON is loaded.
pub fn preflight_downloaded_disk(
    backend: &Backend,
    archive_path: &Path,
    policy: DiskBackupPolicy,
) -> Result<PreflightedDownload> {
    let prepared = preflight_disk(backend, archive_path, policy)?;
    let backup = backup_from_manifest(&prepared.manifest, archive_path, &prepared.archive)?;
    drop(prepared);
    Ok(PreflightedDownload { backup })
}

fn validate_manifest(manifest: &Manifest, archive: &backup_archive::ArchiveInfo) -> Result<()> {
    if !(MIN_DISK_FORMAT_VERSION..=FORMAT_VERSION).contains(&manifest.version)
        || !(1..=crate::database::SCHEMA_VERSION).contains(&manifest.schema_version)
        || uuid::Uuid::parse_str(&manifest.backup_id).is_err()
        || chrono::DateTime::parse_from_rfc3339(&manifest.created_at).is_err()
    {
        return Err(invalid("备份版本或标识不兼容。"));
    }
    super::categories(&manifest.categories)?;
    if selected(&manifest.categories, "credentials") {
        return Err(invalid("v2/v3 磁盘备份不能包含凭据类别。"));
    }
    if manifest.complete != manifest.missing_items.is_empty() {
        return Err(invalid("备份完整性状态不一致。"));
    }
    let total = manifest.files.values().try_fold(0u64, |total, stamp| {
        total
            .checked_add(stamp.size_bytes)
            .ok_or_else(|| invalid("备份清单大小统计溢出。"))
    })?;
    if manifest.file_count != manifest.files.len() as u64 || manifest.total_bytes != total {
        return Err(invalid("备份清单数量或大小统计不一致。"));
    }
    let mut expected = archive.entries.clone();
    expected
        .remove(MANIFEST_NAME)
        .ok_or_else(|| invalid("备份缺少清单文件。"))?;
    let expected = expected
        .into_iter()
        .map(|(name, stamp)| {
            (
                name,
                FileStamp {
                    size_bytes: stamp.size_bytes,
                    sha256: stamp.sha256,
                },
            )
        })
        .collect::<BTreeMap<_, _>>();
    if expected != manifest.files {
        return Err(invalid("备份附件完整性清单不一致。"));
    }
    if !manifest.files.contains_key(DATA_NAME) {
        return Err(invalid("备份缺少数据文件登记。"));
    }
    Ok(())
}

fn validate_disk_contents(
    root: &Path,
    manifest: &Manifest,
    data: &Data,
    archive: &backup_archive::ArchiveInfo,
    policy: DiskBackupPolicy,
) -> Result<()> {
    for (name, stamp) in &manifest.files {
        if !allowed_attachment(name, &manifest.categories, data) {
            return Err(invalid("备份附件超出所选类别。"));
        }
        if name != DATA_NAME {
            let path = root.join(name);
            validate_attachment(kind_for_name(name)?, name, &path, stamp, policy)?;
        }
    }
    validate_data_references(root, manifest, data, archive, policy)?;
    validate_persistent_settings(data)?;
    let mut check = Database::in_memory()?;
    check.restore_application_data(data, &manifest.categories)?;
    Ok(())
}

fn validate_data_references(
    root: &Path,
    manifest: &Manifest,
    data: &Data,
    archive: &backup_archive::ArchiveInfo,
    policy: DiskBackupPolicy,
) -> Result<()> {
    let require = |name: &str| -> Result<&FileStamp> {
        manifest
            .files
            .get(name)
            .ok_or_else(|| invalid("备份引用的附件缺失。"))
    };
    if selected(&manifest.categories, "covers") {
        for path in custom_artwork_paths(data)? {
            validate_cover_reference(root, &path, require(&path)?, policy)?;
        }
        for path in data.collection_covers.values().flatten() {
            validate_cover_reference(root, path, require(path)?, policy)?;
        }
        for table in ["games", "collections"] {
            for row in data.tables.get(table).into_iter().flatten() {
                if let Some(path) = row.get("cover_path").and_then(Value::as_str) {
                    if !path.is_empty() {
                        validate_cover_reference(root, path, require(path)?, policy)?;
                    }
                }
            }
        }
        for row in data.tables.get("metadata_records").into_iter().flatten() {
            if row.get("field_name").and_then(Value::as_str) == Some("cover_path") {
                let path = row
                    .get("value_json")
                    .and_then(Value::as_str)
                    .and_then(|value| serde_json::from_str::<String>(value).ok())
                    .ok_or_else(|| invalid("资料封面引用无效。"))?;
                validate_cover_reference(root, &path, require(&path)?, policy)?;
            }
        }
    }
    for row in data.tables.get("assets").into_iter().flatten() {
        let path = row
            .get("managed_relative_path")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("资源登记路径无效。"))?;
        let sha256 = row
            .get("sha256")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("资源登记哈希无效。"))?;
        let size_bytes = row
            .get("size_bytes")
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid("资源登记大小无效。"))?;
        let Some(stamp) = manifest.files.get(path) else {
            if supplemental_asset_missing_is_declared(manifest, data, sha256, path) {
                continue;
            }
            return Err(invalid("备份引用的附件缺失。"));
        };
        if stamp != &row_stamp(sha256, size_bytes)? {
            return Err(invalid("资源登记与备份内容不一致。"));
        }
    }
    if selected(&manifest.categories, "screenshots") {
        for row in data.tables.get("screenshots").into_iter().flatten() {
            let path = row
                .get("absolute_path")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("截图附件路径缺失。"))?;
            if !path.starts_with(SCREENSHOT_PREFIX) || !root.join(path).is_file() {
                return Err(invalid("截图附件缺失。"));
            }
            require(path)?;
        }
    }
    if selected(&manifest.categories, "fonts") {
        for row in data.tables.get("settings").into_iter().flatten() {
            if row.get("key").and_then(Value::as_str) != Some(super::super::fonts::KEY) {
                continue;
            }
            let library: Vec<super::super::fonts::FontEntry> = row
                .get("value_json")
                .and_then(Value::as_str)
                .and_then(|value| serde_json::from_str(value).ok())
                .ok_or_else(|| invalid("字体库记录无效。"))?;
            for font in library {
                let name = format!("fonts/{}", font.filename);
                let stamp = require(&name)?;
                if stamp.size_bytes != font.size_bytes || !root.join(&name).is_file() {
                    return Err(invalid("字体附件与登记信息不一致。"));
                }
            }
        }
    }
    if selected(&manifest.categories, "save_archives") {
        for row in data.tables.get("save_snapshots").into_iter().flatten() {
            let profile = row
                .get("profile_id")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("存档归属无效。"))?;
            let snapshot = row
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("存档标识无效。"))?;
            uuid::Uuid::parse_str(profile)
                .and_then(|_| uuid::Uuid::parse_str(snapshot))
                .map_err(|_| invalid("存档标识不是合法 UUID。"))?;
            let name = format!("{SAVE_PREFIX}{profile}/{snapshot}.zip");
            let stamp = require(&name)?;
            let sha256 = row
                .get("sha256")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("历史存档哈希无效。"))?;
            let size = row
                .get("size_bytes")
                .and_then(Value::as_u64)
                .ok_or_else(|| invalid("历史存档大小无效。"))?;
            if stamp != &row_stamp(sha256, size)? {
                return Err(invalid("历史存档登记与附件不一致。"));
            }
            let count = validate_save_archive(&root.join(name), stamp, policy)?;
            if row.get("file_count").and_then(Value::as_u64) != Some(count as u64) {
                return Err(invalid("历史存档文件数量不一致。"));
            }
        }
    }
    validate_archive_assets_references(root, manifest, data, archive)?;
    Ok(())
}

fn validate_cover_reference(
    root: &Path,
    name: &str,
    stamp: &FileStamp,
    policy: DiskBackupPolicy,
) -> Result<()> {
    let path = root.join(name);
    if !path.is_file() {
        return Err(invalid("封面附件缺失。"));
    }
    validate_attachment(AttachmentKind::Cover, name, &path, stamp, policy)
}

fn validate_archive_assets_references(
    _root: &Path,
    manifest: &Manifest,
    data: &Data,
    archive: &backup_archive::ArchiveInfo,
) -> Result<()> {
    for name in manifest.files.keys() {
        if name == DATA_NAME {
            continue;
        }
        if !archive.entries.contains_key(name) {
            return Err(invalid("备份附件索引缺失。"));
        }
    }
    if selected(&manifest.categories, "current_saves") {
        for row in data.tables.get("save_profiles").into_iter().flatten() {
            let profile = row
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("实际存档配置无效。"))?;
            if !manifest.current_save_paths.contains_key(profile) {
                return Err(invalid("实际存档配置缺少恢复路径。"));
            }
            if row.get("source_path").and_then(Value::as_str)
                != manifest.current_save_paths.get(profile).map(String::as_str)
            {
                return Err(invalid("实际存档配置路径与清单不一致。"));
            }
        }
        for (name, stamp) in &manifest.files {
            let Some(relative) = name.strip_prefix(CURRENT_SAVE_PREFIX) else {
                continue;
            };
            let (profile, path) = relative
                .split_once('/')
                .ok_or_else(|| invalid("实际存档附件归属无效。"))?;
            if !manifest.current_save_paths.contains_key(profile) || !files::valid_name(path) {
                return Err(invalid("实际存档附件缺少配置归属。"));
            }
            if stamp.size_bytes > manifest.total_bytes {
                return Err(invalid("实际存档附件大小统计无效。"));
            }
        }
    }
    Ok(())
}

pub fn restore_assets_from_disk(
    backend: &Backend,
    prepared: &mut PreparedBackup,
    chosen: &[String],
) -> Result<()> {
    super::categories(chosen)?;
    if chosen
        .iter()
        .any(|category| !prepared.manifest.categories.contains(category))
    {
        return Err(invalid("恢复类别超出备份内容。"));
    }
    if !selected(chosen, "covers") {
        strip_custom_artwork(&mut prepared.data)?;
    }
    for (name, source) in &prepared.attachments {
        if name.starts_with(CURRENT_SAVE_PREFIX) {
            continue;
        }
        let kind = kind_for_name(name)?;
        let Some(category) = disk_attachment_category(kind, name, &prepared.data, chosen) else {
            continue;
        };
        debug_assert!(selected(chosen, category));
        let stamp = prepared
            .manifest
            .files
            .get(name)
            .ok_or_else(|| invalid("恢复附件缺少完整性信息。"))?;
        let destination = managed_destination(backend, name)?;
        publish_attachment(source, &destination, stamp)?;
    }
    if selected(chosen, "supplemental_data") {
        for row in prepared.data.tables.get_mut("assets").into_iter().flatten() {
            let path = row
                .get("managed_relative_path")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("资源登记路径无效。"))?;
            let sha256 = row
                .get("sha256")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("资源登记哈希无效。"))?;
            let availability = match backend.assets.verify(path, sha256) {
                Ok(_) => "available",
                Err(error) if error.0 == ErrorCode::NotFound => "missing",
                Err(error) => return Err(error),
            };
            row.insert("availability".into(), Value::String(availability.into()));
        }
    }
    if selected(chosen, "screenshots") {
        for row in prepared
            .data
            .tables
            .get_mut("screenshots")
            .into_iter()
            .flatten()
        {
            let relative = row
                .get("absolute_path")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("截图附件路径缺失。"))?;
            if !relative.starts_with(SCREENSHOT_PREFIX) {
                return Err(invalid("截图附件不受管理。"));
            }
            let path = backend.data_directory.join(relative);
            let absolute = path_text(&path)?;
            let thumbnail = super::super::thumbnails::generate(&backend.data_directory, &path)?;
            row.insert("absolute_path".into(), Value::String(absolute));
            row.insert("thumbnail_path".into(), Value::String(thumbnail));
        }
    }
    if selected(chosen, "save_archives") {
        for row in prepared
            .data
            .tables
            .get_mut("save_snapshots")
            .into_iter()
            .flatten()
        {
            let profile = row
                .get("profile_id")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("存档归属无效。"))?;
            let snapshot = row
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("存档标识无效。"))?;
            let relative = format!("{SAVE_PREFIX}{profile}/{snapshot}.zip");
            if !prepared.attachments.contains_key(&relative) {
                return Err(invalid("历史存档附件缺失。"));
            }
            row.insert(
                "archive_path".into(),
                Value::String(path_text(&backend.data_directory.join(relative))?),
            );
        }
    }
    Ok(())
}

pub fn new_attachment_plan(
    backend: &Backend,
    prepared: &PreparedBackup,
    chosen: &[String],
) -> Result<Vec<(String, u64, String)>> {
    let mut planned = Vec::new();
    for (name, stamp) in &prepared.manifest.files {
        if name == DATA_NAME || name.starts_with(CURRENT_SAVE_PREFIX) {
            continue;
        }
        let kind = kind_for_name(name)?;
        if disk_attachment_category(kind, name, &prepared.data, chosen).is_none() {
            continue;
        }
        if !backend.data_directory.join(name).exists() {
            planned.push((name.clone(), stamp.size_bytes, stamp.sha256.clone()));
        }
    }
    Ok(planned)
}

fn disk_attachment_category(
    kind: AttachmentKind,
    name: &str,
    data: &Data,
    chosen: &[String],
) -> Option<&'static str> {
    if registered_asset(data, name) {
        return [
            "assets",
            "covers",
            "screenshots",
            "save_archives",
            "supplemental_data",
        ]
        .into_iter()
        .find(|category| selected(chosen, category));
    }
    let category = match kind {
        AttachmentKind::Asset => "assets",
        AttachmentKind::Cover => "covers",
        AttachmentKind::Font => "fonts",
        AttachmentKind::Screenshot => "screenshots",
        AttachmentKind::SaveArchive => "save_archives",
        AttachmentKind::CurrentSave => "current_saves",
    };
    selected(chosen, category).then_some(category)
}

pub fn stage_current_save(
    prepared: &PreparedBackup,
    profile: &str,
    destination: &Path,
) -> Result<()> {
    if !prepared.manifest.current_save_paths.contains_key(profile) {
        return Err(invalid("实际存档配置不存在。"));
    }
    files::ancestors(destination)?;
    if !destination.is_dir() {
        return Err(invalid("实际存档暂存目录不存在。"));
    }
    let prefix = format!("{CURRENT_SAVE_PREFIX}{profile}/");
    for (name, source) in &prepared.attachments {
        let Some(relative) = name.strip_prefix(&prefix) else {
            continue;
        };
        if !files::valid_name(relative) {
            return Err(invalid("实际存档附件路径无效。"));
        }
        let target = destination.join(relative);
        let parent = target
            .parent()
            .ok_or_else(|| invalid("实际存档附件没有父目录。"))?;
        fs::create_dir_all(parent).map_err(io)?;
        files::ancestors(parent)?;
        let stamp = prepared
            .manifest
            .files
            .get(name)
            .ok_or_else(|| invalid("实际存档附件缺少完整性信息。"))?;
        publish_attachment(source, &target, stamp)?;
    }
    Ok(())
}

fn publish_attachment(source: &Path, destination: &Path, expected: &FileStamp) -> Result<()> {
    files::ancestors(source)?;
    let source_meta = fs::metadata(source).map_err(io)?;
    if !source_meta.is_file() || source_meta.len() != expected.size_bytes {
        return Err(invalid("附件暂存文件大小不一致。"));
    }
    let parent = destination
        .parent()
        .ok_or_else(|| invalid("附件目标路径无效。"))?;
    fs::create_dir_all(parent).map_err(io)?;
    files::ancestors(parent)?;
    if destination.exists() {
        files::plain(destination)?;
        if file_stamp(destination)? == *expected {
            return Ok(());
        }
        return Err(invalid("已有附件与备份不同，未覆盖。"));
    }
    let temporary = parent.join(format!(".nekobox-restore-{}.partial", id()));
    let result = (|| {
        let mut input = File::open(source).map_err(io)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(io)?;
        copy_with_limit(&mut input, &mut output, expected.size_bytes, Some(expected))?;
        output.sync_all().map_err(io)?;
        drop(output);
        if file_stamp(&temporary)? != *expected {
            return Err(invalid("附件复制后校验失败。"));
        }
        if destination.exists() {
            return Err(invalid("附件目标已被占用，未覆盖。"));
        }
        fs::rename(&temporary, destination).map_err(io)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn copy_with_limit(
    input: &mut impl Read,
    output: &mut impl Write,
    expected: u64,
    stamp: Option<&FileStamp>,
) -> Result<()> {
    let mut hash = stamp.map(|_| Sha256::new());
    let mut copied = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = input.read(&mut buffer).map_err(io)?;
        if read == 0 {
            break;
        }
        copied = copied
            .checked_add(read as u64)
            .ok_or_else(|| invalid("附件大小溢出。"))?;
        if copied > expected {
            return Err(invalid("附件实际大小超过登记值。"));
        }
        output.write_all(&buffer[..read]).map_err(io)?;
        if let Some(hash) = hash.as_mut() {
            hash.update(&buffer[..read]);
        }
    }
    if copied != expected {
        return Err(invalid("附件实际大小与登记值不一致。"));
    }
    if let (Some(hash), Some(stamp)) = (hash, stamp) {
        if format!("{:x}", hash.finalize()) != stamp.sha256 {
            return Err(invalid("附件复制校验失败。"));
        }
    }
    Ok(())
}

fn validate_capture_data(
    data: &Data,
    categories: &[String],
    current_saves: &BTreeMap<String, CurrentSave>,
) -> Result<()> {
    validate_persistent_settings(data)?;
    if current_saves.keys().any(|profile| {
        !data
            .tables
            .get("save_profiles")
            .into_iter()
            .flatten()
            .any(|row| row.get("id").and_then(Value::as_str) == Some(profile))
    }) {
        return Err(invalid("实际存档配置与快照不一致。"));
    }
    let mut check = Database::in_memory()?;
    check.restore_application_data(data, categories)?;
    Ok(())
}

fn validate_persistent_settings(data: &Data) -> Result<()> {
    for row in data.tables.get("settings").into_iter().flatten() {
        let key = row
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("设置键无效。"))?;
        let raw = row
            .get("value_json")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("设置数据类型无效。"))?;
        validate_persistent_setting(key, raw)?;
    }
    Ok(())
}

fn allowed_attachment(name: &str, categories: &[String], data: &Data) -> bool {
    name == DATA_NAME
        || registered_asset(data, name)
            && [
                "assets",
                "covers",
                "screenshots",
                "save_archives",
                "supplemental_data",
            ]
            .iter()
            .any(|category| selected(categories, category))
        || name.starts_with("covers/")
            && (selected(categories, "covers") || selected(categories, "assets"))
        || name
            .strip_prefix("fonts/")
            .is_some_and(super::super::fonts::valid_filename)
            && (selected(categories, "fonts") || selected(categories, "assets"))
        || name.starts_with(SCREENSHOT_PREFIX)
            && (selected(categories, "screenshots") || selected(categories, "assets"))
        || name.starts_with(SAVE_PREFIX)
            && (selected(categories, "save_archives") || selected(categories, "assets"))
        || name.starts_with(CURRENT_SAVE_PREFIX) && selected(categories, "current_saves")
}

fn supplemental_asset_missing_is_declared(
    manifest: &Manifest,
    data: &Data,
    sha256: &str,
    path: &str,
) -> bool {
    if manifest.complete {
        return false;
    }
    let mut expected = BTreeSet::new();
    record_missing_supplemental_assets(
        &mut expected,
        &supplemental_media_references(data),
        sha256,
        path,
    );
    !expected.is_empty()
        && expected
            .iter()
            .any(|item| manifest.missing_items.contains(item))
}

fn registered_asset(data: &Data, name: &str) -> bool {
    data.tables
        .get("assets")
        .into_iter()
        .flatten()
        .any(|row| row.get("managed_relative_path").and_then(Value::as_str) == Some(name))
}

fn kind_for_name(name: &str) -> Result<AttachmentKind> {
    if name.starts_with("covers/") {
        Ok(AttachmentKind::Cover)
    } else if name.starts_with("assets/") {
        Ok(AttachmentKind::Asset)
    } else if name.starts_with("fonts/") {
        Ok(AttachmentKind::Font)
    } else if name.starts_with(SCREENSHOT_PREFIX) {
        Ok(AttachmentKind::Screenshot)
    } else if name.starts_with(SAVE_PREFIX) {
        Ok(AttachmentKind::SaveArchive)
    } else if name.starts_with(CURRENT_SAVE_PREFIX) {
        Ok(AttachmentKind::CurrentSave)
    } else {
        Err(invalid("备份附件类型未知。"))
    }
}

fn managed_path(backend: &Backend, relative: &str) -> Result<PathBuf> {
    backend.assets.resolve(relative)
}

fn managed_destination(backend: &Backend, relative: &str) -> Result<PathBuf> {
    match backend.assets.resolve(relative) {
        Ok(path) => Ok(path),
        Err(error) if error.0 == ErrorCode::NotFound => {
            let parent = backend
                .data_directory
                .join(relative)
                .parent()
                .map(Path::to_owned)
                .ok_or_else(|| invalid("受管目标没有父目录。"))?;
            files::make_directory(&parent)?;
            backend.assets.resolve(relative)
        }
        Err(error) => Err(error),
    }
}

fn row_stamp(sha256: &str, size_bytes: u64) -> Result<FileStamp> {
    if sha256.len() != 64
        || !sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(invalid("资源哈希必须是 64 位小写 SHA-256。"));
    }
    Ok(FileStamp {
        size_bytes,
        sha256: sha256.to_owned(),
    })
}

fn read_json(path: PathBuf, max_bytes: u64) -> Result<Vec<u8>> {
    read_bounded(&path, max_bytes)
}

fn read_bounded(path: &Path, max_bytes: u64) -> Result<Vec<u8>> {
    files::ancestors(path)?;
    let metadata = fs::metadata(path).map_err(io)?;
    if !metadata.is_file() || metadata.len() > max_bytes {
        return Err(invalid("备份 JSON 或字体文件超过允许大小。"));
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(io)?
        .take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() as u64 > max_bytes {
        return Err(invalid("备份 JSON 或字体文件超过允许大小。"));
    }
    Ok(bytes)
}

fn file_stamp(path: &Path) -> Result<FileStamp> {
    let mut file = File::open(path).map_err(io)?;
    let mut hash = Sha256::new();
    let mut size_bytes = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(io)?;
        if read == 0 {
            break;
        }
        size_bytes = size_bytes
            .checked_add(read as u64)
            .ok_or_else(|| invalid("附件大小溢出。"))?;
        hash.update(&buffer[..read]);
    }
    Ok(FileStamp {
        size_bytes,
        sha256: format!("{:x}", hash.finalize()),
    })
}

fn stage_root(backend: &Backend) -> Result<PathBuf> {
    private_root(backend, STAGE_DIRECTORY)
}

fn private_root(backend: &Backend, name: &str) -> Result<PathBuf> {
    let path = backend.data_directory.join(name);
    files::make_directory(&path)?;
    files::plain(&path)?;
    let canonical = path
        .canonicalize()
        .map_err(|_| invalid("备份临时目录无法访问。"))?;
    if canonical.parent() != Some(backend.data_directory.as_path()) {
        return Err(invalid("备份临时目录越出软件数据目录。"));
    }
    set_private(&canonical, true)?;
    Ok(canonical)
}

fn set_private(path: &Path, directory: bool) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            path,
            fs::Permissions::from_mode(if directory { 0o700 } else { 0o600 }),
        )
        .map_err(io)?;
    }
    #[cfg(not(unix))]
    let _ = (path, directory);
    Ok(())
}

struct WorkDirectory {
    path: Option<PathBuf>,
}

impl WorkDirectory {
    fn new(backend: &Backend) -> Result<Self> {
        let root = private_root(backend, WORK_DIRECTORY)?;
        let path = root.join(id());
        fs::create_dir(&path).map_err(io)?;
        set_private(&path, true)?;
        Ok(Self { path: Some(path) })
    }

    fn path(&self) -> &Path {
        self.path.as_deref().expect("work directory is active")
    }

    fn remove(&mut self) -> Result<()> {
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        match fs::remove_dir_all(&path) {
            Ok(()) => {
                self.path = None;
                Ok(())
            }
            Err(error) => Err(io(error)),
        }
    }
}

impl Drop for WorkDirectory {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

#[cfg(test)]
#[path = "streaming/tests.rs"]
mod tests;
