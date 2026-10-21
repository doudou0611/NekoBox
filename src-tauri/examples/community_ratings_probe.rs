//! Opt-in public API probe; all application data stays in a disposable library.
use galgame_manager_lib::backend::{self, kun_ratings, Backend};
use galgame_manager_lib::domain::protocol::InstallSource;
fn main() {
    let root = std::env::temp_dir().join(format!("neko-ratings-probe-{}", backend::id()));
    let result = (|| -> backend::Result<()> {
        let b = Backend::open(root.clone())?;
        let game = b.database()?.import_installation(
            "/fixture/ratings",
            "probe",
            None,
            InstallSource::Manual,
            &[],
            "probe",
        )?;
        b.database()?.apply_remote_fields(
            &game,
            "vndb",
            "v31813",
            &[("title".into(), "probe".into())],
            &[],
            "2026-10-18T00:00:00Z",
            true,
        )?;
        let response = kun_ratings::get(
            &b,
            kun_ratings::Request {
                game_id: game.clone(),
                refresh: true,
            },
        )?;
        let snapshot = response.snapshot.expect("exact reference must resolve");
        assert_eq!(snapshot.remote_id, "517");
        for rating in &snapshot.ratings {
            println!(
                "{}: score={} votes={} buckets={}",
                rating["source"],
                rating["score"],
                rating["vote_count"],
                rating["distribution"].as_array().map_or(0, Vec::len)
            );
        }
        assert!(snapshot
            .ratings
            .iter()
            .any(|r| r["source"] == "erogamescape"
                && r["distribution"]
                    .as_array()
                    .is_some_and(|bins| !bins.is_empty())));
        let cached = kun_ratings::get(
            &b,
            kun_ratings::Request {
                game_id: game.clone(),
                refresh: false,
            },
        )?
        .snapshot
        .unwrap();
        assert!(cached.cached && cached.ratings == snapshot.ratings);
        assert!(!b
            .database()?
            .list_external_sources(&game)?
            .iter()
            .any(|s| s.provider == "kun"));
        println!("Exact lookup, full distributions, offline snapshot and unchanged source bindings verified.");
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(root);
    if let Err(error) = result {
        eprintln!("{:?}: {}", error.0, error.1);
        std::process::exit(1);
    }
}
