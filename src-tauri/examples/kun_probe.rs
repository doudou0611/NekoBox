//! Opt-in live probe through real import preparation/commit, in a disposable library.
use galgame_manager_lib::backend::{self, import_metadata, metadata_sources, Backend};
use galgame_manager_lib::domain::{protocol::ErrorCode, requests::SearchMetadataRequest};

fn main() {
    let root = std::env::temp_dir().join(format!("neko-kun-probe-{}", backend::id()));
    let result = (|| -> backend::Result<()> {
        let b = Backend::open(root.join("data"))?;
        let mut config = metadata_sources::Config {
            scraper: "kun".into(),
            ..Default::default()
        };
        for source in &mut config.sources {
            source.enabled = source.provider == "kun";
        }
        config.source_timeouts.insert("kun".into(), 30);
        metadata_sources::save(&b, config)?;
        let candidates = metadata_sources::search(
            &b,
            &SearchMetadataRequest {
                manual: true,
                batch_id: None,
                providers: vec!["kun".into()],
                query: "アマカノ2+".into(),
                cache: false,
            },
        )?;
        let candidate = candidates
            .into_iter()
            .find(|c| c.remote_id == "517")
            .ok_or(backend::ServiceError(
                ErrorCode::NotFound,
                "探测未找到目标作品。",
            ))?;
        println!(
            "Kun live candidate: {} {} confidence={}",
            candidate.remote_id, candidate.title, candidate.confidence
        );
        if std::env::args().any(|arg| arg == "--search-only") {
            return Ok(());
        }
        let directory = root.join("game");
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.to_string_lossy().to_string();
        if std::env::args().any(|arg| arg == "--direct") {
            let game = b.database()?.import_installation(
                &directory,
                "diagnostic",
                None,
                galgame_manager_lib::domain::protocol::InstallSource::Manual,
                &[],
                "fixture",
            )?;
            let result = backend::kun::confirm(
                &b,
                &galgame_manager_lib::domain::requests::ConfirmMetadataMatchRequest {
                    game_id: game,
                    provider: "kun".into(),
                    remote_id: "517".into(),
                    manual: true,
                    title_hint: None,
                },
            )?;
            println!("Direct Kun source fetched: {}", result.remote_id);
            return Ok(());
        }
        let batch = import_metadata::begin_batch(&b)?;
        let prepared = import_metadata::prepare(
            &b,
            import_metadata::PrepareRequest {
                manual: true,
                single_source: true,
                title_hint: Some(candidate.title),
                directory: directory.clone(),
                batch_id: Some(batch.batch_id),
                provider: "kun".into(),
                remote_id: "517".into(),
            },
        )?;
        assert!(b.database()?.list_external_sources("uncommitted").is_err());
        let detail = import_metadata::commit(
            &b,
            import_metadata::CommitRequest {
                game_id: None,
                directory,
                title: prepared.title,
                executable_path: None,
                preparation_id: Some(prepared.preparation_id),
            },
        )?;
        for field in [
            "title",
            "title_zh",
            "title_en",
            "description",
            "source_tags",
            "cover_path",
            "developer",
            "release_date",
            "source_rating",
            "expected_play_time",
            "engine",
            "characters",
            "staff",
            "external_refs",
        ] {
            assert!(
                detail
                    .metadata
                    .iter()
                    .any(|f| f.provider == "kun" && f.field == field),
                "missing field {field}"
            );
        }
        let refs = detail
            .metadata
            .iter()
            .find(|f| f.field == "external_refs")
            .unwrap();
        let raw: String = serde_json::from_str(&refs.value).unwrap();
        assert!(raw.contains("v31813") && raw.contains("345691"));
        let cover = detail.summary.cover_url.as_ref().unwrap();
        let size = image::image_dimensions(b.data_directory.join(cover)).unwrap();
        println!(
            "Kun live import committed: {} records, cover={}x{}, refs preserved",
            detail.metadata.len(),
            size.0,
            size.1
        );
        assert!(size.0 >= 500 && size.1 >= 500);
        assert!(b
            .database()?
            .list_external_sources(&detail.summary.id)?
            .iter()
            .any(|s| s.url == "https://www.kungal.com/galgame/517"));
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(root);
    if let Err(error) = result {
        eprintln!("Kun live probe: {:?}: {}", error.0, error.1);
        std::process::exit(1);
    }
}
