//! Background refresh with immutable task policy and per-game outcomes.
use super::*;
use crate::domain::requests::ConfirmMetadataMatchRequest;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Serialize)]
pub struct Item {
    pub game_id: String,
    pub title: String,
    pub cover_url: Option<String>,
    pub sources: Vec<String>,
    pub status: String,
    pub message: String,
    pub messages: Vec<String>,
}
#[derive(Clone, Default, Serialize)]
pub struct Status {
    pub task_id: String,
    pub status: String,
    pub total: usize,
    pub processed: usize,
    pub succeeded: usize,
    pub skipped: usize,
    pub failed: usize,
    pub current: Option<String>,
    pub messages: Vec<String>,
    pub items: Vec<Item>,
    pub config: Option<metadata_sources::Config>,
}
#[derive(Default)]
pub struct Manager {
    pub state: Status,
    pub cancel: Arc<AtomicBool>,
}
#[derive(Default, Deserialize)]
pub struct PreviewRequest {
    pub config: Option<metadata_sources::Config>,
}
#[derive(Default, Deserialize)]
pub struct Request {
    pub confirmed: bool,
    pub config: Option<metadata_sources::Config>,
    // None means the entire library; an empty explicit selection is invalid.
    pub game_ids: Option<Vec<String>>,
}
fn policy(
    b: &Backend,
    selected: Option<metadata_sources::Config>,
) -> Result<metadata_sources::Config> {
    let mut config = selected
        .map(Ok)
        .unwrap_or_else(|| metadata_sources::get(b))?;
    config.normalize();
    config.validate()?;
    if config.enabled().is_empty() {
        return Err(invalid("请至少选择一项需要更新的资料来源。"));
    }
    Ok(config)
}
fn bindings(db: &Database, game: &str) -> Result<std::collections::BTreeMap<String, String>> {
    let mut sources = db
        .list_external_sources(game)?
        .into_iter()
        .filter(|s| {
            metadata_sources::PROVIDERS.contains(&s.provider.as_str()) || s.provider == "steam"
        })
        .filter_map(|s| Some((s.provider, s.remote_id?)))
        .collect::<std::collections::BTreeMap<_, _>>();
    let detail = db.get_game(game)?;
    if let Some(steam) = detail
        .summary
        .installations
        .iter()
        .find_map(|i| i.steam_app_id.clone())
    {
        sources.entry("steam".into()).or_insert(steam);
    }
    Ok(sources)
}
pub fn preview(b: &Backend, q: PreviewRequest) -> Result<Status> {
    let config = policy(b, q.config)?;
    let db = b.database()?;
    let mut items = vec![];
    for game in db.metadata_refresh_overview_ids()? {
        let detail = db.get_game(&game)?;
        let sources = bindings(&db, &game)?.into_keys().collect::<Vec<_>>();
        let reason = if detail.metadata_locked {
            Some("资料已锁定")
        } else if sources.is_empty() {
            Some("尚未绑定作品来源，请先确认匹配")
        } else {
            None
        };
        items.push(Item {
            game_id: game,
            title: detail.summary.title,
            cover_url: detail.summary.cover_url,
            sources,
            status: if reason.is_some() {
                "skipped"
            } else {
                "queued"
            }
            .into(),
            message: reason.unwrap_or("等待更新").into(),
            messages: vec![],
        });
    }
    Ok(Status {
        status: "ready".into(),
        total: items.len(),
        items,
        config: Some(config),
        ..Default::default()
    })
}
pub fn status(b: &Backend) -> Result<Status> {
    Ok(b.metadata_refresh
        .lock()
        .map_err(|_| invalid("更新服务不可用。"))?
        .state
        .clone())
}
pub fn cancel(b: &Backend) -> Result<bool> {
    let mut manager = b
        .metadata_refresh
        .lock()
        .map_err(|_| invalid("更新服务不可用。"))?;
    if manager.state.status == "running" {
        manager.cancel.store(true, Ordering::Relaxed);
        manager.state.status = "cancelling".into();
    }
    Ok(true)
}
pub fn start(b: &Backend, q: Request) -> Result<Status> {
    if !q.confirmed {
        return Err(invalid("全库更新需要确认。"));
    }
    let mut initial = preview(b, PreviewRequest { config: q.config })?;
    if let Some(selected) = q.game_ids {
        let unique = selected.iter().collect::<std::collections::HashSet<_>>();
        if selected.is_empty()
            || unique.len() != selected.len()
            || selected
                .iter()
                .any(|id| !initial.items.iter().any(|row| &row.game_id == id))
        {
            return Err(invalid("请选择有效且不重复的游戏。"));
        }
        initial.items.retain(|row| selected.contains(&row.game_id));
    }
    if initial.items.is_empty() {
        return Err(invalid("游戏库为空，请先添加游戏。"));
    }
    let config = initial.config.clone().ok_or_else(missing)?;
    let prefs = app_settings::get(b)?;
    let translation = translation::configuration(b)?;
    let mut manager = b
        .metadata_refresh
        .lock()
        .map_err(|_| invalid("更新服务不可用。"))?;
    if matches!(manager.state.status.as_str(), "running" | "cancelling") {
        return Err(invalid("已有元数据更新正在进行。"));
    }
    manager.cancel = Arc::new(AtomicBool::new(false));
    let cancelled = manager.cancel.clone();
    initial.task_id = id();
    initial.status = "running".into();
    initial.total = initial.items.len();
    initial.skipped = initial
        .items
        .iter()
        .filter(|i| i.status == "skipped")
        .count();
    initial.processed = initial.skipped;
    manager.state = initial.clone();
    drop(manager);
    let mut b = b.clone();
    b.metadata_snapshot = Some(config.clone());
    b.app_settings_snapshot = Some(prefs);
    b.translation_snapshot = Some(translation);
    std::thread::spawn(move || run(&b, &cancelled, update_game));
    Ok(initial)
}
pub(crate) fn record_message(b: &Backend, message: String) {
    if let Ok(mut manager) = b.metadata_refresh.lock() {
        if let Some(row) = manager
            .state
            .items
            .iter_mut()
            .find(|row| row.status == "running")
        {
            if row.messages.len() < 30 {
                row.messages.push(message.clone());
            }
        }
        if manager.state.messages.len() < 100 {
            manager.state.messages.push(message);
        }
    }
}
fn run(
    b: &Backend,
    cancelled: &Arc<AtomicBool>,
    update: impl Fn(&Backend, &str, &Arc<AtomicBool>) -> Result<Option<String>>,
) {
    let items = match status(b) {
        Ok(s) => s.items,
        Err(_) => return,
    };
    for (index, item) in items.iter().enumerate() {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        if item.status == "skipped" {
            continue;
        }
        if let Ok(mut m) = b.metadata_refresh.lock() {
            m.state.current = Some(item.title.clone());
            m.state.items[index].status = "running".into();
            m.state.items[index].message = "正在获取资料与缓存图片…".into();
        } else {
            return;
        }
        let result = update(b, &item.game_id, cancelled);
        if let Ok(mut m) = b.metadata_refresh.lock() {
            // Do not publish an update that was cancelled before commit.
            match result {
                Err(e) if e.0 == ErrorCode::Cancelled => {
                    cancelled.store(true, Ordering::Relaxed);
                    break;
                }
                Ok(skip) => {
                    let row_status = if skip.is_some() {
                        m.state.skipped += 1;
                        "skipped"
                    } else {
                        m.state.succeeded += 1;
                        "succeeded"
                    };
                    m.state.items[index].status = row_status.into();
                    m.state.items[index].message = skip.unwrap_or_else(|| "资料已更新".into());
                }
                Err(e) => {
                    m.state.failed += 1;
                    m.state.items[index].status = "failed".into();
                    m.state.items[index].message = format!("{} 原资料已保留。", e.1);
                }
            }
            m.state.processed += 1;
        }
    }
    if let Ok(mut m) = b.metadata_refresh.lock() {
        for item in &mut m.state.items {
            if matches!(item.status.as_str(), "queued" | "running") {
                item.status = "cancelled".into();
                item.message = "已停止，本部作品未写入更新".into();
            }
        }
        m.state.status = if cancelled.load(Ordering::Relaxed) {
            "cancelled"
        } else {
            "completed"
        }
        .into();
        m.state.current = None;
    }
}
fn update_game(b: &Backend, game: &str, cancelled: &Arc<AtomicBool>) -> Result<Option<String>> {
    update_game_with(b, game, cancelled, metadata_parallel::bound)
}
fn update_game_with(
    b: &Backend,
    game: &str,
    cancelled: &Arc<AtomicBool>,
    fetch: impl FnOnce(
        &Backend,
        &str,
        &std::collections::BTreeMap<String, String>,
    ) -> Result<std::collections::BTreeMap<String, metadata_parallel::Outcome>>,
) -> Result<Option<String>> {
    let config = metadata_sources::get(b)?;
    let prefs = app_settings::get(b)?;
    let translation = translation::configuration(b)?;
    let detail = b.database()?.get_game(game)?;
    if detail.metadata_locked {
        return Ok(Some("资料已锁定".into()));
    }
    let bindings = bindings(&*b.database()?, game)?;
    if bindings.is_empty() {
        return Ok(Some("尚未绑定作品来源".into()));
    }
    let expected = serde_json::to_string(&detail.metadata).map_err(|_| invalid("资料无效。"))?;
    let mut stage = b.clone();
    let mut db = Database::in_memory()?;
    db.restore_verified_snapshot(&*b.database()?)?;
    let cache_before = db.metadata_cache_snapshot()?;
    let mut original = Database::in_memory()?;
    original.restore_verified_snapshot(&db)?;
    db.clear_refresh_cache(game)?;
    db.save_translation_config(&translation.0)?;
    stage.db = Arc::new(Mutex::new(db));
    stage
        .database()?
        .set_metadata_priority(game, &config.enabled())?;
    stage
        .database()?
        .set_metadata_field_orders(game, &config.orders())?;
    stage.metadata_search_cancelled = Some(cancelled.clone());
    let mut fetched_sources = fetch(&stage, game, &bindings)?;
    let mut last = None;
    let mut accepted = vec![];
    let mut failed = vec![];
    for provider in config.enabled() {
        if cancelled.load(Ordering::Relaxed) {
            return Err(ServiceError(ErrorCode::Cancelled, "更新已取消。"));
        }
        let Some(remote) = fetched_sources
            .get(&provider)
            .and_then(|o| o.remote.clone())
        else {
            continue;
        };
        let q = ConfirmMetadataMatchRequest {
            manual: false,
            title_hint: None,
            game_id: game.to_owned(),
            provider: provider.clone(),
            remote_id: remote,
        };
        let mut task_orders = config.orders();
        for order in task_orders.values_mut() {
            order.retain(|p| !failed.contains(p));
        }
        stage
            .database()?
            .set_metadata_field_orders(game, &task_orders)?;
        let fetched = metadata_parallel::merge(
            &stage,
            game,
            &provider,
            fetched_sources.remove(&provider).ok_or_else(missing)?,
        );
        match fetched {
            Ok(matched) => {
                if let Some(message) = &matched.supplementation_message {
                    record_message(b, format!("{}：{message}", detail.summary.title));
                }
                accepted.push(provider.clone());
                last = Some((q, matched));
            }
            Err(e) => {
                if e.0 == ErrorCode::Cancelled {
                    return Err(e);
                }
                failed.push(provider.clone());
                record_message(b, format!("{} · {provider}：{}", detail.summary.title, e.1));
            }
        }
    }

    if last.is_none() {
        return Err(ServiceError(
            ErrorCode::NetworkUnavailable,
            "所选来源未返回可用资料，已保留原值。",
        ));
    }
    let refreshed = stage.database()?.get_game(game)?;
    let mut orders = config.orders();
    metadata_sources::prefer_fresh_fields(
        &mut orders,
        &accepted,
        &detail.metadata,
        &refreshed.metadata,
    );
    stage
        .database()?
        .delete_setting(&format!("metadata.override_groups.{game}"))?;
    stage.database()?.set_metadata_field_orders(game, &orders)?;
    if config.orders().values().any(Vec::is_empty) {
        let selected = config
            .orders()
            .into_iter()
            .filter_map(|(field, order)| (!order.is_empty()).then_some(field))
            .collect::<Vec<_>>();
        stage
            .database()?
            .retain_metadata_groups(game, &original, &selected)?;
    }
    let cap = app_settings::get(&stage)?.tag_limit;
    stage.database()?.limit_source_tags(game, cap)?;
    if let Some((q, mut matched)) = last {
        translation::complete(&stage, &q, &mut matched);
        if let Some(message) = matched.translation_message {
            record_message(b, format!("{}：{message}", detail.summary.title));
        }
    }

    if cancelled.load(Ordering::Relaxed) {
        return Err(ServiceError(ErrorCode::Cancelled, "更新已取消。"));
    }
    super::showroom_art::prefetch(&stage, game)?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(ServiceError(ErrorCode::Cancelled, "更新已取消。"));
    }
    // Read live display preferences before taking the write guard. Tasks keep their
    // fetch snapshot, while a user changing title language still gets the current projection.
    let mut live = b.clone();
    live.app_settings_snapshot = None;
    let current_language = app_settings::get(&live)?.primary_title_language;
    let mut database = b.database()?;
    database.commit_metadata_refresh_with_cache(
        game,
        &expected,
        &*stage.database()?,
        &config.enabled(),
        Some(&cache_before),
    )?;
    if prefs.primary_title_language != current_language {
        database.project_title(game, current_language)?;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture {
        root: PathBuf,
        b: Backend,
        next_source_id: std::cell::Cell<u64>,
    }
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("gm-refresh-{}", id()));
            Self {
                b: Backend::open(root.clone()).unwrap(),
                root,
                next_source_id: std::cell::Cell::new(0),
            }
        }
        fn game(&self, name: &str) -> String {
            self.b
                .database()
                .unwrap()
                .import_installation(
                    &format!("C:/refresh/{name}"),
                    name,
                    None,
                    crate::domain::protocol::InstallSource::Manual,
                    &[],
                    "fixture",
                )
                .unwrap()
        }
        fn bind(&self, game: &str) {
            let remote_id = self.next_source_id.get() + 1;
            self.next_source_id.set(remote_id);
            self.b
                .database()
                .unwrap()
                .apply_remote_fields(
                    game,
                    "bangumi",
                    &remote_id.to_string(),
                    &[("title".into(), "Original".into())],
                    &[],
                    &now(),
                    true,
                )
                .unwrap();
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
    #[test]
    fn overview_includes_locked_and_unbound_rows_without_mutating_preferences() {
        let f = Fixture::new();
        let ready = f.game("ready");
        f.bind(&ready);
        let locked = f.game("locked");
        f.bind(&locked);
        f.b.database()
            .unwrap()
            .put_setting(&format!("metadata.locked.{locked}"), &true)
            .unwrap();
        let unbound = f.game("unbound");
        let before = serde_json::to_value(metadata_sources::get(&f.b).unwrap()).unwrap();
        let mut config = metadata_sources::Config {
            scraper: "vndb".into(),
            ..Default::default()
        };
        config
            .sources
            .iter_mut()
            .for_each(|s| s.enabled = s.provider == "vndb");
        let preview = preview(
            &f.b,
            PreviewRequest {
                config: Some(config),
            },
        )
        .unwrap();
        assert_eq!(preview.total, 3);
        assert_eq!(
            preview
                .items
                .iter()
                .find(|r| r.game_id == ready)
                .unwrap()
                .status,
            "queued"
        );
        assert_eq!(
            preview
                .items
                .iter()
                .find(|r| r.game_id == locked)
                .unwrap()
                .message,
            "资料已锁定"
        );
        assert!(preview
            .items
            .iter()
            .find(|r| r.game_id == unbound)
            .unwrap()
            .message
            .contains("尚未绑定"));
        assert_eq!(
            serde_json::to_value(metadata_sources::get(&f.b).unwrap()).unwrap(),
            before
        );
        assert_eq!(preview.config.unwrap().enabled(), vec!["vndb"]);
    }
    #[test]
    fn requested_policy_is_snapshotted_and_invalid_selections_are_rejected() {
        let f = Fixture::new();
        let game = f.game("unbound");
        let mut config = metadata_sources::Config::default();
        config.sources.iter_mut().for_each(|s| s.enabled = true);
        config
            .field_orders
            .insert("description".into(), vec!["vndb".into(), "bangumi".into()]);
        config.field_orders.insert("cover".into(), vec![]);
        for ids in [
            vec![],
            vec!["missing".into()],
            vec![game.clone(), game.clone()],
        ] {
            assert!(start(
                &f.b,
                Request {
                    confirmed: true,
                    game_ids: Some(ids),
                    ..Default::default()
                }
            )
            .is_err());
        }
        let state = start(
            &f.b,
            Request {
                confirmed: true,
                config: Some(config.clone()),
                game_ids: Some(vec![game]),
            },
        )
        .unwrap();
        assert!(!state.task_id.is_empty());
        metadata_sources::save(&f.b, metadata_sources::Config::default()).unwrap();
        assert_eq!(
            serde_json::to_value(status(&f.b).unwrap().config).unwrap(),
            serde_json::to_value(Some(config)).unwrap()
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while status(&f.b).unwrap().status == "running" {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    #[test]
    fn runner_keeps_per_game_outcomes_and_cancellation_retains_completed_rows() {
        let f = Fixture::new();
        let ids = [
            f.game("success"),
            f.game("failure"),
            f.game("stopped"),
            f.game("pending"),
        ];
        for game in &ids {
            f.bind(game);
        }
        let mut initial = preview(&f.b, PreviewRequest::default()).unwrap();
        initial.status = "running".into();
        initial
            .items
            .sort_by_key(|row| ids.iter().position(|id| id == &row.game_id).unwrap());
        f.b.metadata_refresh.lock().unwrap().state = initial;
        let cancelled = f.b.metadata_refresh.lock().unwrap().cancel.clone();
        run(&f.b, &cancelled, |backend, game, cancelled| {
            if game == ids[0] {
                return Ok(None);
            }
            if game == ids[1] {
                return Err(ServiceError(ErrorCode::NetworkUnavailable, "来源不可用"));
            }
            cancel(backend).unwrap();
            assert_eq!(status(backend).unwrap().status, "cancelling");
            assert!(start(
                backend,
                Request {
                    confirmed: true,
                    ..Default::default()
                }
            )
            .is_err());
            assert!(cancelled.load(Ordering::Relaxed));
            Err(ServiceError(ErrorCode::Cancelled, "已取消"))
        });
        let state = status(&f.b).unwrap();
        assert_eq!((state.processed, state.succeeded, state.failed), (2, 1, 1));
        assert_eq!(state.status, "cancelled");
        assert_eq!(
            state
                .items
                .iter()
                .filter(|r| r.status == "cancelled")
                .count(),
            2
        );
        assert!(state
            .items
            .iter()
            .any(|r| r.status == "failed" && r.message.contains("原资料已保留")));
    }
    #[test]
    fn refresh_uses_task_order_preserves_excluded_fields_and_applies_single_source_to_steam_games()
    {
        for single in [false, true] {
            let f = Fixture::new();
            let game = f.game("bound");
            f.bind(&game);
            f.b.database()
                .unwrap()
                .apply_remote_fields(
                    &game,
                    "steam",
                    "1044620",
                    &[("title".into(), "Steam title".into())],
                    &[],
                    &now(),
                    true,
                )
                .unwrap();
            f.b.database()
                .unwrap()
                .apply_remote_fields(
                    &game,
                    "bangumi",
                    "123",
                    &[("description".into(), "Old description".into())],
                    &[],
                    &now(),
                    true,
                )
                .unwrap();
            assert_eq!(
                f.b.database()
                    .unwrap()
                    .get_game(&game)
                    .unwrap()
                    .description
                    .as_deref(),
                Some("Old description"),
                "initial description"
            );
            let mut snapshot = f.b.clone();
            let mut config = metadata_sources::Config::default();
            config
                .sources
                .iter_mut()
                .for_each(|s| s.enabled = ["bangumi", "vndb"].contains(&s.provider.as_str()));
            config.field_orders.insert("description".into(), vec![]);
            config
                .field_orders
                .insert("developer".into(), vec!["vndb".into(), "bangumi".into()]);
            config.background_art.cache_on_scrape = false;
            if single {
                config.scraper = "bangumi".into();
            }
            snapshot.metadata_snapshot = Some(config);
            let cancelled = Arc::new(AtomicBool::new(false));
            update_game_with(&snapshot, &game, &cancelled, |stage, game, _| {
                let enabled = metadata_sources::get(stage)?.enabled();
                assert_eq!(enabled.len(), if single { 1 } else { 2 });
                metadata_parallel::gather(stage, &enabled, |worker, provider| {
                    (
                        Some(if provider == "vndb" { "v123" } else { "123" }.into()),
                        worker.database().unwrap().apply_remote_fields(
                            game,
                            provider,
                            if provider == "vndb" { "v123" } else { "123" },
                            &[
                                ("description".into(), "Fresh description".into()),
                                ("developer".into(), format!("{provider} Studio")),
                            ],
                            &[],
                            &now(),
                            true,
                        ),
                    )
                })
            })
            .unwrap();
            let detail = f.b.database().unwrap().get_game(&game).unwrap();
            assert_eq!(
                detail.summary.developer.as_deref(),
                Some(if single {
                    "bangumi Studio"
                } else {
                    "vndb Studio"
                })
            );
            assert_eq!(
                detail.description.as_deref(),
                Some(if single {
                    "Fresh description"
                } else {
                    "Old description"
                })
            );
            assert_eq!(metadata_sources::get(&f.b).unwrap().scraper, "mixed");
        }
    }
    #[test]
    fn cancelled_fetch_never_publishes_staged_metadata() {
        let f = Fixture::new();
        let game = f.game("cancelled");
        f.bind(&game);
        let original =
            serde_json::to_value(f.b.database().unwrap().get_game(&game).unwrap()).unwrap();
        let cancelled = Arc::new(AtomicBool::new(false));
        let outcome = update_game_with(&f.b, &game, &cancelled, |stage, game, _| {
            stage.database()?.apply_remote_fields(
                game,
                "bangumi",
                "123",
                &[("description".into(), "Do not publish".into())],
                &[],
                &now(),
                true,
            )?;
            cancelled.store(true, Ordering::Relaxed);
            Ok(Default::default())
        });
        assert_eq!(outcome.unwrap_err().0, ErrorCode::Cancelled);
        assert_eq!(
            serde_json::to_value(f.b.database().unwrap().get_game(&game).unwrap()).unwrap(),
            original
        );
    }
    #[test]
    fn unbound_games_are_skipped_without_guessing_a_remote_match() {
        let root = std::env::temp_dir().join(format!("gm-refresh-{}", id()));
        let b = Backend::open(root.clone()).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                "C:/missing/game",
                "Original",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "fixture",
            )
            .unwrap();
        assert!(start(
            &b,
            Request {
                confirmed: false,
                ..Default::default()
            }
        )
        .is_err());
        assert_eq!(
            start(
                &b,
                Request {
                    confirmed: true,
                    ..Default::default()
                }
            )
            .unwrap()
            .total,
            1
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let state = status(&b).unwrap();
            if state.status != "running" {
                assert_eq!(state.status, "completed");
                assert_eq!(state.processed, 1);
                assert_eq!(state.skipped, 1);
                assert_eq!(state.succeeded, 0);
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            b.database().unwrap().get_game(&game).unwrap().summary.title,
            "Original"
        );
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
}
