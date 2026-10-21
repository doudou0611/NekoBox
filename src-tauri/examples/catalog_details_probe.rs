//! Opt-in read-only API check in a disposable library; never prints credentials.
use galgame_manager_lib::{
    backend::{self, catalog_community, catalog_story, Backend},
    domain::protocol::InstallSource,
};
fn main() {
    let root = std::env::temp_dir().join(format!("neko-community-probe-{}", backend::id()));
    let result = (|| -> backend::Result<()> {
        let b = Backend::open(root.clone())?;
        let mut config = backend::metadata_sources::get(&b)?;
        config.source_timeouts.insert("kun".into(), 30);
        backend::metadata_sources::save(&b, config)?;
        let game = b.database()?.import_installation(
            "/fixture/community",
            "probe",
            None,
            InstallSource::Manual,
            &[],
            "fixture",
        )?;
        b.database()?.apply_remote_fields(
            &game,
            "kun",
            "517",
            &[("title".into(), "probe".into())],
            &[],
            "2026-10-18T00:00:00Z",
            true,
        )?;
        match catalog_community::reviews(
            &b,
            catalog_community::ReviewsRequest {
                game_id: game.clone(),
                cursor: String::new(),
                refresh: true,
            },
        ) {
            Ok(r) => {
                let s = r.snapshot.unwrap();
                println!(
                    "Public reviews: {} rows; more={}",
                    s.items.len(),
                    s.next_cursor.is_some()
                );
                for row in s.items.iter().take(1) {
                    println!(
                        "Review fields: {:?}",
                        row.as_object().unwrap().keys().collect::<Vec<_>>()
                    );
                }
            }
            Err(e) => println!("Public reviews: {:?} {}", e.0, e.1),
        }
        let story = catalog_story::get(
            &b,
            catalog_story::Request {
                game_id: game.clone(),
                refresh: false,
            },
        )?
        .snapshot
        .unwrap();
        let id = story
            .characters
            .iter()
            .find(|c| {
                c["roster_role"] == "main" && c["voices"].as_array().is_some_and(|v| !v.is_empty())
            })
            .unwrap()["id"]
            .as_str()
            .unwrap();
        let sheet = catalog_community::character(
            &b,
            catalog_community::CharacterRequest {
                game_id: game.clone(),
                character_id: id.into(),
                refresh: true,
            },
        )?;
        println!(
            "Character {}: intros={}, traits={}, birthday={}",
            id,
            sheet.character["intros"].as_array().map_or(0, Vec::len),
            sheet.character["traits"].as_array().map_or(0, Vec::len),
            sheet.character["birthday"]
        );
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(root);
    if let Err(e) = result {
        eprintln!("{:?} {}", e.0, e.1);
        std::process::exit(1);
    }
}
