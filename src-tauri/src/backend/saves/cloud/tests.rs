use super::*;
use crate::domain::{protocol::InstallSource, requests::RestoreSaveSnapshotRequest};
struct Fixture {
    b: Backend,
    root: PathBuf,
    source: PathBuf,
    profile: SaveProfile,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("nekobox-cloud-test-{}", super::super::id()));
        fs::create_dir_all(root.join("game/save/empty")).unwrap();
        fs::create_dir(root.join("sync")).unwrap();
        let root = root.canonicalize().unwrap();
        let source = root.join("game/save");
        fs::write(source.join("slot.dat"), b"local progress").unwrap();
        let b = Backend::open(root.join("data")).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                root.join("game").to_str().unwrap(),
                "星空 / 故事",
                None,
                InstallSource::Manual,
                &[],
                "cloud-fixture",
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
        let profile = b
            .configure_save_profile(ConfigureProfile {
                id: None,
                install_id: install,
                source_path: source.to_str().unwrap().into(),
                backup_before_launch: true,
                backup_after_exit: true,
                retention_count: 10,
            })
            .unwrap();
        b.set_cloud_save_root(SetRoot {
            path: root.join("sync").to_str().unwrap().into(),
        })
        .unwrap();
        Self {
            b,
            root,
            source,
            profile,
        }
    }
    fn preview(&self, action: &str) -> Preview {
        self.b
            .preview_cloud_save(PreviewRequest {
                profile_id: self.profile.id.clone(),
                action: action.into(),
            })
            .unwrap()
    }
    fn confirm(&self, p: Preview, choice: &str) -> Result<Status> {
        self.b.confirm_cloud_save(Confirm {
            preview_id: p.preview_id,
            confirmation_token: p.confirmation_token,
            choice: choice.into(),
        })
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn recovery_contains(b: &Backend, profile: &SaveProfile, file: &str, bytes: &[u8]) -> bool {
    let expected = digest_reader(&mut std::io::Cursor::new(bytes), MAX_TOTAL).unwrap();
    let snapshots = b
        .database()
        .unwrap()
        .save_snapshots(&profile.game_id)
        .unwrap();
    snapshots
        .iter()
        .filter(|s| s.save_profile_id == profile.id && s.creation_reason == "safety_cloud_recovery")
        .any(|s| {
            let archive =
                read_archive(&super::super::archive_path(b, s).unwrap(), &s.sha256, None).unwrap();
            archive.get(file) == Some(&expected)
        })
}
#[test]
fn link_writes_snapshots_restore_and_disconnect_preserve_progress() {
    let f = Fixture::new();
    let p = f.preview("connect");
    let target = PathBuf::from(&p.target);
    assert!(!p.conflict);
    assert_eq!(target, f.root.join("sync").join("星空 _ 故事"));
    assert!(f.confirm(p, "local").unwrap().available);
    assert_eq!(fs::read_link(&f.source).unwrap(), target);
    assert!(target.join("empty").is_dir());
    fs::write(f.source.join("slot.dat"), b"new progress").unwrap();
    assert_eq!(fs::read(target.join("slot.dat")).unwrap(), b"new progress");
    let s =
        f.b.create_save_snapshot(
            CreateSnapshot {
                profile_id: f.profile.id.clone(),
                label: None,
                note: None,
            },
            "test",
            None,
        )
        .unwrap();
    fs::write(f.source.join("extra.dat"), b"extra").unwrap();
    let preview = f.b.preview_save_restore(&s.id).unwrap();
    f.b.restore_save_snapshot(
        RestoreSaveSnapshotRequest {
            snapshot_id: s.id,
            preview_id: preview.preview_id,
            confirmation_token: preview.confirmation_token,
        },
        "test",
        None,
    )
    .unwrap();
    assert!(matching_link(&f.source, &target));
    assert!(!f.source.join("extra.dat").exists());
    assert!(f
        .b
        .delete_save_profile(DeleteProfile {
            profile_id: f.profile.id.clone(),
            confirmed: true
        })
        .is_err());
    f.confirm(f.preview("disconnect"), "local").unwrap();
    assert!(!fs::symlink_metadata(&f.source)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(
        fs::read(f.source.join("slot.dat")).unwrap(),
        b"new progress"
    );
    assert!(target.join("slot.dat").exists());
}
#[test]
fn cloud_choice_keeps_local_safety_backup() {
    let f = Fixture::new();
    let p = f.preview("connect");
    fs::create_dir_all(&p.target).unwrap();
    fs::write(Path::new(&p.target).join("cloud.dat"), b"cloud progress").unwrap();
    let p = f.preview("connect");
    assert!(p.conflict);
    f.confirm(p, "cloud").unwrap();
    assert!(!f.source.join("slot.dat").exists());
    assert!(f.source.join("cloud.dat").exists());
    let snapshots =
        f.b.database()
            .unwrap()
            .save_snapshots(&f.profile.game_id)
            .unwrap();
    assert_eq!(snapshots.len(), 2);
    assert!(snapshots
        .iter()
        .any(|s| s.creation_reason == "safety_before_cloud_sync"));
    assert!(recovery_contains(
        &f.b,
        &f.profile,
        "slot.dat",
        b"local progress"
    ));
    assert!(!fs::read_dir(f.source.parent().unwrap()).unwrap().any(|p| p
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".nekobox-")));
}
#[test]
fn local_choice_preserves_replaced_cloud_directory() {
    let f = Fixture::new();
    let p = f.preview("connect");
    fs::create_dir_all(&p.target).unwrap();
    fs::write(Path::new(&p.target).join("cloud.dat"), b"cloud").unwrap();
    let p = f.preview("connect");
    let parent = Path::new(&p.target).parent().unwrap().to_owned();
    f.confirm(p, "local").unwrap();
    assert!(f.source.join("slot.dat").exists());
    assert!(!f.source.join("cloud.dat").exists());
    assert!(recovery_contains(&f.b, &f.profile, "cloud.dat", b"cloud"));
    assert!(!fs::read_dir(parent).unwrap().any(|p| p
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".nekobox-")));
}
#[test]
fn stale_preview_and_nested_roots_do_not_move_files() {
    let f = Fixture::new();
    let p = f.preview("connect");
    fs::write(f.source.join("slot.dat"), b"changed").unwrap();
    assert!(f.confirm(p, "local").is_err());
    assert!(!fs::symlink_metadata(&f.source)
        .unwrap()
        .file_type()
        .is_symlink());
    f.b.set_cloud_save_root(SetRoot {
        path: f.source.to_str().unwrap().into(),
    })
    .unwrap();
    assert!(f
        .b
        .preview_cloud_save(PreviewRequest {
            profile_id: f.profile.id.clone(),
            action: "connect".into()
        })
        .is_err());
    assert_eq!(fs::read(f.source.join("slot.dat")).unwrap(), b"changed");
}
#[test]
fn changed_root_keeps_existing_binding_and_tampered_link_is_rejected() {
    let f = Fixture::new();
    f.confirm(f.preview("connect"), "local").unwrap();
    let elsewhere = f.root.join("other");
    fs::create_dir(&elsewhere).unwrap();
    f.b.set_cloud_save_root(SetRoot {
        path: elsewhere.to_str().unwrap().into(),
    })
    .unwrap();
    assert!(f.b.cloud_save_status(&f.profile.id).unwrap().available);
    remove_link(&f.source).unwrap();
    create_link(&f.source, &elsewhere).unwrap();
    assert!(!f.b.cloud_save_status(&f.profile.id).unwrap().available);
    assert!(f
        .b
        .check_cloud_saves_before_launch(&f.profile.install_id)
        .is_err());
    assert!(f
        .b
        .create_save_snapshot(
            CreateSnapshot {
                profile_id: f.profile.id.clone(),
                label: None,
                note: None
            },
            "test",
            None
        )
        .is_err());
}
#[test]
fn interrupted_connection_rolls_back_local_and_cloud_and_keeps_evidence() {
    let mut f = Fixture::new();
    let p = f.preview("connect");
    let target = PathBuf::from(&p.target);
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("cloud.dat"), b"cloud").unwrap();
    let j = Journal {
        profile_id: f.profile.id.clone(),
        transaction: super::super::id(),
        binding: Binding {
            source: p.source,
            target: p.target,
            root: f.root.join("sync").to_str().unwrap().into(),
            mode: SyncMode::Link,
            baseline: None,
        },
        action: "connect".into(),
        copy_local: true,
        had_target: true,
        mirror_swaps: Vec::new(),
        layout_version: 0,
    };
    let (original, stage, previous) = paths(&j);
    f.b.database().unwrap().put_setting(JOURNAL, &j).unwrap();
    fs::rename(&f.source, &original).unwrap();
    fs::rename(&target, &previous).unwrap();
    copy_tree(&original, &target).unwrap();
    create_link(&f.source, &target).unwrap();
    let replacement = Backend::open(f.root.join("other-data")).unwrap();
    drop(std::mem::replace(&mut f.b, replacement));
    f.b = Backend::open(f.root.join("data")).unwrap();
    assert!(f
        .b
        .cloud_save_status(&f.profile.id)
        .unwrap()
        .binding
        .is_none());
    assert!(f.source.join("slot.dat").exists());
    assert!(target.join("cloud.dat").exists());
    assert!(!stage.exists());
    assert!(recovery_contains(
        &f.b,
        &f.profile,
        "slot.dat",
        b"local progress"
    ));
    assert!(f
        .b
        .database()
        .unwrap()
        .setting::<Journal>(JOURNAL)
        .unwrap()
        .is_none());
}
#[test]
fn interrupted_disconnect_restores_link_and_preserves_partial_local_copy() {
    let f = Fixture::new();
    let s = f.confirm(f.preview("connect"), "local").unwrap();
    let j = Journal {
        profile_id: f.profile.id.clone(),
        transaction: super::super::id(),
        binding: s.binding.unwrap(),
        action: "disconnect".into(),
        copy_local: false,
        had_target: true,
        mirror_swaps: Vec::new(),
        layout_version: 0,
    };
    let (original, stage, _) = paths(&j);
    f.b.database().unwrap().put_setting(JOURNAL, &j).unwrap();
    fs::rename(&f.source, &original).unwrap();
    copy_tree(Path::new(&j.binding.target), &f.source).unwrap();
    f.b.recover_cloud_saves().unwrap();
    assert!(matching_link(&f.source, Path::new(&j.binding.target)));
    assert!(!stage.exists());
    assert!(recovery_contains(
        &f.b,
        &f.profile,
        "slot.dat",
        b"local progress"
    ));
    assert!(f.b.cloud_save_status(&f.profile.id).unwrap().available);
}

#[test]
fn running_games_and_foreign_recovery_logs_are_blocked() {
    let f = Fixture::new();
    f.b.database()
        .unwrap()
        .begin_session(
            &crate::domain::models::LaunchSession {
                session_id: super::super::id(),
                game_id: f.profile.game_id.clone(),
                install_id: f.profile.install_id.clone(),
                started_at: super::super::now(),
            },
            "fixture.exe",
        )
        .unwrap();
    assert!(f
        .b
        .preview_cloud_save(PreviewRequest {
            profile_id: f.profile.id.clone(),
            action: "connect".into()
        })
        .is_err());
    f.b.database()
        .unwrap()
        .put_setting(
            JOURNAL,
            &serde_json::json!({"untrusted":"imported journal"}),
        )
        .unwrap();
    f.b.database().unwrap().sanitize_import().unwrap();
    assert!(f
        .b
        .database()
        .unwrap()
        .setting::<serde_json::Value>(JOURNAL)
        .unwrap()
        .is_none());
    assert!(f.source.join("slot.dat").exists());
}

#[test]
fn application_backup_can_read_managed_cloud_saves() {
    let f = Fixture::new();
    f.confirm(f.preview("connect"), "local").unwrap();
    let output = f.root.join("exports");
    fs::create_dir(&output).unwrap();
    let result = crate::backend::application_backup::create(
        &f.b,
        crate::backend::application_backup::CreateRequest {
            categories: vec!["current_saves".into()],
            directory: output.to_str().unwrap().into(),
            password: None,
            mode: crate::backend::application_backup::BackupMode::FullBackup,
        },
    )
    .unwrap();
    assert!(Path::new(&result.path).is_file());
    assert!(fs::symlink_metadata(&f.source)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(
        fs::read(f.source.join("slot.dat")).unwrap(),
        b"local progress"
    );
}

#[test]
fn root_game_names_reserve_backup_and_windows_device_names() {
    assert_eq!(name("Backup"), "Backup_");
    assert_eq!(name("CON"), "CON_");
    assert_eq!(name("COM1.txt"), "COM1.txt_");
    assert_eq!(name("游戏A"), "游戏A");
}
#[test]
fn previous_two_level_binding_remains_readable() {
    let f = Fixture::new();
    let mut preview = f.preview("connect");
    let target = f.root.join("sync/Game-old/Game-save");
    {
        let mut manager = f.b.saves.lock().unwrap();
        let pending = manager.cloud_previews.get_mut(&preview.preview_id).unwrap();
        pending.binding.target = path_text(&target).unwrap();
        pending.preview.target = path_text(&target).unwrap();
        preview.target = path_text(&target).unwrap();
    }
    f.confirm(preview, "local").unwrap();
    assert!(f.b.cloud_save_status(&f.profile.id).unwrap().available);
    assert_eq!(resolved(&f.b, &f.profile).unwrap().unwrap(), target);
}

#[test]
fn second_computer_requires_explicit_choice_in_both_setup_orders() {
    for root_first in [false, true] {
        let a = Fixture::new();
        a.confirm(a.preview("connect"), "local").unwrap();
        fs::write(a.source.join("slot.dat"), b"latest progress from A").unwrap();
        // Model the sync client delivering A's files to a different local root on B.
        let shared = a.root.join("computer-B/sync-root");
        fs::create_dir_all(&shared).unwrap();
        copy_tree(
            &a.root.join("sync/星空 _ 故事"),
            &shared.join("星空 _ 故事"),
        )
        .unwrap();
        let game_b = a.root.join("computer-B/game");
        let local_b = game_b.join("Save");
        fs::create_dir_all(&local_b).unwrap();
        fs::write(local_b.join("slot.dat"), b"older progress from B").unwrap();
        fs::write(local_b.join("only-B.dat"), b"keep this in safety copy").unwrap();
        let b = Backend::open(a.root.join("computer-B/data")).unwrap();
        if root_first {
            b.set_cloud_save_root(SetRoot {
                path: path_text(&shared).unwrap(),
            })
            .unwrap();
        }
        let game = crate::backend::scanner::manual_import(
            &b,
            &crate::backend::types::ImportGameRequest {
                directory: path_text(&game_b).unwrap(),
                title: "星空 / 故事".into(),
                game_id: None,
                skip_metadata: true,
            },
        )
        .unwrap();
        if !root_first {
            b.set_cloud_save_root(SetRoot {
                path: path_text(&shared).unwrap(),
            })
            .unwrap();
        }
        assert_ne!(game.summary.id, a.profile.game_id);
        assert!(b.list_save_profiles(&game.summary.id).unwrap().is_empty());
        let profile = b
            .configure_save_profile(ConfigureProfile {
                id: None,
                install_id: game.summary.installations[0].id.clone(),
                source_path: path_text(&local_b).unwrap(),
                backup_before_launch: true,
                backup_after_exit: true,
                retention_count: 10,
            })
            .unwrap();
        assert!(b.cloud_save_status(&profile.id).unwrap().binding.is_none());
        let preview = b
            .preview_cloud_save(PreviewRequest {
                profile_id: profile.id.clone(),
                action: "connect".into(),
            })
            .unwrap();
        assert!(preview.conflict);
        assert_eq!(
            fs::read(local_b.join("slot.dat")).unwrap(),
            b"older progress from B"
        );
        assert_eq!(
            fs::read(shared.join("星空 _ 故事/slot.dat")).unwrap(),
            b"latest progress from A"
        );
        b.confirm_cloud_save(Confirm {
            preview_id: preview.preview_id,
            confirmation_token: preview.confirmation_token,
            choice: "cloud".into(),
        })
        .unwrap();
        let profiles = b.list_save_profiles(&game.summary.id).unwrap();
        assert_eq!(profiles.len(), 1);
        assert_ne!(profiles[0].id, a.profile.id);
        let status = b.cloud_save_status(&profiles[0].id).unwrap();
        assert!(status.available);
        assert_eq!(
            Path::new(&status.binding.unwrap().target),
            shared.join("星空 _ 故事")
        );
        assert_eq!(
            fs::read(local_b.join("slot.dat")).unwrap(),
            b"latest progress from A"
        );
        assert!(!local_b.join("only-B.dat").exists());
        let originals: Vec<_> = fs::read_dir(&game_b)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".nekobox-cloud-original-")
            })
            .collect();
        assert_eq!(originals.len(), 0);
        assert!(recovery_contains(
            &b,
            &profiles[0],
            "slot.dat",
            b"older progress from B"
        ));
        assert!(recovery_contains(
            &b,
            &profiles[0],
            "only-B.dat",
            b"keep this in safety copy"
        ));
        assert!(b
            .database()
            .unwrap()
            .save_snapshots(&game.summary.id)
            .unwrap()
            .iter()
            .any(|s| s.creation_reason == "safety_before_cloud_sync"));
        fs::write(local_b.join("slot.dat"), b"new progress from B").unwrap();
        assert_eq!(
            fs::read(shared.join("星空 _ 故事/slot.dat")).unwrap(),
            b"new progress from B"
        );
        // Delivery back to A belongs to the external sync client.
        fs::copy(
            shared.join("星空 _ 故事/slot.dat"),
            a.source.join("slot.dat"),
        )
        .unwrap();
        assert_eq!(
            fs::read(a.source.join("slot.dat")).unwrap(),
            b"new progress from B"
        );
        b.set_cloud_save_root(SetRoot {
            path: path_text(&shared).unwrap(),
        })
        .unwrap();
        assert_eq!(
            fs::read_dir(&game_b)
                .unwrap()
                .flatten()
                .filter(|e| e
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".nekobox-cloud-original-"))
                .count(),
            0
        );
        drop(b);
    }
}
#[test]
fn explicit_disconnect_is_not_automatically_reconnected() {
    let f = Fixture::new();
    f.confirm(f.preview("connect"), "local").unwrap();
    f.confirm(f.preview("disconnect"), "local").unwrap();
    f.b.set_cloud_save_root(SetRoot {
        path: path_text(&f.root.join("sync")).unwrap(),
    })
    .unwrap();
    assert!(f
        .b
        .cloud_save_status(&f.profile.id)
        .unwrap()
        .binding
        .is_none());
    assert!(!fs::symlink_metadata(&f.source)
        .unwrap()
        .file_type()
        .is_symlink());
}
#[test]
fn peer_folder_without_known_local_save_location_is_not_guessed() {
    let f = Fixture::new();
    f.confirm(f.preview("connect"), "local").unwrap();
    let game_b = f.root.join("B-game");
    fs::create_dir(&game_b).unwrap();
    let b = Backend::open(f.root.join("B-data")).unwrap();
    b.set_cloud_save_root(SetRoot {
        path: path_text(&f.root.join("sync")).unwrap(),
    })
    .unwrap();
    let game = crate::backend::scanner::manual_import(
        &b,
        &crate::backend::types::ImportGameRequest {
            directory: path_text(&game_b).unwrap(),
            title: "星空 / 故事".into(),
            game_id: None,
            skip_metadata: true,
        },
    )
    .unwrap();
    assert!(b.list_save_profiles(&game.summary.id).unwrap().is_empty());
    assert_eq!(
        fs::read(f.source.join("slot.dat")).unwrap(),
        b"local progress"
    );
    drop(b);
}

fn connect_mirror(f: &Fixture) {
    let preview = f.preview("connect");
    f.b.saves
        .lock()
        .unwrap()
        .cloud_previews
        .get_mut(&preview.preview_id)
        .unwrap()
        .binding
        .mode = SyncMode::Mirror;
    f.confirm(preview, "local").unwrap();
}

#[test]
fn removed_profile_binding_does_not_hide_existing_cloud_progress() {
    let f = Fixture::new();
    let target = f.root.join("sync/星空 _ 故事");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("slot.dat"), b"existing cloud progress").unwrap();
    let orphan = Binding {
        source: path_text(&f.source).unwrap(),
        target: path_text(&target).unwrap(),
        root: path_text(&f.root.join("sync")).unwrap(),
        mode: SyncMode::Mirror,
        baseline: None,
    };
    f.b.database()
        .unwrap()
        .put_setting(&key("removed-profile"), &orphan)
        .unwrap();
    f.b.set_cloud_save_root(SetRoot {
        path: path_text(&f.root.join("sync")).unwrap(),
    })
    .unwrap();
    assert!(f
        .b
        .cloud_save_status(&f.profile.id)
        .unwrap()
        .binding
        .is_none());
    let preview = f.preview("connect");
    assert!(preview.conflict);
    assert_eq!(Path::new(&preview.target), target);
    assert_eq!(
        fs::read(f.source.join("slot.dat")).unwrap(),
        b"local progress"
    );
    let status = f.confirm(preview, "cloud").unwrap();
    assert_eq!(Path::new(&status.binding.unwrap().target), target);
    assert_eq!(
        fs::read(f.source.join("slot.dat")).unwrap(),
        b"existing cloud progress"
    );
    assert!(!f
        .root
        .join(format!("sync/星空 _ 故事-{}", f.profile.id))
        .exists());
    assert!(recovery_contains(
        &f.b,
        &f.profile,
        "slot.dat",
        b"local progress"
    ));
}

#[test]
fn live_profile_collision_requires_resolution_without_creating_uuid_folder() {
    let f = Fixture::new();
    let other_source = f.root.join("game/other-save");
    fs::create_dir(&other_source).unwrap();
    let mut other = f.profile.clone();
    other.id = super::super::id();
    other.source_path = path_text(&other_source).unwrap();
    f.b.database().unwrap().store_save_profile(&other).unwrap();
    let preview = f.preview("connect");
    let owner = Binding {
        source: other.source_path,
        target: preview.target.clone(),
        root: path_text(&f.root.join("sync")).unwrap(),
        mode: SyncMode::Mirror,
        baseline: None,
    };
    f.b.database()
        .unwrap()
        .commit_cloud_save(&other.id, Some(&owner))
        .unwrap();
    // Also reject ownership changes between preview and confirmation.
    assert!(f.confirm(preview, "local").is_err());
    assert!(f
        .b
        .preview_cloud_save(PreviewRequest {
            profile_id: f.profile.id.clone(),
            action: "connect".into(),
        })
        .is_err());
    assert_eq!(fs::read_dir(f.root.join("sync")).unwrap().count(), 0);
    assert_eq!(
        fs::read(f.source.join("slot.dat")).unwrap(),
        b"local progress"
    );
}

#[test]
fn similar_game_folder_is_not_adopted_and_complete_title_is_used() {
    let f = Fixture::new();
    let title = format!("{}完整标题", "星".repeat(85));
    // Names beyond the previous 80-character cutoff must remain distinct.
    assert_eq!(name(&title), title);
    let similar = f.root.join("sync/星空 _ 故事-其他版本");
    fs::create_dir(&similar).unwrap();
    fs::write(similar.join("slot.dat"), b"unrelated progress").unwrap();
    let preview = f.preview("connect");
    assert!(!preview.conflict);
    assert_eq!(Path::new(&preview.target), f.root.join("sync/星空 _ 故事"));
    f.confirm(preview, "local").unwrap();
    assert_eq!(
        fs::read(similar.join("slot.dat")).unwrap(),
        b"unrelated progress"
    );
    assert_eq!(
        fs::read(f.source.join("slot.dat")).unwrap(),
        b"local progress"
    );
}

#[test]
fn explicit_mirror_reconcile_repairs_uuid_target_and_retains_both_copies() {
    let f = Fixture::new();
    connect_mirror(&f);
    let mut old =
        f.b.cloud_save_status(&f.profile.id)
            .unwrap()
            .binding
            .unwrap();
    let original_target = PathBuf::from(&old.target);
    let fallback = f.root.join(format!("sync/星空 _ 故事-{}", f.profile.id));
    fs::rename(&original_target, &fallback).unwrap();
    old.target = path_text(&fallback).unwrap();
    f.b.database()
        .unwrap()
        .commit_cloud_save(&f.profile.id, Some(&old))
        .unwrap();
    fs::create_dir(&original_target).unwrap();
    fs::write(original_target.join("slot.dat"), b"real cloud progress").unwrap();
    let preview = f.preview("connect");
    assert_eq!(Path::new(&preview.target), original_target);
    assert!(preview.conflict);
    // Preview itself never changes a binding or either version.
    assert_eq!(
        f.b.cloud_save_status(&f.profile.id)
            .unwrap()
            .binding
            .unwrap(),
        old
    );
    assert_eq!(
        fs::read(f.source.join("slot.dat")).unwrap(),
        b"local progress"
    );
    let status = f.confirm(preview, "cloud").unwrap();
    assert_eq!(Path::new(&status.binding.unwrap().target), original_target);
    assert_eq!(
        fs::read(f.source.join("slot.dat")).unwrap(),
        b"real cloud progress"
    );
    assert_eq!(
        fs::read(fallback.join("slot.dat")).unwrap(),
        b"local progress"
    );
    assert!(recovery_contains(
        &f.b,
        &f.profile,
        "slot.dat",
        b"local progress"
    ));
}
#[test]
fn mirror_mode_pulls_pushes_exact_files_and_keeps_both_sides_on_conflict() {
    let f = Fixture::new();
    connect_mirror(&f);
    let v =
        f.b.cloud_save_status(&f.profile.id)
            .unwrap()
            .binding
            .unwrap();
    let target = PathBuf::from(&v.target);
    assert_eq!(v.mode, SyncMode::Mirror);
    assert!(!fs::symlink_metadata(&f.source)
        .unwrap()
        .file_type()
        .is_symlink());
    fs::write(f.source.join("slot.dat"), b"local progress after game exit").unwrap();
    f.b.automatic_save_backup(&f.profile.install_id, false, "mirror-test", None)
        .unwrap();
    assert_eq!(
        fs::read(target.join("slot.dat")).unwrap(),
        b"local progress after game exit"
    );
    fs::write(target.join("slot.dat"), b"progress from another computer").unwrap();
    fs::write(f.source.join("removed-later.dat"), b"new local file").unwrap();
    // First settle the deliberate divergence explicitly instead of guessing.
    assert!(f
        .b
        .automatic_save_backup(&f.profile.install_id, true, "mirror-test", None)
        .is_err());
    f.confirm(f.preview("connect"), "cloud").unwrap();
    assert!(!f.source.join("removed-later.dat").exists());
    assert_eq!(
        fs::read(f.source.join("slot.dat")).unwrap(),
        b"progress from another computer"
    );
    fs::write(target.join("slot.dat"), b"next cloud progress").unwrap();
    f.b.automatic_save_backup(&f.profile.install_id, true, "mirror-test", None)
        .unwrap();
    assert_eq!(
        fs::read(f.source.join("slot.dat")).unwrap(),
        b"next cloud progress"
    );
    fs::write(target.join("slot.dat"), b"cloud conflict").unwrap();
    fs::write(f.source.join("slot.dat"), b"local conflict").unwrap();
    assert!(f
        .b
        .automatic_save_backup(&f.profile.install_id, true, "mirror-test", None)
        .is_err());
    assert_eq!(
        fs::read(target.join("slot.dat")).unwrap(),
        b"cloud conflict"
    );
    assert_eq!(
        fs::read(f.source.join("slot.dat")).unwrap(),
        b"local conflict"
    );
}
#[test]
fn interrupted_mirror_switch_rolls_back_without_deleting_either_version() {
    let f = Fixture::new();
    connect_mirror(&f);
    let v =
        f.b.cloud_save_status(&f.profile.id)
            .unwrap()
            .binding
            .unwrap();
    let transaction = super::super::id();
    let stage = f
        .source
        .parent()
        .unwrap()
        .join(format!(".nekobox-sync-stage-{transaction}-0"));
    let previous = f
        .source
        .parent()
        .unwrap()
        .join(format!(".nekobox-sync-original-{transaction}-0"));
    copy_tree(&f.source, &stage).unwrap();
    fs::write(stage.join("slot.dat"), b"interrupted new data").unwrap();
    let j = Journal {
        profile_id: f.profile.id.clone(),
        transaction,
        binding: v,
        action: "mirror".into(),
        copy_local: false,
        had_target: true,
        layout_version: 0,
        mirror_swaps: vec![MirrorSwap {
            target: path_text(&f.source).unwrap(),
            stage: path_text(&stage).unwrap(),
            previous: path_text(&previous).unwrap(),
            had_target: true,
        }],
    };
    f.b.database().unwrap().put_setting(JOURNAL, &j).unwrap();
    fs::rename(&f.source, &previous).unwrap();
    fs::rename(&stage, &f.source).unwrap();
    f.b.recover_cloud_saves().unwrap();
    assert_eq!(
        fs::read(f.source.join("slot.dat")).unwrap(),
        b"local progress"
    );
    assert!(!stage.exists());
    assert!(recovery_contains(
        &f.b,
        &f.profile,
        "slot.dat",
        b"interrupted new data"
    ));
}

#[test]
fn central_recovery_archive_can_restore_replaced_cloud_progress() {
    let f = Fixture::new();
    let preview = f.preview("connect");
    fs::create_dir_all(&preview.target).unwrap();
    fs::write(
        Path::new(&preview.target).join("old-cloud.dat"),
        b"older cloud save",
    )
    .unwrap();
    f.confirm(f.preview("connect"), "local").unwrap();
    let snapshots =
        f.b.database()
            .unwrap()
            .save_snapshots(&f.profile.game_id)
            .unwrap();
    let recovery = snapshots
        .iter()
        .find(|s| {
            s.creation_reason == "safety_cloud_recovery"
                && s.label.as_deref() == Some("同步盘原有进度")
        })
        .unwrap();
    let preview = f.b.preview_save_restore(&recovery.id).unwrap();
    assert_eq!(preview.added_files, 1);
    assert_eq!(preview.deleted_files, 1);
    f.b.restore_save_snapshot(
        RestoreSaveSnapshotRequest {
            snapshot_id: recovery.id.clone(),
            preview_id: preview.preview_id,
            confirmation_token: preview.confirmation_token,
        },
        "test",
        None,
    )
    .unwrap();
    assert_eq!(
        fs::read(f.source.join("old-cloud.dat")).unwrap(),
        b"older cloud save"
    );
    assert!(!f.source.join("slot.dat").exists());
    assert!(f.root.join("data/sync-recovery").is_dir());
    assert!(f
        .b
        .database()
        .unwrap()
        .cloud_cleanup_records()
        .unwrap()
        .is_empty());
}
#[test]
fn failed_local_archival_keeps_original_and_retries_after_restart() {
    let mut f = Fixture::new();
    let binding = Binding {
        source: path_text(&f.source).unwrap(),
        target: path_text(&f.root.join("sync/game")).unwrap(),
        root: path_text(&f.root.join("sync")).unwrap(),
        mode: SyncMode::Link,
        baseline: None,
    };
    let j = Journal {
        profile_id: f.profile.id.clone(),
        transaction: super::super::id(),
        binding,
        action: "connect".into(),
        copy_local: true,
        had_target: false,
        mirror_swaps: vec![],
        layout_version: 1,
    };
    let (original, _, _) = paths(&j);
    recovery::prepare_bucket(original.parent().unwrap()).unwrap();
    copy_tree(&f.source, &original).unwrap();
    f.b.database()
        .unwrap()
        .queue_cloud_rollback_cleanup(&serde_json::to_value(&j).unwrap())
        .unwrap();
    fs::write(f.root.join("data/sync-recovery"), b"blocked").unwrap();
    assert!(recovery::finish_pending(&f.b).is_err());
    assert!(original.join("slot.dat").exists());
    assert!(
        f.b.cloud_save_status(&f.profile.id)
            .unwrap()
            .recovery_pending
    );
    fs::remove_file(f.root.join("data/sync-recovery")).unwrap();
    let replacement = Backend::open(f.root.join("other-data")).unwrap();
    drop(std::mem::replace(&mut f.b, replacement));
    f.b = Backend::open(f.root.join("data")).unwrap();
    assert!(!original.parent().unwrap().exists());
    assert!(recovery_contains(
        &f.b,
        &f.profile,
        "slot.dat",
        b"local progress"
    ));
    assert!(
        !f.b.cloud_save_status(&f.profile.id)
            .unwrap()
            .recovery_pending
    );
}
#[test]
fn legacy_cleanup_is_selected_verified_and_rejects_stale_content() {
    let f = Fixture::new();
    let parent = f.root.join("sync");
    let selected = parent.join(format!(".nekobox-cloud-stage-{}", super::super::id()));
    let retained = parent.join(format!(".nekobox-sync-original-{}-0", super::super::id()));
    copy_tree(&f.source, &selected).unwrap();
    copy_tree(&f.source, &retained).unwrap();
    fs::create_dir(parent.join(".nekobox-cloud-stage-not-owned")).unwrap();
    let copies = f.b.list_cloud_recovery_files(&f.profile.id).unwrap();
    assert_eq!(copies.len(), 2);
    let chosen = copies
        .iter()
        .find(|c| Path::new(&c.source_path) == selected)
        .unwrap();
    fs::write(selected.join("slot.dat"), b"changed legacy save").unwrap();
    let q = || recovery::ArchiveLegacy {
        profile_id: f.profile.id.clone(),
        recovery_ids: vec![chosen.recovery_id.clone()],
        confirmed: true,
    };
    assert!(f.b.archive_cloud_recovery_files(q()).is_err());
    assert!(selected.is_dir());
    let copies = f.b.list_cloud_recovery_files(&f.profile.id).unwrap();
    let chosen = copies
        .iter()
        .find(|c| Path::new(&c.source_path) == selected)
        .unwrap();
    assert!(f
        .b
        .archive_cloud_recovery_files(recovery::ArchiveLegacy {
            profile_id: f.profile.id.clone(),
            recovery_ids: vec![chosen.recovery_id.clone()],
            confirmed: false
        })
        .is_err());
    f.b.archive_cloud_recovery_files(recovery::ArchiveLegacy {
        profile_id: f.profile.id.clone(),
        recovery_ids: vec![chosen.recovery_id.clone()],
        confirmed: true,
    })
    .unwrap();
    assert!(!selected.exists());
    assert!(retained.exists());
    assert!(parent.join(".nekobox-cloud-stage-not-owned").exists());
    assert!(recovery_contains(
        &f.b,
        &f.profile,
        "slot.dat",
        b"changed legacy save"
    ));
}
#[test]
fn interrupted_new_layout_is_rolled_back_archived_and_hidden_container_removed() {
    let f = Fixture::new();
    connect_mirror(&f);
    let binding =
        f.b.cloud_save_status(&f.profile.id)
            .unwrap()
            .binding
            .unwrap();
    let transaction = super::super::id();
    let (stage, previous) = recovery::mirror_paths(f.source.parent().unwrap(), &transaction, 0, 1);
    recovery::prepare_bucket(stage.parent().unwrap()).unwrap();
    copy_tree(&f.source, &stage).unwrap();
    fs::write(stage.join("slot.dat"), b"interrupted copy").unwrap();
    let j = Journal {
        profile_id: f.profile.id.clone(),
        transaction,
        binding,
        action: "mirror".into(),
        copy_local: false,
        had_target: true,
        mirror_swaps: vec![MirrorSwap {
            target: path_text(&f.source).unwrap(),
            stage: path_text(&stage).unwrap(),
            previous: path_text(&previous).unwrap(),
            had_target: true,
        }],
        layout_version: 1,
    };
    f.b.database().unwrap().put_setting(JOURNAL, &j).unwrap();
    fs::rename(&f.source, &previous).unwrap();
    fs::rename(&stage, &f.source).unwrap();
    f.b.recover_cloud_saves().unwrap();
    assert_eq!(
        fs::read(f.source.join("slot.dat")).unwrap(),
        b"local progress"
    );
    assert!(!stage.parent().unwrap().exists());
    assert!(recovery_contains(
        &f.b,
        &f.profile,
        "slot.dat",
        b"interrupted copy"
    ));
}

#[test]
fn imported_database_discards_foreign_cleanup_jobs_without_touching_their_paths() {
    let f = Fixture::new();
    let root = f.root.join("sync");
    let j = Journal {
        profile_id: f.profile.id.clone(),
        transaction: super::super::id(),
        binding: Binding {
            source: path_text(&f.source).unwrap(),
            target: path_text(&root.join("game")).unwrap(),
            root: path_text(&root).unwrap(),
            mode: SyncMode::Link,
            baseline: None,
        },
        action: "connect".into(),
        copy_local: true,
        had_target: false,
        mirror_swaps: vec![],
        layout_version: 1,
    };
    let (original, _, _) = paths(&j);
    recovery::prepare_bucket(original.parent().unwrap()).unwrap();
    copy_tree(&f.source, &original).unwrap();
    f.b.database()
        .unwrap()
        .queue_cloud_rollback_cleanup(&serde_json::to_value(&j).unwrap())
        .unwrap();
    f.b.database().unwrap().sanitize_import().unwrap();
    assert!(f
        .b
        .database()
        .unwrap()
        .cloud_cleanup_records()
        .unwrap()
        .is_empty());
    f.b.recover_cloud_saves().unwrap();
    assert!(original.join("slot.dat").exists());
}
