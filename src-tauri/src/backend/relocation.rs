//! Rebind existing installations after a move. Never moves, copies or removes game files.
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Request {
    pub install_id: String,
    pub expected_path: String,
    pub directory: String,
}
#[derive(Debug, Deserialize)]
pub struct ConfirmRequest {
    pub request: Request,
    pub fingerprint: String,
    #[serde(deserialize_with = "crate::domain::requests::require_true")]
    pub confirmed: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Item {
    pub install_id: String,
    pub title: String,
    pub old_path: String,
    pub new_path: String,
    pub ready: bool,
    pub message: String,
}
#[derive(Serialize)]
pub struct Preview {
    pub items: Vec<Item>,
    pub fingerprint: String,
}
#[derive(Debug)]
pub(crate) struct Update {
    pub item: Item,
    pub expected_configuration: String,
    pub executable: Option<String>,
    pub working_directory: Option<String>,
    pub arguments: Vec<String>,
    pub environment: std::collections::BTreeMap<String, String>,
    pub saves: Vec<(String, String, String)>,
    pub screenshots: Vec<(String, String, String)>,
}
fn plain(value: &str) -> String {
    let value = value.replace('\\', "/");
    let value = if value.to_lowercase().starts_with("//?/unc/") {
        format!("//{}", &value[8..])
    } else {
        value.strip_prefix("//?/").unwrap_or(&value).to_owned()
    };
    value.trim_end_matches('/').to_owned()
}
pub(crate) fn remap(value: &str, old: &str, new: &str) -> Option<String> {
    let value = plain(value);
    let old = plain(old);
    if value.eq_ignore_ascii_case(&old) {
        return Some(new.into());
    }
    let head = value.get(..old.len())?;
    if !head.eq_ignore_ascii_case(&old) || value.as_bytes().get(old.len()) != Some(&b'/') {
        return None;
    }
    let suffix = value.get(old.len() + 1..)?;
    Some(Path::new(new).join(suffix).to_string_lossy().into_owned())
}
fn validate_destination(update: &Update) -> Result<()> {
    let root = absolute_directory(&update.item.new_path)?;
    if root
        .ancestors()
        .any(|p| std::fs::symlink_metadata(p).is_ok_and(|m| scanner::linked(&m)))
    {
        return Err(invalid("新目录不能经过符号链接，请选择实际游戏目录。"));
    }
    if let Some(exe) = &update.executable {
        let canonical = Path::new(exe)
            .canonicalize()
            .map_err(|_| invalid("新目录中找不到原启动程序，请核对目录结构。"))?;
        if !canonical.starts_with(&root)
            || !canonical.is_file()
            || scanner::ignored_executable(&canonical)
        {
            return Err(invalid("新启动入口无效，或不在目标游戏目录内。"));
        }
        if canonical
            .ancestors()
            .any(|p| std::fs::symlink_metadata(p).is_ok_and(|m| scanner::linked(&m)))
        {
            return Err(invalid("新启动入口不能经过符号链接。"));
        }
        if canonical
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        {
            pe::inspect(&canonical)?;
        }
    } else if scanner::directory_candidates(&root)?.is_empty() {
        return Err(invalid("新目录中没有可识别的游戏启动程序。"));
    }
    Ok(())
}
impl Backend {
    fn relocation_plan(&self, request: &Request) -> Result<(Preview, Vec<Update>)> {
        let target = absolute_directory(&request.directory)?;
        let target = path_text(&target)?;
        if request.expected_path.trim().is_empty()
            || request.expected_path.contains('\0')
            || !Path::new(&request.expected_path).is_absolute()
        {
            return Err(invalid("请填写原来的完整目录路径。"));
        }
        let downloading = self
            .hikarifield_downloads
            .lock()
            .map_err(|_| invalid("下载服务不可用。"))?
            .tasks
            .iter()
            .filter(|t| matches!(t.status.as_str(), "queued" | "running"))
            .map(|t| t.game_id.clone())
            .collect::<std::collections::HashSet<_>>();
        let db = self.database()?;
        let ids = db.relocation_installation_ids(&request.install_id)?;
        let mut updates = Vec::new();
        let mut revision = String::new();
        for id in ids {
            let installation = db.installation(&id)?;
            let new_path = target.clone();
            if plain(&installation.absolute_path) != plain(&request.expected_path) {
                return Err(invalid("安装路径已改变，请刷新后重新选择。"));
            }
            let old = &installation.absolute_path;
            let game = db.get_game(&installation.game_id)?;
            let mut update = Update {
                expected_configuration: serde_json::to_string(&installation)
                    .map_err(|_| invalid("安装配置无效。"))?,
                item: Item {
                    install_id: id.clone(),
                    title: game.summary.title,
                    old_path: old.clone(),
                    new_path: new_path.clone(),
                    ready: true,
                    message: "保留原安装版本、游玩记录和存档关联".into(),
                },
                executable: installation
                    .executable_path
                    .as_ref()
                    .map(|p| remap(p, old, &new_path).unwrap_or_else(|| p.clone())),
                working_directory: installation
                    .working_directory
                    .as_ref()
                    .map(|p| remap(p, old, &new_path).unwrap_or_else(|| p.clone())),
                arguments: installation
                    .arguments
                    .iter()
                    .map(|p| remap(p, old, &new_path).unwrap_or_else(|| p.clone()))
                    .collect(),
                environment: installation
                    .environment
                    .iter()
                    .map(|(k, v)| {
                        (
                            k.clone(),
                            remap(v, old, &new_path).unwrap_or_else(|| v.clone()),
                        )
                    })
                    .collect(),
                saves: db.relocation_save_paths(&id)?,
                screenshots: db.relocation_screenshot_paths(&id)?,
            };
            revision.push_str(
                &serde_json::to_string(&installation).map_err(|_| invalid("安装配置无效。"))?,
            );
            revision.push_str(&format!("{:?}{:?}", update.saves, update.screenshots));
            let result = (|| -> Result<()> {
                if plain(old).eq_ignore_ascii_case(&plain(&new_path)) {
                    return Err(invalid("新旧目录相同，无需重新定位。"));
                }
                if downloading.contains(&installation.game_id) {
                    return Err(invalid("此作品正在下载，请完成下载后再修复路径。"));
                }
                if db.relocation_running(&id)? {
                    return Err(invalid("此版本正在运行，请结束游戏后再修复。"));
                }
                if db.relocation_path_in_use(&new_path, &id)? {
                    return Err(invalid("目标目录已属于另一个安装版本。"));
                }
                for (profile, source, _) in &update.saves {
                    if remap(source, old, &new_path).is_some()
                        && db
                            .setting::<serde_json::Value>(&format!(
                                "saves.cloud.binding.{profile}"
                            ))?
                            .is_some()
                    {
                        return Err(invalid(
                            "游戏目录内的存档已连接同步盘，请先解除连接后再重新定位。",
                        ));
                    }
                }
                validate_destination(&update)?;
                if matches!(
                    installation.source,
                    crate::domain::protocol::InstallSource::Steam
                ) {
                    steam::scan::verify(
                        &new_path,
                        installation
                            .steam_app_id
                            .as_deref()
                            .ok_or_else(|| invalid("Steam 安装缺少 AppID。"))?,
                    )?;
                }
                Ok(())
            })();
            if let Err(error) = result {
                update.item.ready = false;
                update.item.message = error.1.into();
            }
            updates.push(update);
        }
        let items = updates.iter().map(|u| u.item.clone()).collect::<Vec<_>>();
        revision.push_str(&serde_json::to_string(&items).map_err(|_| invalid("路径预览无效。"))?);
        let fingerprint = format!("{:x}", Sha256::digest(revision.as_bytes()));
        Ok((Preview { items, fingerprint }, updates))
    }
    pub fn preview_relocation(&self, request: Request) -> Result<Preview> {
        self.relocation_plan(&request).map(|p| p.0)
    }
    pub fn confirm_relocation(&self, request: ConfirmRequest) -> Result<usize> {
        if !request.confirmed {
            return Err(invalid("请确认路径修改。"));
        }
        let _launch = self
            .launch_lock
            .lock()
            .map_err(|_| invalid("启动服务不可用。"))?;
        let _screenshots = self
            .screenshot_lock
            .lock()
            .map_err(|_| invalid("截图服务不可用。"))?;
        let _saves = self.saves.lock().map_err(|_| invalid("存档服务不可用。"))?;
        self.database()?.ensure_recovery_idle_except(None)?;
        let (preview, updates) = self.relocation_plan(&request.request)?;
        if preview.fingerprint != request.fingerprint {
            return Err(invalid("路径或配置已变化，请重新预览后再确认。"));
        }
        if !updates.iter().any(|u| u.item.ready) {
            return Err(invalid("没有可以修复的安装版本。"));
        }
        self.database()?.apply_relocation(&updates)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    struct Fixture {
        root: PathBuf,
        backend: Backend,
        game: String,
        install: String,
        old: String,
    }
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("neko-relocation-{}", id()));
            fs::create_dir_all(root.join("old/作品/Save")).unwrap();
            let root = root.canonicalize().unwrap();
            fs::write(root.join("old/作品/game.exe"), pe::fixture()).unwrap();
            fs::write(root.join("old/作品/Save/progress.dat"), b"save").unwrap();
            let backend = Backend::open(root.join("data")).unwrap();
            let old = path_text(&root.join("old/作品")).unwrap();
            let game = backend
                .database()
                .unwrap()
                .import_installation(
                    &old,
                    "作品",
                    None,
                    crate::domain::protocol::InstallSource::Local,
                    &[],
                    "",
                )
                .unwrap();
            let install = backend
                .database()
                .unwrap()
                .get_game(&game)
                .unwrap()
                .summary
                .installations[0]
                .id
                .clone();
            backend
                .configure_installation(&types::ConfigureInstallationRequest {
                    install_id: install.clone(),
                    executable_path: format!("{old}/game.exe"),
                    arguments: vec![format!("{old}/Save")],
                    working_directory: Some(old.clone()),
                    environment: std::collections::BTreeMap::from([(
                        "SAVE_DIR".into(),
                        format!("{old}/Save"),
                    )]),
                    steam_app_id: None,
                    main_process_name: None,
                    track_after_launcher_exit: true,
                    idle_timeout_minutes: None,
                    use_locale_emulator: None,
                    use_magpie: None,
                })
                .unwrap();
            let profile = backend
                .configure_save_profile(saves::types::ConfigureProfile {
                    id: None,
                    install_id: install.clone(),
                    source_path: format!("{old}/Save"),
                    backup_before_launch: false,
                    backup_after_exit: false,
                    retention_count: 10,
                })
                .unwrap();
            backend
                .create_save_snapshot(
                    saves::types::CreateSnapshot {
                        profile_id: profile.id,
                        label: None,
                        note: None,
                    },
                    "relocation-fixture",
                    None,
                )
                .unwrap();
            backend
                .database()
                .unwrap()
                .upsert_screenshot(&game, &install, &format!("{old}/shot.png"), None)
                .unwrap();
            fs::create_dir_all(root.join("new")).unwrap();
            fs::rename(root.join("old/作品"), root.join("new/作品")).unwrap();
            Self {
                root,
                backend,
                game,
                install,
                old,
            }
        }
        fn request(&self) -> Request {
            Request {
                install_id: self.install.clone(),
                expected_path: self.old.clone(),
                directory: path_text(&self.root.join("new/作品")).unwrap(),
            }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
    #[test]
    fn moving_rebinds_existing_id_and_launch_configuration_without_moving_files() {
        let f = Fixture::new();
        let before = f.backend.database().unwrap().get_game(&f.game).unwrap();
        let preview = f.backend.preview_relocation(f.request()).unwrap();
        assert_eq!(preview.items.len(), 1);
        assert!(preview.items[0].ready);
        assert_eq!(
            f.backend
                .database()
                .unwrap()
                .installation(&f.install)
                .unwrap()
                .absolute_path,
            f.old
        );
        assert_eq!(
            f.backend
                .confirm_relocation(ConfirmRequest {
                    request: f.request(),
                    fingerprint: preview.fingerprint,
                    confirmed: true
                })
                .unwrap(),
            1
        );
        let after = f.backend.database().unwrap().get_game(&f.game).unwrap();
        assert_eq!(before.summary.id, after.summary.id);
        assert_eq!(after.summary.installations[0].id, f.install);
        assert!(after.summary.installations[0].path_valid);
        let config = f
            .backend
            .database()
            .unwrap()
            .installation(&f.install)
            .unwrap();
        let new = path_text(&f.root.join("new/作品")).unwrap();
        assert_eq!(config.absolute_path, new);
        let profiles = f.backend.list_save_profiles(&f.game).unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(
            plain(&profiles[0].source_path),
            plain(&format!("{new}/Save"))
        );
        assert_eq!(
            f.backend
                .database()
                .unwrap()
                .save_snapshots(&f.game)
                .unwrap()
                .len(),
            1
        );
        let screenshots = f
            .backend
            .database()
            .unwrap()
            .relocation_screenshot_paths(&f.install)
            .unwrap();
        assert_eq!(plain(&screenshots[0].1), plain(&format!("{new}/shot.png")));

        assert_eq!(config.working_directory, Some(new.clone()));
        assert_eq!(
            config
                .arguments
                .iter()
                .map(|p| plain(p))
                .collect::<Vec<_>>(),
            vec![plain(&format!("{new}/Save"))]
        );
        assert_eq!(
            config.environment.get("SAVE_DIR").map(|p| plain(p)),
            Some(plain(&format!("{new}/Save")))
        );
        assert_eq!(
            fs::read(f.root.join("new/作品/Save/progress.dat")).unwrap(),
            b"save"
        );
    }
    #[test]
    fn rejects_stale_preview_and_missing_executable_without_partial_updates() {
        let f = Fixture::new();
        let preview = f.backend.preview_relocation(f.request()).unwrap();
        fs::remove_file(f.root.join("new/作品/game.exe")).unwrap();
        assert!(f
            .backend
            .confirm_relocation(ConfirmRequest {
                request: f.request(),
                fingerprint: preview.fingerprint,
                confirmed: true
            })
            .is_err());
        assert_eq!(
            f.backend
                .database()
                .unwrap()
                .installation(&f.install)
                .unwrap()
                .absolute_path,
            f.old
        );
        let preview = f.backend.preview_relocation(f.request()).unwrap();
        assert!(!preview.items[0].ready);
        assert!(f
            .backend
            .confirm_relocation(ConfirmRequest {
                request: f.request(),
                fingerprint: preview.fingerprint,
                confirmed: true
            })
            .is_err());
    }
    #[test]
    fn single_relocation_leaves_other_installations_unchanged() {
        let f = Fixture::new();
        let old_b = path_text(&f.root.join("old/B")).unwrap();
        let other = f
            .backend
            .database()
            .unwrap()
            .import_installation(
                &old_b,
                "Other",
                None,
                crate::domain::protocol::InstallSource::Local,
                &[],
                "",
            )
            .unwrap();
        let preview = f.backend.preview_relocation(f.request()).unwrap();
        assert_eq!(preview.items.len(), 1);
        assert_eq!(preview.items.iter().filter(|i| i.ready).count(), 1);
        assert_eq!(
            f.backend
                .confirm_relocation(ConfirmRequest {
                    request: f.request(),
                    fingerprint: preview.fingerprint,
                    confirmed: true
                })
                .unwrap(),
            1
        );
        assert_eq!(
            f.backend
                .database()
                .unwrap()
                .get_game(&other)
                .unwrap()
                .summary
                .installations[0]
                .absolute_path,
            old_b
        );
    }
    #[test]
    fn requests_require_one_explicit_installation() {
        for install_id in [serde_json::Value::Null, serde_json::json!(["a", "b"])] {
            assert!(serde_json::from_value::<Request>(serde_json::json!({
                "install_id":install_id,"expected_path":"C:/Old","directory":"E:/New"
            }))
            .is_err());
        }
    }
    #[test]
    fn maps_only_full_directory_components_and_preserves_relative_paths() {
        assert_eq!(
            remap("D:\\Games\\A\\game.exe", "d:\\games", "E:/New").map(|p| plain(&p)),
            Some("E:/New/A/game.exe".into())
        );
        assert_eq!(remap("D:/GamesExtra/A", "D:/Games", "E:/New"), None);
        assert_eq!(remap("D:/Other/A", "D:/Games", "E:/New"), None);
    }
}
