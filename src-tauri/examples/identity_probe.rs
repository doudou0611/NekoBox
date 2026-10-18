//! Real-provider smoke test. All records/covers live in a disposable directory.
use galgame_manager_lib::{
    backend::{self, metadata_sources, Backend},
    domain::{
        protocol::{ErrorCode, InstallSource},
        requests::ConfirmMetadataMatchRequest,
    },
};

fn main() {
    let root = std::env::temp_dir().join(format!("neko-identity-probe-{}", backend::id()));
    let started = std::time::Instant::now();
    let result = (|| -> backend::Result<()> {
        let b = Backend::open(root.clone())?;
        let mut config = metadata_sources::Config::default();
        for source in &mut config.sources {
            source.enabled = true;
        }
        for source in metadata_sources::PROVIDERS {
            config.source_timeouts.insert(source.into(), 30);
        }
        metadata_sources::save(&b, config)?;
        let game = b.database()?.import_installation(
            "/identity-probe/game",
            "identity-probe",
            None,
            InstallSource::Manual,
            &[],
            "fixture",
        )?;
        let result = metadata_sources::confirm(
            &b,
            &ConfirmMetadataMatchRequest {
                manual: true,
                title_hint: Some("月に寄りそう乙女の作法".into()),
                game_id: game.clone(),
                provider: "kun".into(),
                remote_id: "39".into(),
            },
        )?;
        let detail = b.database()?.get_game(&game)?;
        let bindings = detail
            .metadata
            .iter()
            .filter_map(|f| {
                f.remote_id
                    .as_ref()
                    .map(|r| (f.provider.clone(), r.clone()))
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        println!(
            "Fetched bindings: {}",
            serde_json::to_string(&bindings).unwrap()
        );
        println!(
            "Source warnings: {}",
            result.supplementation_message.unwrap_or_default()
        );
        for (source, expected) in [("kun", "39"), ("vndb", "v10680"), ("ymgal", "31147")] {
            if bindings.get(source).map(String::as_str) != Some(expected) {
                return Err(backend::ServiceError(
                    ErrorCode::InvalidResponse,
                    "真实刮削的来源 ID 不符合已确认作品。",
                ));
            }
        }
        println!("Elapsed: {:.2}s", started.elapsed().as_secs_f64());
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(root);
    if let Err(e) = result {
        eprintln!("Identity probe failed: {:?}: {}", e.0, e.1);
        std::process::exit(1);
    }
}
