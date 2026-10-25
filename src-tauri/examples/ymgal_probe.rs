//! Isolated live YMGal smoke: public metadata only, no production library writes.
use galgame_manager_lib::{
    backend::{self, Backend},
    domain::{
        protocol::{ErrorCode, InstallSource},
        requests::{ConfirmMetadataMatchRequest, SearchMetadataRequest},
    },
};
fn main() {
    let field_policy = std::env::args().any(|arg| arg == "--field-policy");
    let mixed = field_policy || std::env::args().any(|arg| arg == "--mixed");
    let root = std::env::temp_dir().join(format!("neko-ymgal-probe-{}", backend::id()));
    let result = (|| -> backend::Result<()> {
        let b = Backend::open(root.clone())?;
        let mut config = backend::metadata_sources::Config {
            scraper: "ymgal".into(),
            ..Default::default()
        };
        for s in &mut config.sources {
            s.enabled = s.provider == "ymgal";
        }
        config.source_timeouts.insert("ymgal".into(), 30);
        backend::metadata_sources::save(&b, config)?;
        let candidates = backend::metadata_sources::search(
            &b,
            &SearchMetadataRequest {
                manual: false,
                batch_id: None,
                query: "月に寄りそう乙女の作法".into(),
                providers: vec!["ymgal".into()],
                cache: false,
            },
        )?;
        println!("YMGal live search: {} candidates", candidates.len());
        let candidate = candidates
            .into_iter()
            .find(|c| c.confidence >= 0.95)
            .ok_or(backend::ServiceError(
                ErrorCode::InvalidResponse,
                "探测未找到精确候选。",
            ))?;
        let game = b.database()?.import_installation(
            "C:/ymgal-fixture",
            "ymgal-fixture",
            None,
            InstallSource::Manual,
            &[],
            "fixture",
        )?;
        if mixed {
            let mut config = backend::metadata_sources::get(&b)?;
            config.scraper = "mixed".into();
            for source in &mut config.sources {
                source.enabled =
                    !field_policy || matches!(source.provider.as_str(), "ymgal" | "vndb");
                config
                    .source_timeouts
                    .insert(source.provider.clone(), if field_policy { 30 } else { 15 });
            }
            config.field_orders.insert(
                "description".into(),
                vec![
                    "ymgal".into(),
                    "bangumi".into(),
                    "vndb".into(),
                    "hikarinagi".into(),
                ],
            );
            if field_policy {
                config.field_orders = backend::metadata_sources::FIELDS
                    .into_iter()
                    .map(|field| (field.into(), vec![]))
                    .collect();
                config
                    .field_orders
                    .insert("title".into(), vec!["ymgal".into()]);
                config
                    .field_orders
                    .insert("description".into(), vec!["vndb".into()]);
                config
                    .field_orders
                    .insert("cover".into(), vec!["vndb".into()]);
            }
            backend::metadata_sources::save(&b, config)?;
        }
        let started = std::time::Instant::now();
        let result = backend::metadata_sources::confirm(
            &b,
            &ConfirmMetadataMatchRequest {
                manual: field_policy,
                title_hint: Some(candidate.title),
                game_id: game.clone(),
                provider: "ymgal".into(),
                remote_id: candidate.remote_id,
            },
        )?;
        let detail = b.database()?.get_game(&game)?;
        if mixed {
            println!(
                "Mixed live fetch and merge: {:.2}s, {} sources returned records",
                started.elapsed().as_secs_f64(),
                detail
                    .metadata
                    .iter()
                    .map(|field| &field.provider)
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
            );
            let unchanged = backend::metadata_sources::get(&b)?;
            assert_eq!(
                unchanged.field_orders["description"][0],
                if field_policy { "vndb" } else { "ymgal" }
            );
        }
        if field_policy {
            for (field, provider) in [
                ("title", "ymgal"),
                ("description", "vndb"),
                ("cover", "vndb"),
            ] {
                assert_eq!(detail.metadata_origins[field].provider, provider);
                println!("Manual Mixed policy verified: {field} <- {provider}");
            }
        }
        println!("YMGal live archive: {} fields, title={}, description={}, characters={}, staff={}, cover={}", detail.metadata.len(),detail.summary.title,detail.description.is_some(),detail.extra_metadata.contains_key("characters"),detail.extra_metadata.contains_key("staff"),detail.summary.cover_url.is_some());
        if let Some(warning) = result.supplementation_message {
            println!("YMGal warning: {warning}");
        }
        if detail.description.is_none() || detail.summary.cover_url.is_none() {
            return Err(backend::ServiceError(
                ErrorCode::InvalidResponse,
                "真实探测缺少简介或封面。",
            ));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(root);
    if let Err(e) = result {
        eprintln!("YMGal live probe: {:?}: {}", e.0, e.1);
        std::process::exit(1);
    }
}
