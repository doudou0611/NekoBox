//! At most five source workers fetch independently; only the caller merges their results.
use super::*;
use crate::domain::{models::MatchResult, requests::ConfirmMetadataMatchRequest};
use std::collections::BTreeMap;

pub(crate) struct Outcome {
    pub backend: Backend,
    pub remote: Option<String>,
    pub result: Result<MatchResult>,
}

pub(crate) fn gather(
    b: &Backend,
    providers: &[String],
    fetch: impl Fn(&Backend, &str) -> (Option<String>, Result<MatchResult>) + Sync,
) -> Result<BTreeMap<String, Outcome>> {
    b.ensure_search_active()?;
    let mut workers = vec![];
    for provider in providers {
        let mut db = Database::in_memory()?;
        db.restore_verified_snapshot(&*b.database()?)?;
        let mut worker = b.clone();
        worker.db = Arc::new(Mutex::new(db));
        // Each source can fetch its cover without waiting for a higher-priority source.
        worker.metadata_supplement = false;
        workers.push((provider.clone(), worker));
    }
    let outputs = std::thread::scope(|scope| {
        let jobs = workers
            .into_iter()
            .map(|(provider, worker)| {
                let fetch = &fetch;
                scope.spawn(move || {
                    let worker = metadata_sources::source_scope(&worker, &provider)?;
                    let (remote, result) = fetch(&worker, &provider);
                    Ok((
                        provider,
                        Outcome {
                            backend: worker,
                            remote,
                            result,
                        },
                    ))
                })
            })
            .collect::<Vec<_>>();
        jobs.into_iter()
            .map(|job| {
                job.join()
                    .unwrap_or_else(|_| Err(invalid("刮削来源任务异常。")))
            })
            .collect::<Result<BTreeMap<_, _>>>()
    })?;
    b.ensure_search_active()?;
    Ok(outputs)
}

pub(crate) fn bound(
    b: &Backend,
    game: &str,
    bindings: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, Outcome>> {
    let config = metadata_sources::get(b)?;
    let resolved = if config.scraper == "mixed" && !cfg!(test) {
        let detail = b.database()?.get_game(game)?;
        let mut aliases = vec![detail.summary.title];
        aliases.extend(
            detail
                .metadata
                .iter()
                .filter(|f| matches!(f.field.as_str(), "title_zh" | "title_en" | "title_ja"))
                .filter_map(|f| serde_json::from_str::<String>(&f.value).ok()),
        );
        let plan = metadata_identity::resolve(b, bindings.clone(), aliases, &config.enabled())?;
        if let Ok(mut manager) = b.metadata_refresh.lock() {
            for warning in &plan.warnings {
                if manager.state.messages.len() < 100 {
                    manager.state.messages.push(warning.clone());
                }
            }
        }
        Some(plan)
    } else {
        None
    };
    let bindings = resolved.as_ref().map(|p| &p.bindings).unwrap_or(bindings);
    let providers = config
        .enabled()
        .into_iter()
        .filter(|p| bindings.contains_key(p))
        .collect::<Vec<_>>();
    gather(b, &providers, |worker, provider| {
        let remote = bindings[provider].clone();
        let q = ConfirmMetadataMatchRequest {
            manual: false,
            title_hint: None,
            game_id: game.into(),
            provider: provider.into(),
            remote_id: remote.clone(),
        };
        let mut worker = worker.clone();
        if let Some(deadline) = resolved.as_ref().and_then(|p| p.budgets.get(provider)) {
            let deadline = std::time::Instant::now() + *deadline;
            worker.metadata_deadline = Some(
                worker
                    .metadata_deadline
                    .map_or(deadline, |d| d.min(deadline)),
            );
        }
        (
            Some(remote),
            worker
                .ensure_search_active()
                .and_then(|_| metadata_sources::apply(&worker, &q)),
        )
    })
}

pub(crate) fn merge(
    b: &Backend,
    game: &str,
    provider: &str,
    outcome: Outcome,
) -> Result<MatchResult> {
    b.ensure_search_active()?;
    // Fetch deadlines govern new work, not already completed source snapshots.
    let snapshot = outcome
        .backend
        .db
        .lock()
        .map_err(|_| invalid("刮削结果暂时无法读取。"))?;
    b.database()?
        .merge_metadata_provider(game, provider, &snapshot)?;
    outcome.result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};
    struct Fixture {
        root: PathBuf,
        b: Backend,
        game: String,
    }
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("neko-parallel-{}", id()));
            let b = Backend::open(root.clone()).unwrap();
            let game = b
                .database()
                .unwrap()
                .import_installation(
                    "C:/parallel",
                    "parallel",
                    None,
                    crate::domain::protocol::InstallSource::Manual,
                    &[],
                    "fixture",
                )
                .unwrap();
            let mut config = metadata_sources::Config::default();
            config.sources.iter_mut().for_each(|s| s.enabled = true);
            config.field_orders.insert(
                "title".into(),
                vec![
                    "bangumi".into(),
                    "vndb".into(),
                    "ymgal".into(),
                    "hikarinagi".into(),
                ],
            );
            config.field_orders.insert(
                "description".into(),
                vec![
                    "vndb".into(),
                    "bangumi".into(),
                    "ymgal".into(),
                    "hikarinagi".into(),
                ],
            );
            metadata_sources::save(&b, config.clone()).unwrap();
            b.database()
                .unwrap()
                .set_metadata_field_orders(&game, &config.orders())
                .unwrap();
            Self { root, b, game }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
    fn fetched(worker: &Backend, game: &str, provider: &str) -> Result<MatchResult> {
        worker.database()?.apply_remote_fields(
            game,
            provider,
            "1",
            &[
                ("title".into(), format!("{provider} title")),
                ("description".into(), format!("{provider} summary")),
            ],
            &[],
            &now(),
            true,
        )
    }
    #[test]
    fn workers_overlap_and_only_merge_publishes_priority_selected_fields() {
        let f = Fixture::new();
        let providers = metadata_sources::get(&f.b).unwrap().enabled();
        let before =
            serde_json::to_value(f.b.database().unwrap().get_game(&f.game).unwrap()).unwrap();
        let (started, receiver) = mpsc::channel();
        let release = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let mut outputs = std::thread::scope(|scope| {
            let pending = scope.spawn(|| {
                gather(&f.b, &providers, |worker, provider| {
                    started.send(provider.to_owned()).unwrap();
                    let ready = release.0.lock().unwrap();
                    let (ready, _) = release
                        .1
                        .wait_timeout_while(ready, Duration::from_secs(3), |ready| !*ready)
                        .unwrap();
                    if !*ready {
                        return (None, Err(invalid("workers did not overlap")));
                    }
                    (Some("1".into()), fetched(worker, &f.game, provider))
                })
            });
            // All sources must start before any source can finish.
            let all_started =
                (0..providers.len()).all(|_| receiver.recv_timeout(Duration::from_secs(2)).is_ok());
            *release.0.lock().unwrap() = true;
            release.1.notify_all();
            let outputs = pending.join().unwrap().unwrap();
            assert!(all_started);
            outputs
        });
        assert_eq!(
            serde_json::to_value(f.b.database().unwrap().get_game(&f.game).unwrap()).unwrap(),
            before
        );
        for provider in providers.iter().rev() {
            merge(&f.b, &f.game, provider, outputs.remove(provider).unwrap()).unwrap();
        }
        let detail = f.b.database().unwrap().get_game(&f.game).unwrap();
        assert_eq!(detail.summary.title, "bangumi title");
        assert_eq!(detail.description.as_deref(), Some("vndb summary"));
    }
    #[test]
    fn one_sources_deadline_does_not_discard_the_other_result() {
        let f = Fixture::new();
        let mut config = metadata_sources::get(&f.b).unwrap();
        config.source_timeouts.insert("bangumi".into(), 1);
        metadata_sources::save(&f.b, config).unwrap();
        let mut outputs = gather(
            &f.b,
            &["bangumi".into(), "vndb".into()],
            |worker, provider| {
                if provider == "bangumi" {
                    std::thread::sleep(Duration::from_millis(1050));
                }
                (
                    Some("1".into()),
                    worker
                        .ensure_search_active()
                        .and_then(|_| fetched(worker, &f.game, provider)),
                )
            },
        )
        .unwrap();
        assert!(outputs["bangumi"]
            .result
            .as_ref()
            .unwrap_err()
            .1
            .contains("等待超时"));
        assert!(outputs["vndb"].result.is_ok());
        merge(&f.b, &f.game, "vndb", outputs.remove("vndb").unwrap()).unwrap();
        assert_eq!(
            f.b.database()
                .unwrap()
                .get_game(&f.game)
                .unwrap()
                .description
                .as_deref(),
            Some("vndb summary")
        );
    }
    #[test]
    fn completed_source_survives_waiting_past_its_deadline_for_another_source() {
        let f = Fixture::new();
        let mut config = metadata_sources::get(&f.b).unwrap();
        config.source_timeouts.insert("bangumi".into(), 1);
        config.source_timeouts.insert("vndb".into(), 1);
        metadata_sources::save(&f.b, config).unwrap();
        let mut outputs = gather(
            &f.b,
            &["bangumi".into(), "vndb".into()],
            |worker, provider| {
                if provider == "bangumi" {
                    std::thread::sleep(Duration::from_millis(1100));
                }
                (
                    Some("1".into()),
                    worker
                        .ensure_search_active()
                        .and_then(|_| fetched(worker, &f.game, provider)),
                )
            },
        )
        .unwrap();
        assert!(outputs["bangumi"].result.is_err());
        assert!(outputs["vndb"].result.is_ok());
        assert!(outputs["vndb"].backend.ensure_search_active().is_err());
        merge(&f.b, &f.game, "vndb", outputs.remove("vndb").unwrap()).unwrap();
        assert_eq!(
            f.b.database()
                .unwrap()
                .get_game(&f.game)
                .unwrap()
                .description
                .as_deref(),
            Some("vndb summary")
        );
    }
    #[test]
    fn cancellation_discards_all_worker_results() {
        let f = Fixture::new();
        let before =
            serde_json::to_value(f.b.database().unwrap().get_game(&f.game).unwrap()).unwrap();
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut b = f.b.clone();
        b.metadata_search_cancelled = Some(flag.clone());
        let result = gather(
            &b,
            &["bangumi".into(), "vndb".into()],
            |worker, provider| {
                let result = fetched(worker, &f.game, provider);
                flag.store(true, std::sync::atomic::Ordering::Release);
                (Some("1".into()), result)
            },
        );
        assert!(matches!(result, Err(ServiceError(ErrorCode::Cancelled, _))));
        assert_eq!(
            serde_json::to_value(f.b.database().unwrap().get_game(&f.game).unwrap()).unwrap(),
            before
        );
    }
}
