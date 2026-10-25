//! Public API smoke test in a disposable library; never writes the user's library.
use galgame_manager_lib::{
    backend::{self, metadata_sources, Backend},
    domain::{protocol::InstallSource, requests::ConfirmMetadataMatchRequest},
};

fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let provider = args.first().map(String::as_str).unwrap_or("bangumi");
    let remote = args.get(1).map(String::as_str).unwrap_or("297264");
    let budget = args
        .get(2)
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(15);
    let root = std::env::temp_dir().join(format!("neko-scraper-probe-{}", backend::id()));
    let result = (|| -> backend::Result<()> {
        let b = Backend::open(root.clone())?;
        let mut config = metadata_sources::Config {
            scraper: provider.into(),
            ..Default::default()
        };
        for source in &mut config.sources {
            source.enabled = source.provider == provider;
        }
        config.source_timeouts.insert(provider.into(), budget);
        metadata_sources::save(&b, config)?;
        let game = b.database()?.import_installation(
            "/scraper-probe/game",
            "probe",
            None,
            InstallSource::Manual,
            &[],
            "fixture",
        )?;
        let start = std::time::Instant::now();
        let matched = metadata_sources::confirm(
            &b,
            &ConfirmMetadataMatchRequest {
                manual: false,
                title_hint: None,
                game_id: game.clone(),
                provider: provider.into(),
                remote_id: remote.into(),
            },
        )?;
        let detail = b.database()?.get_game(&game)?;
        let fields = detail
            .metadata
            .iter()
            .filter(|f| f.provider == provider)
            .map(|f| f.field.as_str())
            .collect::<Vec<_>>();
        println!(
            "{provider}: {:.2}s; fields={fields:?}",
            start.elapsed().as_secs_f64()
        );
        println!(
            "title={}; cover_cached={}",
            detail.summary.title,
            detail
                .summary
                .cover_url
                .as_deref()
                .is_some_and(|p| b.data_directory.join(p).is_file())
        );
        println!(
            "warnings={}",
            matched.supplementation_message.unwrap_or_default()
        );
        assert!(fields.contains(&"title") || fields.contains(&"title_ja"));
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(root);
    if let Err(e) = result {
        eprintln!("{provider}: {:?}: {}", e.0, e.1);
        std::process::exit(1);
    }
}
