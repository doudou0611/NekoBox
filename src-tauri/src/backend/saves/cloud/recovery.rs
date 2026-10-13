//! Verified local recovery archives and explicit adoption of legacy leftovers.
use super::*;
use crate::domain::models::SaveSnapshot;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub(super) fn mirror_paths(
    parent: &Path,
    transaction: &str,
    index: usize,
    version: u8,
) -> (PathBuf, PathBuf) {
    if version == 1 {
        let bucket = parent.join(format!(".nekobox-sync-{transaction}"));
        (
            bucket.join(format!("stage-{index}")),
            bucket.join(format!("original-{index}")),
        )
    } else {
        (
            parent.join(format!(".nekobox-sync-stage-{transaction}-{index}")),
            parent.join(format!(".nekobox-sync-original-{transaction}-{index}")),
        )
    }
}
pub(super) fn prepare_bucket(path: &Path) -> Result<()> {
    make_directory(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, INVALID_FILE_ATTRIBUTES,
        };
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let attributes = unsafe { GetFileAttributesW(wide.as_ptr()) };
        if attributes == INVALID_FILE_ATTRIBUTES
            || unsafe { SetFileAttributesW(wide.as_ptr(), attributes | FILE_ATTRIBUTE_HIDDEN) } == 0
        {
            // UNC/Parallels shares may not implement Windows attributes. Dot-prefixed
            // containers still stay hidden on the host; do not disable file syncing.
            if !shared_source(path) {
                return Err(conflict("无法隐藏同步临时目录，原存档未切换。"));
            }
        }
    }
    Ok(())
}
fn identity(profile: &str, path: &Path, content: &Manifest) -> String {
    let mut hash = Sha256::new();
    hash.update(profile.as_bytes());
    hash.update(path.as_os_str().to_string_lossy().as_bytes());
    hash.update(serde_json::to_vec(content).unwrap_or_default());
    format!("{:x}", hash.finalize())
}
fn archive(b: &Backend, p: &SaveProfile, path: &Path, label: &str) -> Result<SaveSnapshot> {
    let before = manifest(path)?;
    let note = format!(
        "同步恢复副本 {}\n原目录：{}",
        identity(&p.id, path, &before),
        path_text(path)?
    );
    let existing = b
        .database()?
        .save_snapshots(&p.game_id)?
        .into_iter()
        .find(|s| s.save_profile_id == p.id && s.note.as_deref() == Some(&note));
    let snapshot = if let Some(snapshot) = existing {
        if read_archive(
            &super::super::archive_path(b, &snapshot)?,
            &snapshot.sha256,
            None,
        )? != before
        {
            return Err(conflict("恢复快照已变化，原目录继续保留。"));
        }
        snapshot
    } else {
        super::super::snapshot_directory(
            b,
            p,
            path,
            "safety_cloud_recovery",
            Some(label.into()),
            Some(note),
        )?
    };
    // Never remove the original unless the registered local ZIP matches every file.
    if manifest(path)? != before {
        return Err(conflict("恢复副本在整理时发生变化，两个版本均已保留。"));
    }
    fs::remove_dir_all(path).map_err(io)?;
    Ok(snapshot)
}
fn candidates(j: &Journal) -> Vec<(PathBuf, &'static str)> {
    if !j.mirror_swaps.is_empty() {
        return j
            .mirror_swaps
            .iter()
            .flat_map(|s| {
                [
                    (PathBuf::from(&s.previous), "同步替换前的进度"),
                    (PathBuf::from(&s.stage), "中断同步的存档副本"),
                ]
            })
            .collect();
    }
    let (original, stage, previous) = paths(j);
    vec![
        (original, "连接前的本地进度"),
        (previous, "同步盘原有进度"),
        (stage, "中断迁移的存档副本"),
    ]
}
fn finish(b: &Backend, j: &Journal) -> Result<()> {
    uuid::Uuid::parse_str(&j.transaction).map_err(io)?;
    if j.mirror_swaps.len() > 2
        || j.layout_version > 1
        || !["connect", "disconnect", "mirror"].contains(&j.action.as_str())
    {
        return Err(conflict("同步整理记录无效。"));
    }
    let p = b.database()?.save_profile(&j.profile_id)?;
    validate_paths(b, &p, &j.binding)?;
    if !j.mirror_swaps.is_empty() {
        for (index, swap) in j.mirror_swaps.iter().enumerate() {
            let target = Path::new(&swap.target);
            if swap.target != j.binding.source && swap.target != j.binding.target {
                return Err(conflict("同步整理路径无效。"));
            }
            let (stage, previous) = mirror_paths(
                target
                    .parent()
                    .ok_or_else(|| conflict("同步整理路径无效。"))?,
                &j.transaction,
                index,
                j.layout_version,
            );
            if Path::new(&swap.stage) != stage || Path::new(&swap.previous) != previous {
                return Err(conflict("同步整理路径无效。"));
            }
        }
    }
    let directory = b.data_directory.join("sync-recovery");
    make_directory(&directory)?;
    let record = directory.join(format!("{}.json", j.transaction));
    let mut info: serde_json::Value = if exists(&record) {
        plain(&record)?;
        if fs::metadata(&record).map_err(io)?.len() > 1024 * 1024 {
            return Err(conflict("同步整理记录超过大小限制。"));
        }
        serde_json::from_slice(&fs::read(&record).map_err(io)?).map_err(io)?
    } else {
        serde_json::json!({"transaction":j.transaction,"profile_id":j.profile_id,"created_at":super::super::now(),"snapshots":[],"complete":false})
    };
    let save_record = |value: &serde_json::Value| -> Result<()> {
        let temporary = record.with_extension("partial");
        if exists(&temporary) {
            plain(&temporary)?;
        }
        fs::write(&temporary, serde_json::to_vec_pretty(value).map_err(io)?).map_err(io)?;
        fs::rename(&temporary, &record).map_err(io)?;
        Ok(())
    };
    save_record(&info)?;
    let mut buckets = BTreeSet::new();
    for (path, label) in candidates(j) {
        if j.layout_version == 1 {
            buckets.insert(path.parent().unwrap().to_owned());
        }
        if !exists(&path) {
            continue;
        }
        if j.action == "disconnect"
            && path == paths(j).0
            && matching_link(&path, Path::new(&j.binding.target))
        {
            remove_link(&path)?;
            continue;
        }
        let snapshot = archive(b, &p, &path, label)?;
        info["snapshots"].as_array_mut().ok_or_else(|| conflict("同步整理记录无效。"))?.push(serde_json::json!({"snapshot_id":snapshot.id,"label":label,"original_path":path_text(&path)?}));
        save_record(&info)?;
    }
    // Remove only empty application-owned containers; foreign contents are retained.
    for bucket in buckets {
        if exists(&bucket) {
            plain(&bucket)?;
            if fs::read_dir(&bucket).map_err(io)?.next().is_none() {
                fs::remove_dir(&bucket).map_err(io)?;
            }
        }
    }
    info["complete"] = true.into();
    save_record(&info)?;
    b.database()?
        .delete_setting(&format!("saves.cloud.cleanup.{}", j.transaction))?;
    Ok(())
}
pub(super) fn finish_pending(b: &Backend) -> Result<()> {
    if b.database()?
        .setting::<serde_json::Value>(JOURNAL)?
        .is_some()
    {
        return Err(conflict("迁移尚未恢复，暂不整理副本。"));
    }
    let records = b.database()?.cloud_cleanup_records()?;
    for value in records {
        let j: Journal = serde_json::from_value(value).map_err(io)?;
        finish(b, &j)?;
    }
    Ok(())
}
#[derive(Serialize)]
pub struct LegacyCopy {
    pub recovery_id: String,
    pub source_path: String,
    pub file_count: usize,
    pub size_bytes: u64,
}
#[derive(Deserialize)]
pub struct ArchiveLegacy {
    pub profile_id: String,
    pub recovery_ids: Vec<String>,
    pub confirmed: bool,
}
fn legacy_name(name: &str) -> bool {
    for prefix in [
        ".nekobox-cloud-stage-",
        ".nekobox-cloud-original-",
        ".nekobox-cloud-previous-",
        ".nekobox-sync-stage-",
        ".nekobox-sync-original-",
    ] {
        if let Some(suffix) = name.strip_prefix(prefix) {
            let id = if prefix.starts_with(".nekobox-sync-") {
                let Some((id, index)) = suffix.rsplit_once('-') else {
                    return false;
                };
                if index.parse::<usize>().is_err() {
                    return false;
                }
                id
            } else {
                suffix
            };
            return uuid::Uuid::parse_str(id).is_ok();
        }
    }
    false
}
fn legacy_copies(b: &Backend, profile: &str) -> Result<Vec<LegacyCopy>> {
    let p = b.database()?.save_profile(profile)?;
    idle(b, &p.game_id)?;
    let mut parents = BTreeSet::new();
    parents.insert(
        Path::new(&p.source_path)
            .parent()
            .ok_or_else(|| conflict("存档原目录无效。"))?
            .to_owned(),
    );
    let v = binding(b, profile)?;
    if let Some(v) = &v {
        validate_paths(b, &p, v)?;
        parents.insert(Path::new(&v.target).parent().unwrap().to_owned());
    } else if let Some(root) = b.cloud_save_root()? {
        parents.insert(directory(&root)?);
    }
    let mut result = vec![];
    for parent in parents {
        ancestors(&parent)?;
        for entry in fs::read_dir(&parent).map_err(io)?.take(4096) {
            let entry = entry.map_err(io)?;
            let path = entry.path();
            if !legacy_name(&entry.file_name().to_string_lossy()) {
                continue;
            }
            // Listing never follows links or hides failures in a selected copy.
            let Ok(content) = manifest(&path) else {
                continue;
            };
            result.push(LegacyCopy {
                recovery_id: identity(&p.id, &path, &content),
                source_path: path_text(&path)?,
                file_count: content.len(),
                size_bytes: content.values().map(|s| s.size_bytes).sum(),
            });
        }
    }
    result.sort_by(|a, b| a.source_path.cmp(&b.source_path));
    Ok(result)
}
impl Backend {
    pub fn list_cloud_recovery_files(&self, profile: &str) -> Result<Vec<LegacyCopy>> {
        self.save_operation(|_| {
            finish_pending(self)?;
            legacy_copies(self, profile)
        })
    }
    pub fn archive_cloud_recovery_files(&self, q: ArchiveLegacy) -> Result<Vec<SaveSnapshot>> {
        self.save_operation(|_| {
            if !q.confirmed || q.recovery_ids.is_empty() || q.recovery_ids.len() > 128 {
                return Err(conflict("请选择并确认要整理的副本。"));
            }
            let p = self.database()?.save_profile(&q.profile_id)?;
            let copies = legacy_copies(self, &q.profile_id)?;
            let selected: BTreeSet<_> = q.recovery_ids.iter().collect();
            if selected.len() != q.recovery_ids.len()
                || selected
                    .iter()
                    .any(|id| !copies.iter().any(|c| &c.recovery_id == *id))
            {
                return Err(conflict("旧版副本内容已变化，请重新查看清单。"));
            }
            let mut snapshots = vec![];
            for copy in copies
                .into_iter()
                .filter(|c| selected.contains(&c.recovery_id))
            {
                snapshots.push(archive(
                    self,
                    &p,
                    Path::new(&copy.source_path),
                    "旧版同步盘恢复副本",
                )?);
            }
            Ok(snapshots)
        })
    }
}
