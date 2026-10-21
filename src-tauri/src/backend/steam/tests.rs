use super::*;
use crate::backend::types::ConfigureInstallationRequest;
use sha2::{Digest, Sha256};
use std::fs;

#[test]
fn store_details_only_supply_a_name_and_identity() {
    let data = serde_json::json!({"123":{"success":true,"data":{"steam_appid":123,"name":"作品","short_description":"<p>中文 &amp; 简介</p>","developers":["开发商"],"publishers":["发行商"],"release_date":{"date":"2024年7月13日"},"metacritic":{"score":85}}}});
    let data = details(&data, "123").unwrap();
    // Steam text stays out of the projection: only the name crosses over.
    assert_eq!(text(data, "name").as_deref(), Some("作品"));
    assert!(details(&serde_json::json!({"123":{"success":false}}), "123").is_err());
    assert!(details(
        &serde_json::json!({"999":{"success":true,"data":{"steam_appid":999,"name":"x"}}}),
        "123"
    )
    .is_err());
}
#[test]
fn modern_covers_use_hashed_assets_with_trusted_host_only() {
    let item = serde_json::json!({"assets":{"asset_url_format":"steam/apps/123/abcd/${FILENAME}","library_capsule":"library.jpg","library_capsule_2x":"https://example.com/library.jpg"}});
    assert_eq!(asset_images(&item,"123", &["library_capsule_2x", "library_capsule"]), vec!["https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/123/abcd/library.jpg"]);
    assert!(!trusted_steam_image(
        "https://cdn.akamai.steamstatic.com.evil.test/steam/apps/123/a.jpg"
    ));
    assert!(!trusted_steam_image(
        "https://user@cdn.akamai.steamstatic.com/steam/apps/123/a.jpg"
    ));
}
#[test]
fn store_details_retry_an_explicit_region_without_changing_language_or_identity() {
    let mut requests = Vec::new();
    let data = store_details_with("1044620", |url| {
        requests.push(url.to_owned());
        if url.ends_with("cc=cn") {
            return Ok(serde_json::json!({"1044620":{"success":false}}));
        }
        Ok(serde_json::json!({"1044620":{"success":true,"data":{
            "steam_appid":1044620,"name":"苍之彼方的四重奏"
        }}}))
    })
    .unwrap();
    assert_eq!(text(&data, "name").as_deref(), Some("苍之彼方的四重奏"));
    assert_eq!(requests.len(), 2);
    assert!(requests[0].ends_with("appids=1044620&l=schinese&cc=cn"));
    assert!(requests[1].ends_with("appids=1044620&l=schinese&cc=us"));
    assert!(store_details_with("1044620", |_| Ok(serde_json::json!({
        "1044620":{"success":true,"data":{"steam_appid":123,"name":"Other game"}}
    })))
    .is_err());
}

#[test]
fn store_details_stop_after_success_or_cancellation() {
    let mut calls = 0;
    store_details_with("123", |_| {
        calls += 1;
        Ok(serde_json::json!({"123":{"success":true,"data":{"steam_appid":123,"name":"作品"}}}))
    })
    .unwrap();
    assert_eq!(calls, 1);
    calls = 0;
    let error = store_details_with("123", |_| {
        calls += 1;
        Err(ServiceError(ErrorCode::Cancelled, "已取消"))
    })
    .unwrap_err();
    assert_eq!(error.0, ErrorCode::Cancelled);
    assert_eq!(calls, 1);
}

#[test]
fn landscape_assets_use_official_hero_without_selecting_the_portrait_capsule() {
    let item = serde_json::json!({"assets":{
        "asset_url_format":"steam/apps/1044620/${FILENAME}?t=1747952729",
        "library_hero":"abcd/library_hero.jpg",
        "library_capsule":"portrait.jpg"
    }});
    assert_eq!(asset_images(&item, "1044620", &["library_hero_2x", "library_hero"]), [
        "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/1044620/abcd/library_hero.jpg?t=1747952729"
    ]);
}
#[test]
fn steam_fastly_images_require_exact_official_hosts_and_asset_paths() {
    for host in [
        "shared.fastly.steamstatic.com",
        "store.fastly.steamstatic.com",
    ] {
        assert!(trusted_steam_image(&format!(
            "https://{host}/store_item_assets/steam/apps/1044620/library.jpg"
        )));
        assert!(!trusted_steam_image(&format!(
            "https://{host}.evil.test/store_item_assets/steam/apps/1044620/library.jpg"
        )));
        assert!(!trusted_steam_image(&format!(
            "http://{host}/steam/apps/1044620/library.jpg"
        )));
        assert!(!trusted_steam_image(&format!(
            "https://{host}/untrusted.jpg"
        )));
    }
}

#[test]
#[ignore = "requires live Steam public APIs; isolated temporary library only"]
fn live_aokana_steam_name_and_cover() {
    let (root, b, _) = fixture();
    let http = client().unwrap();
    let data = store_details_with("1044620", |url| json(&b, &http, url)).unwrap();
    assert_eq!(text(&data, "name").as_deref(), Some("苍之彼方的四重奏"));
    let cover = store_cover(&b, &http, "1044620", &data).unwrap();
    let path = b.data_directory.join(&cover);
    let image = image::open(&path).unwrap();
    assert!(
        image.height() > image.width(),
        "Steam library capsule should be portrait"
    );
    println!(
        "1044620: 苍之彼方的四重奏; cached Steam cover {}x{}",
        image.width(),
        image.height()
    );
    drop(b);
    fs::remove_dir_all(root).unwrap();
}
fn fixture() -> (PathBuf, Backend, String) {
    let root = std::env::temp_dir().join(format!("nb-steam-{}", id()));
    let directory = root.join("Steam/steamapps/common/作品");
    fs::create_dir_all(&directory).unwrap();
    fs::write(
        root.join("Steam/steamapps/appmanifest_123.acf"),
        r#""AppState" { "appid" "123" "name" "本地作品" "installdir" "作品" "StateFlags" "4" }"#,
    )
    .unwrap();
    let backend = Backend::open(root.join("data")).unwrap();
    let directory = path_text(&directory.canonicalize().unwrap()).unwrap();
    (root, backend, directory)
}
fn prepared(b: &Backend, directory: &str, batch: &str) -> import_metadata::Preparation {
    import_metadata::prepare_with(
        b,
        import_metadata::PrepareRequest {
            manual: false,
            single_source: true,
            title_hint: None,
            batch_id: Some(batch.into()),
            directory: directory.into(),
            provider: "steam".into(),
            remote_id: "123".into(),
        },
        |stage, q| {
            let mut encoded = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(2, 2)
                .write_to(&mut encoded, image::ImageFormat::Png)
                .unwrap();
            let bytes = encoded.into_inner();
            let filename = format!("{:x}.png", Sha256::digest(&bytes));
            fs::create_dir_all(stage.data_directory.join("covers")).unwrap();
            let relative = format!("covers/{filename}");
            import_metadata::persist_cover(
                stage,
                &stage.data_directory.join(&relative),
                &bytes,
                &relative,
            )?;
            stage
                .database()?
                .set_metadata_priority(&q.game_id, &["steam".into(), "hikarinagi".into()])?;
            stage.database()?.apply_remote_fields(
                &q.game_id,
                "steam",
                "123",
                &[
                    ("title".into(), "Steam 中文作品".into()),
                    ("cover_path".into(), relative),
                ],
                &[],
                &now(),
                true,
            )?;
            stage.database()?.apply_remote_fields(
                &q.game_id,
                "hikarinagi",
                "456",
                &[
                    ("title_ja".into(), "日本語の作品名".into()),
                    ("title_zh".into(), "其他中文译名".into()),
                    ("title_en".into(), "English Scraped Title".into()),
                ],
                &[],
                &now(),
                true,
            )?;
            bind_community(stage, &q.game_id, "456")?;
            Ok(Some("已关联安利墙".into()))
        },
    )
    .unwrap()
}
#[test]
fn steam_preparation_is_isolated_and_commit_preserves_primary_metadata_and_identity() {
    let (root, b, directory) = fixture();
    let mut settings = crate::backend::app_settings::get(&b).unwrap();
    settings.primary_title_language = crate::backend::app_settings::TitleLanguage::English;
    crate::backend::app_settings::save(&b, settings).unwrap();
    let batch = import_metadata::begin_batch(&b).unwrap().batch_id;
    let prep = prepared(&b, &directory, &batch);
    assert_eq!(prep.title, "Steam 中文作品");
    assert_eq!(b.database().unwrap().home_summary().unwrap().game_count, 0);
    assert!(import_metadata::commit(
        &b,
        import_metadata::CommitRequest {
            game_id: None,
            directory: directory.clone(),
            title: "wrong channel".into(),
            executable_path: None,
            preparation_id: Some(prep.preparation_id.clone())
        }
    )
    .is_err());
    let game = import(
        &b,
        ImportRequest {
            app_id: "123".into(),
            directory: directory.clone(),
            preparation_id: Some(prep.preparation_id.clone()),
        },
    )
    .unwrap()
    .game;
    assert_eq!(game.summary.title, "Steam 中文作品");
    assert_eq!(game.description, None);
    assert_eq!(game.summary.developer, None);
    assert!(game.summary.installations[0].can_launch());
    assert_eq!(
        game.summary.installations[0].steam_app_id.as_deref(),
        Some("123")
    );
    assert!(matches!(
        game.summary.installations[0].source,
        crate::domain::protocol::InstallSource::Steam
    ));
    assert!(game.summary.installations[0].executable_path.is_none());
    let request: ConfigureInstallationRequest = serde_json::from_value(serde_json::json!({"install_id":game.summary.installations[0].id,"executable_path":"","steam_app_id":"123","arguments":["--windowed"],"working_directory":null,"environment":{}})).unwrap();
    let configured = b.configure_installation(&request).unwrap();
    assert!(configured.executable_path.is_none());
    assert_eq!(configured.arguments, vec!["--windowed"]);
    assert_eq!(configured.use_locale_emulator, Some(false));
    let mut wrong = request;
    wrong.steam_app_id = Some("999".into());
    assert!(b.configure_installation(&wrong).is_err());
    metadata_sources::confirm(
        &b,
        &ConfirmMetadataMatchRequest {
            game_id: game.summary.id.clone(),
            provider: "hikarinagi".into(),
            remote_id: "789".into(),
            manual: true,
            title_hint: None,
        },
    )
    .unwrap();
    let rebound = b.database().unwrap().get_game(&game.summary.id).unwrap();
    // The Steam name still owns the display title after a later wall binding.
    assert_eq!(rebound.summary.title, game.summary.title);
    let sources = b
        .database()
        .unwrap()
        .list_external_sources(&game.summary.id)
        .unwrap();
    assert!(sources
        .iter()
        .any(|s| s.provider == "hikarinagi" && s.remote_id.as_deref() == Some("789")));
    assert_eq!(
        metadata_sources::get(&b).unwrap().enabled(),
        vec!["hikarinagi"]
    );
    assert!(import(
        &b,
        ImportRequest {
            app_id: "123".into(),
            directory: directory.clone(),
            preparation_id: None
        }
    )
    .is_err());
    let scan = scan::scan(
        &b,
        scan::ScanRequest {
            steam_path: Some(root.join("Steam").to_string_lossy().into_owned()),
        },
    )
    .unwrap();
    assert_eq!(
        scan.games[0].existing_game_id.as_deref(),
        Some(game.summary.id.as_str())
    );
    import_metadata::cancel_batch(&b, import_metadata::CancelBatch { batch_id: batch }).unwrap();
    assert!(b.data_directory.join(prep.cover_path).is_file());
    drop(b);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn cancelled_steam_preparation_cannot_be_committed() {
    let (root, b, directory) = fixture();
    let batch = import_metadata::begin_batch(&b).unwrap().batch_id;
    let prep = prepared(&b, &directory, &batch);
    import_metadata::cancel_batch(&b, import_metadata::CancelBatch { batch_id: batch }).unwrap();
    assert!(import(
        &b,
        ImportRequest {
            app_id: "123".into(),
            directory,
            preparation_id: Some(prep.preparation_id)
        }
    )
    .is_err());
    assert_eq!(b.database().unwrap().home_summary().unwrap().game_count, 0);
    assert!(!b.data_directory.join(prep.cover_path).exists());
    drop(b);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn multiple_libraries_deduplicate_ids_and_show_corrupt_manifest_warnings_without_writes() {
    let (root, b, _) = fixture();
    let extra = root.join("SteamLibrary");
    fs::create_dir_all(extra.join("steamapps/common/Second")).unwrap();
    fs::write(extra.join("steamapps/appmanifest_124.acf"),r#""AppState" { "appid" "124" "name" "Other Genre" "installdir" "Second" "StateFlags" "4" }"#).unwrap();
    fs::write(extra.join("steamapps/appmanifest_125.acf"),r#""AppState" { "appid" "125" "name" "Downloading" "installdir" "Second" "StateFlags" "2" }"#).unwrap();
    fs::write(extra.join("steamapps/appmanifest_126.acf"), "bad {").unwrap();
    fs::write(
        root.join("Steam/steamapps/libraryfolders.vdf"),
        format!(
            r#""libraryfolders" {{ "0" {{ "path" "{}" }} "1" "{}" "2" {{ "path" "{}" }} }}"#,
            root.join("Steam").display(),
            extra.display(),
            extra.display()
        ),
    )
    .unwrap();
    let result = scan::scan(
        &b,
        scan::ScanRequest {
            steam_path: Some(root.join("Steam").to_string_lossy().into_owned()),
        },
    )
    .unwrap();
    assert_eq!(result.library_count, 2);
    assert_eq!(result.games.len(), 2);
    assert_eq!(result.warnings.len(), 1);
    assert!(result.games.iter().any(|g| g.name == "Other Genre"));
    assert_eq!(b.database().unwrap().home_summary().unwrap().game_count, 0);
    drop(b);
    fs::remove_dir_all(root).unwrap();
}
#[test]
#[ignore = "requires live Steam public APIs; isolated temporary library only"]
fn live_steam_metadata_only_claims_name_and_cover() {
    let (root, b, directory) = fixture();
    let game = b
        .database()
        .unwrap()
        .import_installation(
            &directory,
            "作品",
            None,
            crate::domain::protocol::InstallSource::Manual,
            &[],
            "",
        )
        .unwrap();
    confirm(
        &b,
        &ConfirmMetadataMatchRequest {
            game_id: game.clone(),
            provider: "steam".into(),
            remote_id: "1230140".into(),
            manual: false,
            title_hint: None,
        },
    )
    .unwrap();
    let detail = b.database().unwrap().get_game(&game).unwrap();
    assert!(detail.summary.title.to_lowercase().contains("atri"));
    assert!(b
        .data_directory
        .join(detail.summary.cover_url.unwrap())
        .is_file());
    // Steam contributes a name and a cover only; anything else comes from the scrapers.
    assert!(detail
        .metadata
        .iter()
        .filter(|f| f.provider == "steam")
        .all(|f| matches!(f.field.as_str(), "title" | "cover_path")));
    assert!(
        !modern_covers(&b, &client().unwrap(), "1230140")
            .unwrap()
            .is_empty(),
        "modern StoreBrowse capsule available"
    );
    println!(
        "Steam name and cover verified without claiming store text: {}",
        detail.summary.title
    );
    drop(b);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn store_name_and_cover_win_over_later_source_fields() {
    let (root, b, directory) = fixture();
    let game = b
        .database()
        .unwrap()
        .import_installation(
            &directory,
            "作品",
            None,
            crate::domain::protocol::InstallSource::Manual,
            &[],
            "",
        )
        .unwrap();
    let mut order = vec!["steam".to_owned()];
    order.extend(metadata_sources::get(&b).unwrap().enabled());
    b.database()
        .unwrap()
        .set_metadata_priority(&game, &order)
        .unwrap();
    b.database()
        .unwrap()
        .apply_remote_fields(
            &game,
            "steam",
            "123",
            &[("title".into(), "Steam 商店名".into())],
            &[],
            &now(),
            true,
        )
        .unwrap();
    b.database()
        .unwrap()
        .apply_remote_fields(
            &game,
            "hikarinagi",
            "897",
            &[
                ("title".into(), "安利墙译名".into()),
                ("description".into(), "安利墙简介".into()),
                ("developer".into(), "安利墙开发商".into()),
            ],
            &[],
            &now(),
            true,
        )
        .unwrap();
    let detail = b.database().unwrap().get_game(&game).unwrap();
    assert_eq!(detail.summary.title, "Steam 商店名");
    assert_eq!(detail.description.as_deref(), Some("安利墙简介"));
    assert_eq!(detail.summary.developer.as_deref(), Some("安利墙开发商"));
    drop(b);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn local_only_steam_entry_can_later_receive_store_data_without_freezing_manifest_title() {
    let (root, b, directory) = fixture();
    let game = import(
        &b,
        ImportRequest {
            app_id: "123".into(),
            directory,
            preparation_id: None,
        },
    )
    .unwrap()
    .game;
    assert!(game.summary.installations[0].can_launch());
    b.database()
        .unwrap()
        .apply_remote_fields(
            &game.summary.id,
            "steam",
            "123",
            &[
                ("title".into(), "商店新标题".into()),
                ("description".into(), "商店简介".into()),
            ],
            &[],
            &now(),
            true,
        )
        .unwrap();
    assert_eq!(
        b.database()
            .unwrap()
            .get_game(&game.summary.id)
            .unwrap()
            .summary
            .title,
        "商店新标题"
    );
    drop(b);
    fs::remove_dir_all(root).unwrap();
}
