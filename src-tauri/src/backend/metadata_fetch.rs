//! Optional resources cannot invalidate a completed core response.
use super::*;
use crate::domain::models::MatchResult;
use std::time::{Duration, Instant};

pub(crate) const COVER_BUDGET: Duration = Duration::from_secs(15);

pub(crate) fn cover_scope(b: &Backend) -> Result<Backend> {
    let mut scope = b.clone();
    // This is an independent stage, not an extension of the metadata deadline.
    scope.metadata_deadline = Some(Instant::now() + COVER_BUDGET);
    active(&scope)?;
    Ok(scope)
}

fn active(b: &Backend) -> Result<()> {
    b.ensure_search_active()?;
    if let Some(batch) = &b.import_batch {
        import_metadata::batch_config(b, batch)?;
    }
    Ok(())
}

pub(crate) fn finish(
    b: &Backend,
    mut result: MatchResult,
    metadata: impl FnOnce() -> Result<()> + Send,
    cover: impl FnOnce(&Backend) -> Result<()>,
) -> Result<MatchResult> {
    let (metadata, cover) = std::thread::scope(|scope| {
        let job = scope.spawn(metadata);
        let cover = cover_scope(b).and_then(|scope| cover(&scope));
        let metadata = job
            .join()
            .unwrap_or_else(|_| Err(invalid("附加资料任务异常。")));
        (metadata, cover)
    });
    // The metadata deadline may have expired. Cancellation still forbids publication.
    let mut completed = b.clone();
    completed.metadata_deadline = None;
    active(&completed)?;
    let mut warnings = result
        .supplementation_message
        .take()
        .into_iter()
        .collect::<Vec<_>>();
    for (label, outcome) in [("附加资料", metadata), ("封面", cover)] {
        if let Err(e) = outcome {
            if e.0 == ErrorCode::Cancelled {
                return Err(e);
            }
            warnings.push(format!(
                "{} {label}未完成：{}；已获取资料及原有未更新字段已保留。",
                result.provider, e.1
            ));
        }
    }
    result.supplementation_message = (!warnings.is_empty()).then(|| warnings.join("；"));
    Ok(result)
}

pub(crate) fn cover(
    b: &Backend,
    game: &str,
    provider: &str,
    remote: &str,
    url: Option<&str>,
) -> Result<()> {
    if !metadata_sources::needs_cover(b, game, provider)? {
        return Ok(());
    }
    let Some(url) = url else {
        return Ok(());
    };
    let path = bangumi::cache_image_for(b, provider, url)?;
    active(b)?;
    b.database()?.apply_remote_fields(
        game,
        provider,
        remote,
        &[("cover_path".into(), path)],
        &[],
        &now(),
        false,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    };

    fn fixture() -> (PathBuf, Backend, String, MatchResult) {
        let root = std::env::temp_dir().join(format!("neko-fetch-{}", id()));
        let b = Backend::open(root.clone()).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                "/fixture/fetch",
                "fixture",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "fixture",
            )
            .unwrap();
        let result = b
            .database()
            .unwrap()
            .apply_remote_fields(
                &game,
                "bangumi",
                "123",
                &[
                    ("title".into(), "Core Title".into()),
                    ("description".into(), "Core Summary".into()),
                    ("cover_path".into(), "covers/old.png".into()),
                ],
                &[],
                &now(),
                false,
            )
            .unwrap();
        (root, b, game, result)
    }

    #[test]
    fn expired_metadata_keeps_core_and_cover_has_its_own_budget() {
        let (root, b, game, result) = fixture();
        let mut worker = b.clone();
        worker.metadata_deadline = Some(Instant::now() + Duration::from_millis(40));
        let (ready, wait) = mpsc::channel();
        let result = finish(
            &worker,
            result,
            || {
                std::thread::sleep(Duration::from_millis(80));
                ready.send(()).unwrap();
                worker.ensure_search_active()
            },
            |cover| {
                wait.recv_timeout(Duration::from_secs(2)).unwrap();
                assert!(worker.ensure_search_active().is_err());
                cover.database()?.apply_remote_fields(
                    &game,
                    "bangumi",
                    "123",
                    &[("cover_path".into(), "covers/new.png".into())],
                    &[],
                    &now(),
                    false,
                )?;
                Ok(())
            },
        )
        .unwrap();
        assert!(result.supplementation_message.unwrap().contains("附加资料"));
        let detail = b.database().unwrap().get_game(&game).unwrap();
        assert_eq!(detail.summary.title, "Core Title");
        assert_eq!(detail.description.as_deref(), Some("Core Summary"));
        assert!(detail
            .metadata
            .iter()
            .any(|f| f.field == "cover_path" && f.value.contains("new.png")));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cover_failure_retains_old_cover_and_cancellation_is_not_partial_success() {
        let (root, b, game, result) = fixture();
        let partial = finish(
            &b,
            result,
            || Ok(()),
            |_| Err(ServiceError(ErrorCode::NetworkUnavailable, "图片超时")),
        )
        .unwrap();
        assert!(partial
            .supplementation_message
            .as_deref()
            .unwrap()
            .contains("封面"));
        assert!(b
            .database()
            .unwrap()
            .get_game(&game)
            .unwrap()
            .metadata
            .iter()
            .any(|f| f.field == "cover_path" && f.value.contains("old.png")));
        let flag = Arc::new(AtomicBool::new(false));
        let mut worker = b.clone();
        worker.metadata_search_cancelled = Some(flag.clone());
        let cancelled = finish(
            &worker,
            partial,
            || {
                flag.store(true, Ordering::Release);
                Ok(())
            },
            |_| Ok(()),
        );
        assert_eq!(cancelled.unwrap_err().0, ErrorCode::Cancelled);
        std::fs::remove_dir_all(root).unwrap();
    }
}
