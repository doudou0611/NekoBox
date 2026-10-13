//! Managed save links. File transport belongs to the user's sync-drive client.
use super::{files::*, idle, path_text, snapshot_locked, types::*, Backend, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub mod recovery;

pub const ROOT_KEY: &str = "saves.cloud.root";
pub const JOURNAL: &str = "saves.cloud.pending";
fn key(profile: &str) -> String {
    format!("saves.cloud.binding.{profile}")
}
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SyncMode {
    #[default]
    Link,
    Mirror,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Binding {
    pub source: String,
    pub target: String,
    pub root: String,
    #[serde(default)]
    pub mode: SyncMode,
    #[serde(default)]
    pub baseline: Option<Manifest>,
}
#[derive(Serialize)]
pub struct Status {
    pub root: Option<String>,
    pub binding: Option<Binding>,
    pub available: bool,
    pub recovery_pending: bool,
}
#[derive(Deserialize)]
pub struct SetRoot {
    pub path: String,
}
#[derive(Deserialize)]
pub struct PreviewRequest {
    pub profile_id: String,
    pub action: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct Preview {
    pub preview_id: String,
    pub confirmation_token: String,
    pub profile_id: String,
    pub action: String,
    pub source: String,
    pub target: String,
    pub conflict: bool,
    pub local_files: usize,
    pub cloud_files: usize,
}
#[derive(Deserialize)]
pub struct Confirm {
    pub preview_id: String,
    pub confirmation_token: String,
    pub choice: String,
}
pub(super) struct Pending {
    preview: Preview,
    profile: SaveProfile,
    binding: Binding,
    old_binding: Option<Binding>,
    local: Manifest,
    remote: Option<Manifest>,
    expires: Instant,
}
#[derive(Clone, Serialize, Deserialize)]
struct Journal {
    profile_id: String,
    transaction: String,
    binding: Binding,
    action: String,
    copy_local: bool,
    had_target: bool,
    #[serde(default)]
    mirror_swaps: Vec<MirrorSwap>,
    #[serde(default)]
    layout_version: u8,
}
#[derive(Clone, Serialize, Deserialize)]
struct MirrorSwap {
    target: String,
    stage: String,
    previous: String,
    had_target: bool,
}

fn io(_: impl std::fmt::Display) -> super::ServiceError {
    conflict("存档迁移未完成，请检查目录权限、剩余空间和文件占用；原存档副本已保留。")
}
fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}
fn binding(b: &Backend, id: &str) -> Result<Option<Binding>> {
    b.database()?.setting(&key(id))
}
fn validate_paths(b: &Backend, p: &SaveProfile, v: &Binding) -> Result<()> {
    let source = Path::new(&v.source);
    let target = Path::new(&v.target);
    let root = Path::new(&v.root);
    if v.source != p.source_path
        || !source.is_absolute()
        || !target.is_absolute()
        || !root.is_absolute()
        || source.parent().is_none()
        || !target.starts_with(root)
        || target == root
        || source.starts_with(root)
        || root.starts_with(source)
        || source.starts_with(&b.data_directory)
        || b.data_directory.starts_with(source)
        || root.starts_with(&b.data_directory)
        || b.data_directory.starts_with(root)
    {
        return Err(conflict(
            "同步盘与存档目录不能相互嵌套，也不能使用应用数据目录。",
        ));
    }
    let relative = target.strip_prefix(root).map_err(io)?;
    if ![1, 2].contains(&relative.components().count())
        || relative
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(conflict("同步盘目标路径无效，原存档未修改。"));
    }
    let install = b.database()?.installation(&p.install_id)?;
    if Path::new(&install.absolute_path).starts_with(source) {
        return Err(conflict("不能将整个游戏目录作为存档。"));
    }
    ancestors(source.parent().unwrap())?;
    ancestors(root)?;
    if let Some(parent) = target.parent().filter(|p| exists(p)) {
        ancestors(parent)?;
    }
    if root.canonicalize().map_err(io)? != root || !root.is_dir() {
        return Err(conflict("同步盘根目录已变化或不可访问。"));
    }
    Ok(())
}
fn matching_link(source: &Path, target: &Path) -> bool {
    let Ok(actual) = fs::read_link(source) else {
        return false;
    };
    #[cfg(windows)]
    {
        fn key(path: &Path) -> String {
            let text = path.to_string_lossy().replace('/', "\\");
            let lower = text.to_lowercase();
            if lower.starts_with(r"\\?\unc\") {
                format!(r"\\{}", &lower[8..])
            } else {
                lower.strip_prefix(r"\\?\").unwrap_or(&lower).to_string()
            }
        }
        key(&actual) == key(target)
    }
    #[cfg(not(windows))]
    {
        actual == target
    }
}
/// Resolve only the precise link registered by this application; unrelated links remain rejected.
pub(super) fn resolved(b: &Backend, p: &SaveProfile) -> Result<Option<PathBuf>> {
    let Some(v) = binding(b, &p.id)? else {
        return Ok(None);
    };
    validate_paths(b, p, &v)?;
    if v.mode == SyncMode::Mirror {
        plain(Path::new(&v.source))?;
        plain(Path::new(&v.target))?;
        return Ok(Some(PathBuf::from(v.source)));
    }
    if !matching_link(Path::new(&v.source), Path::new(&v.target)) {
        return Err(conflict("存档链接已被修改，请先检查原目录与同步盘目录。"));
    }
    Ok(Some(PathBuf::from(v.target)))
}
fn name(value: &str) -> String {
    let text: String = value
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .take(80)
        .collect();
    let text = text.trim_matches(['.', ' ']);
    if text.is_empty() {
        "Game".into()
    } else {
        let upper = text.to_ascii_uppercase();
        let stem = upper.split('.').next().unwrap_or_default();
        if upper == "BACKUP"
            || ["CON", "PRN", "AUX", "NUL"].contains(&stem)
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.ends_with(['1', '2', '3', '4', '5', '6', '7', '8', '9']))
        {
            format!("{text}_")
        } else {
            text.to_string()
        }
    }
}
fn shared_source(path: &Path) -> bool {
    #[cfg(windows)]
    {
        matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::UNC(_, _) | std::path::Prefix::VerbatimUNC(_, _)))
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}
fn paths(j: &Journal) -> (PathBuf, PathBuf, PathBuf) {
    let source = Path::new(&j.binding.source);
    let target = Path::new(&j.binding.target);
    let original = source
        .parent()
        .unwrap()
        .join(format!(".nekobox-cloud-original-{}", j.transaction));
    let stage = if j.action == "disconnect" {
        source.parent().unwrap()
    } else {
        target.parent().unwrap()
    }
    .join(format!(".nekobox-cloud-stage-{}", j.transaction));
    let previous = target
        .parent()
        .unwrap()
        .join(format!(".nekobox-cloud-previous-{}", j.transaction));
    if j.layout_version == 1 {
        let source_bucket = source
            .parent()
            .unwrap()
            .join(format!(".nekobox-cloud-{}", j.transaction));
        let target_bucket = target
            .parent()
            .unwrap()
            .join(format!(".nekobox-cloud-{}", j.transaction));
        return (
            source_bucket.join("original"),
            if j.action == "disconnect" {
                source_bucket.join("stage")
            } else {
                target_bucket.join("stage")
            },
            target_bucket.join("previous"),
        );
    }
    (original, stage, previous)
}
fn copy_tree(source: &Path, target: &Path) -> Result<()> {
    plain(source)?;
    fs::create_dir(target).map_err(io)?;
    for entry in fs::read_dir(source).map_err(io)? {
        let entry = entry.map_err(io)?;
        plain(&entry.path())?;
        let to = target.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), to).map_err(io)?;
        }
    }
    Ok(())
}
#[cfg(unix)]
fn create_link(source: &Path, target: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, source).map_err(io)
}
#[cfg(windows)]
fn create_link(source: &Path, target: &Path) -> Result<()> {
    if std::os::windows::fs::symlink_dir(target, source).is_ok() {
        return Ok(());
    }
    // Encode the script rather than interpolating user paths into a command shell.
    let quote = |p: &Path| -> Result<String> { Ok(path_text(p)?.replace('\'', "''")) };
    let script = format!(
        r#"$ErrorActionPreference='Stop'; Add-Type -TypeDefinition 'using System.Runtime.InteropServices; public static class NekoBoxSaveLink {{ [DllImport("kernel32.dll", EntryPoint="CreateSymbolicLinkW", CharSet=CharSet.Unicode, ExactSpelling=true, SetLastError=true)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool Create(string link, string target, int flags); }}'; if (-not [NekoBoxSaveLink]::Create('{}', '{}', 1)) {{ exit 1 }}"#,
        quote(source)?,
        quote(target)?
    );
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for (i, shift) in [18, 12, 6, 0].iter().enumerate() {
            encoded.push(if i > chunk.len() {
                '='
            } else {
                alphabet[((n >> shift) & 63) as usize] as char
            });
        }
    }
    let command = format!("try {{ $p=Start-Process powershell.exe -ArgumentList @('-NoProfile','-NonInteractive','-EncodedCommand','{encoded}') -Verb RunAs -Wait -PassThru; exit $p.ExitCode }} catch {{ exit 1 }}");
    let status = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &command])
        .status()
        .map_err(io)?;
    if status.success() && matching_link(source, target) {
        Ok(())
    } else {
        Err(conflict(
            "软链接未创建。请允许 Windows 权限请求，或启用开发者模式后重试；本地存档已保留。",
        ))
    }
}
fn remove_link(source: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        fs::remove_dir(source).map_err(io)
    }
    #[cfg(not(windows))]
    {
        fs::remove_file(source).map_err(io)
    }
}
fn rollback(b: &Backend, j: &Journal) -> Result<()> {
    let profile = b.database()?.save_profile(&j.profile_id)?;
    validate_paths(b, &profile, &j.binding)?;
    if !j.mirror_swaps.is_empty() {
        for (index, swap) in j.mirror_swaps.iter().enumerate() {
            let target = Path::new(&swap.target);
            let parent = target
                .parent()
                .ok_or_else(|| conflict("同步回滚路径无效。"))?;
            let (stage, previous) =
                recovery::mirror_paths(parent, &j.transaction, index, j.layout_version);
            if (swap.target != j.binding.source && swap.target != j.binding.target)
                || Path::new(&swap.stage) != stage
                || Path::new(&swap.previous) != previous
            {
                return Err(conflict("同步回滚路径与日志不匹配。"));
            }
        }
        for swap in j.mirror_swaps.iter().rev() {
            let target = Path::new(&swap.target);
            let stage = Path::new(&swap.stage);
            let previous = Path::new(&swap.previous);
            ancestors(
                target
                    .parent()
                    .ok_or_else(|| conflict("同步回滚路径无效。"))?,
            )?;
            if exists(previous) {
                plain(previous)?;
                if exists(target) {
                    plain(target)?;
                    if exists(stage) {
                        return Err(conflict("同步回滚副本发生冲突，原文件已保留。"));
                    }
                    fs::rename(target, stage).map_err(io)?;
                }
                fs::rename(previous, target).map_err(io)?;
            } else if !swap.had_target && exists(target) && !exists(stage) {
                plain(target)?;
                fs::rename(target, stage).map_err(io)?;
            }
        }
        b.database()?
            .queue_cloud_rollback_cleanup(&serde_json::to_value(j).map_err(io)?)?;
        return Ok(());
    }
    let p = b.database()?.save_profile(&j.profile_id)?;
    validate_paths(b, &p, &j.binding)?;
    let source = Path::new(&j.binding.source);
    let target = Path::new(&j.binding.target);
    let (original, stage, previous) = paths(j);
    if j.action == "disconnect" {
        if exists(&original) {
            if !matching_link(&original, target) {
                return Err(conflict("存档恢复副本已变化，所有副本已保留。"));
            }
            if exists(source) {
                plain(source)?;
                if exists(&stage) {
                    return Err(conflict("存档恢复目录冲突，所有副本已保留。"));
                }
                fs::rename(source, &stage).map_err(io)?;
            }
            fs::rename(&original, source).map_err(io)?;
        }
    } else {
        if exists(&original) {
            plain(&original)?;
            if exists(source) {
                if !matching_link(source, target) {
                    return Err(conflict(
                        "原存档位置出现新内容，迁移副本已保留，请检查后重启。",
                    ));
                }
                remove_link(source)?;
            }
            fs::rename(&original, source).map_err(io)?;
        }
        // Preserve interrupted uploads; never discard either side of a conflict.
        if exists(&previous) {
            plain(&previous)?;
            if exists(target) {
                plain(target)?;
                if exists(&stage) {
                    return Err(conflict("同步盘迁移副本冲突，请检查后重启。"));
                }
                fs::rename(target, &stage).map_err(io)?;
            }
            fs::rename(&previous, target).map_err(io)?;
        } else if j.copy_local && !j.had_target && !exists(&stage) && exists(target) {
            plain(target)?;
            fs::rename(target, &stage).map_err(io)?;
        }
    }
    b.database()?
        .queue_cloud_rollback_cleanup(&serde_json::to_value(j).map_err(io)?)?;
    Ok(())
}
fn mirror_replace(
    b: &Backend,
    p: &SaveProfile,
    v: &Binding,
    from: &Path,
    expected: &Manifest,
    destinations: &[PathBuf],
) -> Result<()> {
    validate_paths(b, p, v)?;
    b.database()?.ensure_recovery_idle_except(None)?;
    let transaction = super::id();
    let mut swaps = Vec::new();
    for (index, target) in destinations.iter().enumerate() {
        let parent = target.parent().ok_or_else(|| conflict("同步目标无效。"))?;
        ancestors(parent)?;
        let (stage, previous) = recovery::mirror_paths(parent, &transaction, index, 1);
        recovery::prepare_bucket(stage.parent().unwrap())?;
        let before = if exists(target) {
            Some(manifest(target)?)
        } else {
            None
        };
        swaps.push((
            MirrorSwap {
                target: path_text(target)?,
                stage: path_text(&stage)?,
                previous: path_text(&previous)?,
                had_target: before.is_some(),
            },
            before,
        ));
    }
    let j = Journal {
        profile_id: p.id.clone(),
        transaction,
        binding: v.clone(),
        action: "mirror".into(),
        copy_local: false,
        had_target: true,
        mirror_swaps: swaps.iter().map(|(s, _)| s.clone()).collect(),
        layout_version: 1,
    };
    b.database()?.put_setting(JOURNAL, &j)?;
    let result = (|| {
        for (swap, before) in &swaps {
            copy_tree(from, Path::new(&swap.stage))?;
            if manifest(Path::new(&swap.stage))? != *expected
                || manifest(from)? != *expected
                || (if exists(Path::new(&swap.target)) {
                    Some(manifest(Path::new(&swap.target))?)
                } else {
                    None
                }) != *before
            {
                return Err(conflict("同步过程中内容发生变化，原文件与临时副本已保留。"));
            }
        }
        for (swap, before) in &swaps {
            let target = Path::new(&swap.target);
            if manifest(from)? != *expected
                || (if exists(target) {
                    Some(manifest(target)?)
                } else {
                    None
                }) != *before
            {
                return Err(conflict("同步前存档已改变，操作已停止。"));
            }
            if swap.had_target {
                fs::rename(target, &swap.previous).map_err(io)?;
            }
            fs::rename(&swap.stage, target).map_err(io)?;
        }
        b.database()?.commit_cloud_save_with_cleanup(
            &p.id,
            Some(v),
            Some(&serde_json::to_value(&j).map_err(io)?),
        )?;
        Ok(())
    })();
    if let Err(error) = result {
        rollback(b, &j)?;
        return Err(error);
    }
    let _ = recovery::finish_pending(b);
    Ok(())
}
pub(super) fn sync_mirror_locked(b: &Backend, p: &SaveProfile) -> Result<()> {
    let Some(mut v) = binding(b, &p.id)? else {
        return Ok(());
    };
    if v.mode != SyncMode::Mirror {
        return Ok(());
    }
    idle(b, &p.game_id)?;
    if b.database()?.setting::<Journal>(JOURNAL)?.is_some() {
        return Err(conflict("同步迁移尚未完成，请先重启恢复。"));
    }
    validate_paths(b, p, &v)?;
    let source = PathBuf::from(&v.source);
    let target = PathBuf::from(&v.target);
    let local = manifest(&source)?;
    let remote = manifest(&target)?;
    if local == remote {
        v.baseline = Some(local);
        b.database()?.commit_cloud_save(&p.id, Some(&v))?;
        return Ok(());
    }
    let baseline = v
        .baseline
        .as_ref()
        .ok_or_else(|| conflict("同步基线缺失，请重新连接存档。"))?;
    let (from, expected, destination) = if &local == baseline {
        (target, remote, source)
    } else if &remote == baseline {
        (source, local, target)
    } else {
        return Err(conflict(
            "本地与同步盘存档均已改变，未覆盖任何一方；请先保留两份存档并选择要采用的进度。",
        ));
    };
    snapshot_locked(
        b,
        p,
        "safety_before_cloud_sync",
        Some("文件同步前安全备份".into()),
        None,
    )?;
    v.baseline = Some(expected.clone());
    mirror_replace(b, p, &v, &from, &expected, &[destination])
}
impl Backend {
    pub fn cloud_save_root(&self) -> Result<Option<String>> {
        self.database()?.setting(ROOT_KEY)
    }
    pub fn set_cloud_save_root(&self, q: SetRoot) -> Result<Option<String>> {
        let result = self.save_operation(|_| {
            let root = directory(&q.path)?;
            if root.starts_with(&self.data_directory) || self.data_directory.starts_with(&root) {
                return Err(conflict("同步盘根目录不能是应用数据目录。"));
            }
            let text = path_text(&root)?;
            self.database()?.put_setting(ROOT_KEY, &text)?;
            Ok(Some(text))
        })?;
        // Selecting a shared root also adopts matching saves for already imported games.
        let installations = self.database()?.cloud_installation_ids()?;
        for install in installations {
            let _ = self.adopt_cloud_saves_for_install(&install);
        }
        Ok(result)
    }
    /// A shared game folder is authoritative when the local save location is known.
    pub fn adopt_existing_cloud_save(&self, profile: &str) -> Result<bool> {
        if binding(self, profile)?.is_some()
            || self
                .database()?
                .setting::<bool>(&format!("saves.cloud.auto_paused.{profile}"))?
                .unwrap_or(false)
        {
            return Ok(false);
        }
        let Some(root) = self.cloud_save_root()? else {
            return Ok(false);
        };
        let p = self.database()?.save_profile(profile)?;
        if self
            .database()?
            .save_profiles(&p.game_id)?
            .iter()
            .filter(|v| v.install_id == p.install_id)
            .count()
            != 1
        {
            return Ok(false);
        }
        let game = self.database()?.get_game(&p.game_id)?;
        let target = Path::new(&root).join(name(&game.summary.title));
        if !target.is_dir()
            || self
                .database()?
                .cloud_target_in_use(&path_text(&target)?, profile)?
        {
            return Ok(false);
        }
        // An empty or partially created game directory is not a completed save to adopt.
        if manifest(&target)?.is_empty() {
            return Ok(false);
        }
        let preview = self.preview_cloud_save(PreviewRequest {
            profile_id: profile.into(),
            action: "connect".into(),
        })?;
        if Path::new(&preview.target) != target {
            return Ok(false);
        }
        self.confirm_cloud_save(Confirm {
            preview_id: preview.preview_id,
            confirmation_token: preview.confirmation_token,
            choice: "cloud".into(),
        })?;
        Ok(true)
    }
    pub fn adopt_cloud_saves_for_install(&self, install: &str) -> Result<()> {
        let Some(root) = self.cloud_save_root()? else {
            return Ok(());
        };
        let installation = self.database()?.installation(install)?;
        let game = self.database()?.get_game(&installation.game_id)?;
        let target = Path::new(&root).join(name(&game.summary.title));
        if !target.is_dir() {
            return Ok(());
        }
        // Validate the shared files before creating a new local configuration.
        if manifest(&target)?.is_empty() {
            return Ok(());
        }
        let mut profiles: Vec<_> = self
            .database()?
            .save_profiles(&installation.game_id)?
            .into_iter()
            .filter(|p| p.install_id == install)
            .collect();
        if profiles.is_empty() {
            let candidates = self.detect_save_paths(install)?;
            if candidates.len() != 1 {
                return Ok(());
            }
            profiles.push(self.configure_save_profile(ConfigureProfile {
                id: None,
                install_id: install.into(),
                source_path: candidates[0].clone(),
                backup_before_launch: true,
                backup_after_exit: true,
                retention_count: 10,
            })?);
        }
        // Multiple unbound paths cannot be guessed to correspond to one shared directory.
        if profiles.len() != 1 {
            return Ok(());
        }
        let p = &profiles[0];
        let result = self.adopt_existing_cloud_save(&p.id);
        super::record_error(self, &p.id, result.as_ref().err())?;
        result.map(|_| ())
    }
    pub fn adopt_cloud_saves_for_game(&self, game: &str) {
        if let Ok(detail) = self.database().and_then(|db| db.get_game(game)) {
            for install in detail.summary.installations {
                let _ = self.adopt_cloud_saves_for_install(&install.id);
            }
        }
    }
    pub fn cloud_save_status(&self, id: &str) -> Result<Status> {
        let p = self.database()?.save_profile(id)?;
        let v = binding(self, id)?;
        let available = if v.is_some() {
            resolved(self, &p)
                .and_then(|p| directory(&path_text(&p.unwrap())?))
                .is_ok()
        } else {
            false
        };
        Ok(Status {
            root: self.cloud_save_root()?,
            binding: v,
            available,
            recovery_pending: self
                .database()?
                .cloud_cleanup_records()?
                .iter()
                .any(|j| j["profile_id"].as_str() == Some(id)),
        })
    }
    pub fn preview_cloud_save(&self, q: PreviewRequest) -> Result<Preview> {
        self.save_operation(|manager| {
            let p = self.database()?.save_profile(&q.profile_id)?;
            idle(self, &p.game_id)?;
            let old = binding(self, &p.id)?;
            let v = if q.action == "disconnect" {
                old.clone()
                    .ok_or_else(|| conflict("此存档尚未连接同步盘。"))?
            } else if q.action == "connect"
                && old.as_ref().is_some_and(|v| v.mode == SyncMode::Mirror)
            {
                old.clone().unwrap()
            } else if q.action == "connect" && old.is_none() {
                let root = self
                    .cloud_save_root()?
                    .ok_or_else(|| conflict("请先选择同步盘中的存档根目录。"))?;
                super::checked_source(self, &p)?;
                let game = self.database()?.get_game(&p.game_id)?;
                let title = name(&game.summary.title);
                let target = Path::new(&root).join(&title);
                // Never share one directory between two configured save profiles.
                let target = if self
                    .database()?
                    .cloud_target_in_use(&path_text(&target)?, &p.id)?
                {
                    Path::new(&root).join(format!("{title}-{}", name(&p.id)))
                } else {
                    target
                };
                Binding {
                    source: p.source_path.clone(),
                    target: path_text(&target)?,
                    root,
                    mode: if shared_source(Path::new(&p.source_path)) {
                        SyncMode::Mirror
                    } else {
                        SyncMode::Link
                    },
                    baseline: None,
                }
            } else {
                return Err(conflict("存档连接状态已变化，请刷新后重试。"));
            };
            validate_paths(self, &p, &v)?;
            let local_root = if q.action == "disconnect" {
                resolved(self, &p)?.unwrap()
            } else {
                PathBuf::from(&v.source)
            };
            let local = manifest(&local_root)?;
            let target = Path::new(&v.target);
            if let Some(parent) = target.parent().filter(|p| exists(p)) {
                ancestors(parent)?;
            }
            let remote = if exists(target) {
                Some(manifest(target)?)
            } else {
                None
            };
            let preview = Preview {
                preview_id: super::id(),
                confirmation_token: super::id(),
                profile_id: p.id.clone(),
                action: q.action,
                source: v.source.clone(),
                target: v.target.clone(),
                conflict: old.is_none() && remote.is_some(),
                local_files: local.len(),
                cloud_files: remote.as_ref().map_or(0, |m| m.len()),
            };
            manager
                .cloud_previews
                .retain(|_, p| p.expires > Instant::now());
            if manager.cloud_previews.len() >= 32 {
                manager.cloud_previews.clear();
            }
            manager.cloud_previews.insert(
                preview.preview_id.clone(),
                Pending {
                    preview: preview.clone(),
                    profile: p,
                    binding: v,
                    old_binding: old,
                    local,
                    remote,
                    expires: Instant::now() + Duration::from_secs(300),
                },
            );
            Ok(preview)
        })
    }
    pub fn confirm_cloud_save(&self, q: Confirm) -> Result<Status> {
        self.save_operation(|manager| {
            let pending = manager
                .cloud_previews
                .remove(&q.preview_id)
                .ok_or_else(|| conflict("连接预览已失效，请重新选择。"))?;
            if pending.expires < Instant::now()
                || pending.preview.confirmation_token != q.confirmation_token
                || !["local", "cloud"].contains(&q.choice.as_str())
            {
                return Err(conflict("存档连接确认无效，请重试。"));
            }
            let p = self.database()?.save_profile(&pending.profile.id)?;
            idle(self, &p.game_id)?;
            if p.source_path != pending.profile.source_path
                || binding(self, &p.id)? != pending.old_binding
            {
                return Err(conflict("存档配置已变化，请重新预览。"));
            }
            let mut v = pending.binding;
            validate_paths(self, &p, &v)?;
            let disconnect = pending.preview.action == "disconnect";
            if !disconnect
                && pending.old_binding.is_none()
                && self.cloud_save_root()?.as_deref() != Some(v.root.as_str())
            {
                return Err(conflict("同步盘设置已变化，请重新预览。"));
            }
            let source = Path::new(&v.source);
            let target = Path::new(&v.target);
            let current = super::checked_source(self, &p)?;
            let remote = if exists(target) {
                Some(manifest(target)?)
            } else {
                None
            };
            if manifest(&current)? != pending.local || remote != pending.remote {
                return Err(conflict("存档在预览后发生变化，请等待同步完成并重新预览。"));
            }
            if !disconnect && q.choice == "cloud" && remote.is_none() {
                return Err(conflict("同步盘还没有这份存档。"));
            }
            snapshot_locked(
                self,
                &p,
                "safety_before_cloud_sync",
                Some("连接同步盘前安全备份".into()),
                None,
            )?;
            self.database()?.ensure_recovery_idle_except(None)?;
            if v.mode == SyncMode::Mirror {
                if disconnect {
                    sync_mirror_locked(self, &p)?;
                    self.database()?.commit_cloud_save(&p.id, None)?;
                } else {
                    let chosen = if q.choice == "cloud" { target } else { source };
                    let baseline = manifest(chosen)?;
                    let copy_from = chosen.to_path_buf();
                    v.baseline = Some(baseline.clone());
                    let destinations = if q.choice == "cloud" {
                        vec![source.to_path_buf()]
                    } else {
                        vec![target.to_path_buf()]
                    };
                    mirror_replace(self, &p, &v, &copy_from, &baseline, &destinations)?;
                }
                manager.previews.retain(|_, v| v.profile.id != p.id);
                return self.cloud_save_status(&p.id);
            }
            let j = Journal {
                profile_id: p.id.clone(),
                transaction: super::id(),
                binding: v.clone(),
                action: pending.preview.action,
                copy_local: !disconnect && q.choice == "local",
                had_target: remote.is_some(),
                mirror_swaps: Vec::new(),
                layout_version: 1,
            };
            let (original, stage, previous) = paths(&j);
            // Create only the game's container, not the selected root or existing save directory.
            if !disconnect {
                if !exists(target.parent().unwrap()) {
                    fs::create_dir(target.parent().unwrap()).map_err(io)?;
                }
                ancestors(target.parent().unwrap())?;
            }
            for path in [&original, &stage, &previous] {
                recovery::prepare_bucket(path.parent().unwrap())?;
            }
            self.database()?.put_setting(JOURNAL, &j)?;
            let operation = (|| {
                if disconnect || j.copy_local {
                    copy_tree(&current, &stage)?;
                    if manifest(&stage)? != pending.local || manifest(&current)? != pending.local {
                        return Err(conflict("迁移期间存档已变化，原文件已保留。"));
                    }
                }
                // Recheck immediately before switching either directory.
                if (if exists(target) {
                    Some(manifest(target)?)
                } else {
                    None
                }) != pending.remote
                {
                    return Err(conflict("同步盘内容已变化，未切换存档。"));
                }
                fs::rename(source, &original).map_err(io)?;
                if disconnect {
                    fs::rename(&stage, source).map_err(io)?;
                } else {
                    if j.copy_local {
                        if j.had_target {
                            fs::rename(target, &previous).map_err(io)?;
                        }
                        fs::rename(&stage, target).map_err(io)?;
                    }
                    create_link(source, target)?;
                    if !matching_link(source, target) {
                        return Err(conflict("存档软链接校验失败。"));
                    }
                }
                self.database()?.commit_cloud_save_with_cleanup(
                    &p.id,
                    if disconnect { None } else { Some(&v) },
                    Some(&serde_json::to_value(&j).map_err(io)?),
                )?;
                Ok(())
            })();
            if let Err(error) = operation {
                rollback(self, &j)?;
                return Err(error);
            }
            if disconnect {
                let _ = remove_link(&original);
            }
            let _ = recovery::finish_pending(self);
            // Verified recovery ZIPs live in the application data directory.
            manager.previews.retain(|_, v| v.profile.id != p.id);
            self.cloud_save_status(&p.id)
        })
    }
    pub fn recover_cloud_saves(&self) -> Result<()> {
        let j: Option<Journal> = self.database()?.setting(JOURNAL)?;
        if let Some(j) = j {
            uuid::Uuid::parse_str(&j.transaction).map_err(io)?;
            if !["connect", "disconnect", "mirror"].contains(&j.action.as_str()) {
                return Err(conflict("同步盘恢复日志无效。"));
            }
            rollback(self, &j)?;
        }
        // Cleanup can retry later without blocking access to the restored game saves.
        let _ = recovery::finish_pending(self);
        Ok(())
    }
    pub fn check_cloud_saves_before_launch(&self, install: &str) -> Result<()> {
        let installation = self.database()?.installation(install)?;
        let profiles = self.database()?.save_profiles(&installation.game_id)?;
        for p in profiles {
            if p.install_id == install && binding(self, &p.id)?.is_some() {
                let source = super::checked_source(self, &p)?;
                manifest(&source)?;
            }
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests;
