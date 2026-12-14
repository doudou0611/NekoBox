use super::*;
use std::{cell::RefCell, fs};
struct Fixture {
    root: PathBuf,
    b: Backend,
    game: String,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(id());
        let b = Backend::open(root.join("data")).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                "/fixture/game",
                "game",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "",
            )
            .unwrap();
        Self { root, b, game }
    }
    fn request(&self) -> ConfirmMetadataMatchRequest {
        ConfirmMetadataMatchRequest {
            manual: false,
            title_hint: None,
            game_id: self.game.clone(),
            provider: "hikarinagi".into(),
            remote_id: "1".into(),
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
#[test]
#[ignore = "live public YMGal archive; isolated data directory"]
fn live_ymgal_public_search() {
    let f = Fixture::new();
    let rows = ymgal::search_archive(&f.b, "ATRI").unwrap();
    assert!(rows
        .iter()
        .any(|row| row.title.to_uppercase().contains("ATRI")));
}

#[test]
#[ignore = "live public VNDB search and cover; isolated data directory"]
fn live_vndb_search_and_cover() {
    let f = Fixture::new();
    let rows = vndb::search(
        &f.b,
        &SearchMetadataRequest {
            manual: true,
            batch_id: None,
            query: "ATRI".into(),
            providers: vec!["vndb".into()],
            cache: false,
        },
    )
    .unwrap();
    let entry = rows.iter().find(|row| row.remote_id == "v27448").unwrap();
    bangumi::cache_image_for(&f.b, "vndb", entry.cover_url.as_deref().unwrap()).unwrap();
}

#[test]
fn banner_has_a_longer_transfer_budget_but_respects_outer_deadlines() {
    use std::time::{Duration, Instant};
    let mut f = Fixture::new();
    assert!(remaining(&source_scope(&f.b, "potatovn").unwrap()) > Duration::from_secs(30));
    assert!(remaining(&source_scope(&f.b, "vndb").unwrap()) <= Duration::from_secs(15));
    f.b.metadata_deadline = Some(Instant::now() + Duration::from_secs(2));
    assert_eq!(
        source_scope(&f.b, "potatovn").unwrap().metadata_deadline,
        f.b.metadata_deadline
    );
}

fn apply_fields(
    b: &Backend,
    q: &ConfirmMetadataMatchRequest,
    chinese: bool,
) -> Result<MatchResult> {
    b.database()?.apply_remote_fields(
        &q.game_id,
        &q.provider,
        &q.remote_id,
        &[
            ("title".into(), "Shared Title".into()),
            (
                "description".into(),
                if chinese {
                    "这是来源维护的中文简介，人物名字也保留中文。"
                } else {
                    "This is an English source summary."
                }
                .into(),
            ),
            (
                "publisher".into(),
                if chinese {
                    "中文发行商"
                } else {
                    "Foreign Publisher"
                }
                .into(),
            ),
        ],
        &[],
        &now(),
        true,
    )
}
fn candidate(provider: &str, remote: &str) -> MetadataCandidate {
    MetadataCandidate {
        title_ja: None,
        title_zh: None,
        title_en: None,
        provider: provider.into(),
        remote_id: remote.into(),
        title: "Shared Title".into(),
        subtitle: None,
        cover_url: None,
        has_chinese_description: None,
        confidence: 1.0,
        matched_fields: vec![],
        explanation: String::new(),
        fetched_at: now(),
        cached: false,
    }
}
// Multi-source scenarios explicitly opt in instead of depending on production defaults.
fn all_sources() -> Config {
    let mut config = Config::default();
    // Scenarios below intentionally use this order, independently of new-user defaults.
    config
        .sources
        .sort_by_key(|s| PROVIDERS.iter().position(|p| *p == s.provider).unwrap());
    for source in &mut config.sources {
        source.enabled = !matches!(source.provider.as_str(), "ymgal" | "kun");
    }
    config
}

#[test]
fn partial_refresh_prefers_fresh_fallback_fields_over_retained_stale_fields() {
    let f = Fixture::new();
    let mut config = all_sources();
    config
        .sources
        .iter_mut()
        .for_each(|s| s.enabled = matches!(s.provider.as_str(), "hikarinagi" | "bangumi"));
    save(&f.b, config).unwrap();
    f.b.database()
        .unwrap()
        .apply_remote_fields(
            &f.game,
            "hikarinagi",
            "1",
            &[
                ("title".into(), "Shared Title".into()),
                ("characters".into(), "Old Characters".into()),
                ("cover_path".into(), "covers/old.png".into()),
            ],
            &[],
            "2020-01-01T00:00:00Z",
            false,
        )
        .unwrap();
    confirm_with(
        &f.b,
        &f.request(),
        |b, q| {
            let mut fields = vec![("title".into(), "Shared Title".into())];
            if q.provider == "hikarinagi" {
                fields.push((
                    "cover_url".into(),
                    "https://example.invalid/new-image".into(),
                ));
            } else {
                fields.extend([
                    ("characters".into(), "New Characters".into()),
                    ("cover_path".into(), "covers/new.png".into()),
                ]);
            }
            b.database()?.apply_remote_fields(
                &q.game_id,
                &q.provider,
                &q.remote_id,
                &fields,
                &[],
                "2026-10-18T00:00:00Z",
                false,
            )
        },
        |_, q| Ok(vec![candidate(&q.providers[0], "2")]),
        true,
        false,
    )
    .unwrap();
    let detail = f.b.database().unwrap().get_game(&f.game).unwrap();
    for group in ["characters", "cover"] {
        assert_eq!(
            detail.metadata_origins[group].provider, "bangumi",
            "{group} must use a fresh result"
        );
    }
    assert!(detail.metadata.iter().any(|v| v.provider == "hikarinagi"
        && v.field == "characters"
        && v.value.contains("Old Characters")));
    // If no source refreshed these fields, the configured order still preserves old data.
    let before = f.b.database().unwrap().get_game(&f.game).unwrap();
    let mut orders = get(&f.b).unwrap().orders();
    prefer_fresh_fields(
        &mut orders,
        &["hikarinagi".into(), "bangumi".into()],
        &before.metadata,
        &before.metadata,
    );
    assert_eq!(orders["characters"][0], "hikarinagi");
}

#[test]
fn import_candidates_prefer_catalog_without_enabling_its_detail_fields() {
    let f = Fixture::new();
    let before = serde_json::to_value(get(&f.b).unwrap()).unwrap();
    let q = SearchMetadataRequest {
        manual: true,
        query: "Shared Title".into(),
        providers: vec![],
        cache: true,
        batch_id: None,
    };
    let report = search_import_with(
        &f.b,
        &q,
        |_, request| {
            assert_eq!(request.providers, ["kun"]);
            Ok(vec![candidate("kun", "39")])
        },
        |_, _| panic!("Catalog result should be displayed directly"),
    )
    .unwrap();
    assert_eq!(report.candidates[0].provider, "kun");
    assert_eq!(before, serde_json::to_value(get(&f.b).unwrap()).unwrap());
}

#[test]
fn unavailable_catalog_falls_back_and_explicit_source_bypasses_catalog() {
    let f = Fixture::new();
    let mut q = SearchMetadataRequest {
        manual: true,
        query: "Shared Title".into(),
        providers: vec![],
        cache: false,
        batch_id: None,
    };
    let fallback = |_: &Backend, _: &SearchMetadataRequest| {
        Ok(SearchReport {
            candidates: vec![candidate("hikarinagi", "1")],
            warnings: vec![],
            failure: None,
        })
    };
    let report = search_import_with(
        &f.b,
        &q,
        |_, _| Err(ServiceError(ErrorCode::NetworkUnavailable, "offline")),
        fallback,
    )
    .unwrap();
    assert_eq!(report.candidates[0].provider, "hikarinagi");
    assert_eq!(report.warnings.len(), 1);
    q.providers = vec!["vndb".into()];
    search_import_with(
        &f.b,
        &q,
        |_, _| panic!("explicit source must stay explicit"),
        fallback,
    )
    .unwrap();
}

#[test]
fn catalog_import_identity_can_drive_mixed_when_kun_fields_are_disabled() {
    let f = Fixture::new();
    let mut q = f.request();
    q.provider = "kun".into();
    q.remote_id = "39".into();
    q.title_hint = Some("Shared Title".into());
    confirm_with(
        &f.b,
        &q,
        |b, request| {
            assert_eq!(request.provider, "hikarinagi");
            apply_fields(b, request, true)
        },
        |_, _| Ok(vec![candidate("hikarinagi", "1")]),
        true,
        false,
    )
    .unwrap();
    assert!(!get(&f.b).unwrap().enabled().contains(&"kun".to_owned()));
    assert!(f
        .b
        .database()
        .unwrap()
        .get_game(&f.game)
        .unwrap()
        .metadata
        .iter()
        .all(|field| field.provider != "kun"));
}
#[test]
fn kun_is_opt_in_on_upgrade_and_all_five_sources_can_participate_in_mixed() {
    let f = Fixture::new();
    let mut legacy = Config::default();
    legacy.sources.retain(|s| s.provider != "kun");
    legacy.field_orders.insert(
        "description".into(),
        vec!["vndb".into(), "hikarinagi".into()],
    );
    assert!(legacy.validate().is_ok());
    f.b.database()
        .unwrap()
        .put_setting(SETTING, &legacy)
        .unwrap();
    let mut config = get(&f.b).unwrap();
    assert!(
        !config
            .sources
            .iter()
            .find(|s| s.provider == "kun")
            .unwrap()
            .enabled
    );
    assert_eq!(config.order("description"), vec!["hikarinagi"]);
    for s in &mut config.sources {
        s.enabled = true;
    }
    config.field_orders.insert(
        "title_ja".into(),
        PROVIDERS.iter().rev().map(|s| s.to_string()).collect(),
    );
    save(&f.b, config.clone()).unwrap();
    let mut request = f.request();
    request.provider = "kun".into();
    request.title_hint = Some("Shared Title".into());
    confirm_with(
        &f.b,
        &request,
        |b, q| apply_fields(b, q, false),
        |_, q| Ok(vec![candidate(&q.providers[0], "2")]),
        true,
        false,
    )
    .unwrap();
    let detail = f.b.database().unwrap().get_game(&f.game).unwrap();
    assert_eq!(detail.metadata_origins["title_ja"].provider, "kun");
    assert_eq!(get(&f.b).unwrap().field_orders, config.field_orders);
}
#[test]
fn default_only_enables_hikarinagi_and_saved_preferences_survive_reopen() {
    let root = std::env::temp_dir().join(id());
    let b = Backend::open(root.join("data")).unwrap();
    let default = get(&b).unwrap();
    assert_eq!(default.enabled(), vec!["hikarinagi"]);
    assert_eq!(
        default
            .sources
            .iter()
            .map(|s| s.provider.as_str())
            .collect::<Vec<_>>(),
        vec!["kun", "hikarinagi", "ymgal", "vndb", "bangumi"]
    );
    assert!(b
        .database()
        .unwrap()
        .setting::<Config>(SETTING)
        .unwrap()
        .is_none());
    let mut saved = all_sources();
    saved.sources.reverse();
    saved
        .sources
        .iter_mut()
        .find(|s| s.provider == "hikarinagi")
        .unwrap()
        .enabled = false;
    save(&b, saved.clone()).unwrap();
    drop(b);
    let reopened = Backend::open(root.join("data")).unwrap();
    assert_eq!(get(&reopened).unwrap().enabled(), vec!["vndb", "bangumi"]);
    assert_eq!(
        serde_json::to_value(get(&reopened).unwrap()).unwrap(),
        serde_json::to_value(saved).unwrap()
    );
    drop(reopened);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn config_requires_exact_providers_and_one_enabled() {
    let mut c = Config::default();
    assert_eq!(c.enabled(), vec!["hikarinagi"]);
    for s in &mut c.sources {
        s.enabled = false;
    }
    assert!(c.validate().is_err());
    c.sources[0].enabled = true;
    assert!(c.validate().is_ok());
    c.sources[0].provider = "hikarinagi".into();
    assert!(c.validate().is_err());
}
#[test]
fn supplementation_respects_disabled_source_snapshot_and_order_over_language() {
    let f = Fixture::new();
    let mut config = all_sources();
    config.sources[2].enabled = false;
    save(&f.b, config).unwrap();
    let calls = RefCell::new(vec![]);
    confirm_with(
        &f.b,
        &f.request(),
        |b, q| {
            calls.borrow_mut().push(q.provider.clone());
            let r = apply_fields(b, q, q.provider == "bangumi")?;
            if q.provider == "hikarinagi" {
                let mut changed = all_sources();
                changed.sources[0].enabled = false;
                changed.sources[1].enabled = false;
                save(&f.b, changed)?;
            }
            Ok(r)
        },
        |b, q| {
            assert_eq!(get(b)?.enabled(), vec!["hikarinagi", "bangumi"]);
            Ok(vec![candidate(&q.providers[0], "2")])
        },
        true,
        false,
    )
    .unwrap();
    assert_eq!(*calls.borrow(), vec!["hikarinagi", "bangumi"]);
    let detail = f.b.database().unwrap().get_game(&f.game).unwrap();
    assert!(detail.description.unwrap().starts_with("This is"));
    assert_eq!(
        detail.summary.publisher.as_deref(),
        Some("Foreign Publisher")
    );
    assert_eq!(get(&f.b).unwrap().enabled(), vec!["vndb"]);
}
#[test]
fn an_old_binding_does_not_hide_a_new_fetch_failure() {
    let f = Fixture::new();
    apply_fields(&f.b, &f.request(), false).unwrap();
    let result = confirm_with(
        &f.b,
        &f.request(),
        |_, _| {
            Err(ServiceError(
                ErrorCode::NetworkUnavailable,
                "本轮请求失败。",
            ))
        },
        |_, _| Ok(vec![]),
        true,
        false,
    );
    assert!(result.is_err());
}
#[test]
fn ambiguous_same_title_candidates_never_bind_another_work() {
    let f = Fixture::new();
    save(&f.b, all_sources()).unwrap();
    let calls = RefCell::new(vec![]);
    let result = confirm_with(
        &f.b,
        &f.request(),
        |b, q| {
            calls.borrow_mut().push(q.provider.clone());
            apply_fields(b, q, false)
        },
        |_, q| {
            Ok(vec![
                candidate(&q.providers[0], "2"),
                candidate(&q.providers[0], "3"),
            ])
        },
        true,
        false,
    )
    .unwrap();
    assert_eq!(*calls.borrow(), vec!["hikarinagi"]);
    assert!(result.supplementation_message.unwrap().contains("唯一"));
}
#[test]
fn partial_cover_failure_keeps_fresh_metadata_and_can_use_next_source_cover() {
    let f = Fixture::new();
    let mut config = all_sources();
    config.sources[2].enabled = false;
    save(&f.b, config).unwrap();
    let result = confirm_with(
        &f.b,
        &f.request(),
        |b, q| {
            let r = apply_fields(b, q, q.provider == "bangumi")?;
            if q.provider == "hikarinagi" {
                return Err(ServiceError(
                    ErrorCode::NetworkUnavailable,
                    "封面下载失败。",
                ));
            }
            b.database()?.apply_remote_fields(
                &q.game_id,
                &q.provider,
                &q.remote_id,
                &[("cover_path".into(), {
                    use sha2::{Digest, Sha256};
                    let mut encoded = std::io::Cursor::new(Vec::new());
                    image::DynamicImage::new_rgb8(2, 2)
                        .write_to(&mut encoded, image::ImageFormat::Png)
                        .unwrap();
                    let bytes = encoded.into_inner();
                    let name = format!("{:x}.png", Sha256::digest(&bytes));
                    fs::create_dir_all(b.data_directory.join("covers")).unwrap();
                    fs::write(b.data_directory.join("covers").join(&name), bytes).unwrap();
                    format!("covers/{name}")
                })],
                &[],
                &now(),
                false,
            )?;
            Ok(r)
        },
        |_, q| Ok(vec![candidate(&q.providers[0], "2")]),
        true,
        false,
    )
    .unwrap();
    assert!(result
        .supplementation_message
        .unwrap()
        .contains("封面下载失败"));
    assert_eq!(result.cover_message.as_deref(), Some("封面已缓存。"));
    assert!(f
        .b
        .database()
        .unwrap()
        .get_game(&f.game)
        .unwrap()
        .description
        .unwrap()
        .starts_with("This is"));
}

#[test]
fn detail_binding_failure_retries_only_unique_enabled_source_and_reports_actual_binding() {
    let f = Fixture::new();
    save(&f.b, all_sources()).unwrap();
    let mut request = f.request();
    request.title_hint = Some("Shared Title".into());
    let calls = RefCell::new(vec![]);
    let result = confirm_with(
        &f.b,
        &request,
        |b, q| {
            calls.borrow_mut().push(q.provider.clone());
            if q.provider == "hikarinagi" {
                return Err(ServiceError(
                    ErrorCode::NetworkUnavailable,
                    "首来源请求失败。",
                ));
            }
            apply_fields(b, q, q.provider == "bangumi")
        },
        |_, q| Ok(vec![candidate(&q.providers[0], "2")]),
        true,
        false,
    )
    .unwrap();
    assert_eq!(result.provider, "bangumi");
    assert_eq!(*calls.borrow(), vec!["hikarinagi", "bangumi", "vndb"]);
    assert!(result
        .supplementation_message
        .unwrap()
        .contains("首来源请求失败"));
}

#[test]
fn hikarinagi_bilingual_intro_is_preferred_before_later_source_chinese() {
    let f = Fixture::new();
    let mut config = all_sources();
    config.sources[2].enabled = false;
    save(&f.b, config).unwrap();
    confirm_with(&f.b,&f.request(),|b,q|{let r=apply_fields(b,q,q.provider=="bangumi")?;if q.provider=="hikarinagi"{b.database()?.apply_remote_fields(&q.game_id,&q.provider,&q.remote_id,&[("description_zh".into(),"女仆 Scarlet Ikaruga Wisteria 来到宿舍，主人公与她一起生活并结识了许多朋友。".into())],&[],&now(),false)?;}Ok(r)},|_,q|Ok(vec![candidate(&q.providers[0],"2")]),true, false).unwrap();
    assert_eq!(
        f.b.database()
            .unwrap()
            .get_game(&f.game)
            .unwrap()
            .description
            .as_deref(),
        Some("女仆 Scarlet Ikaruga Wisteria 来到宿舍，主人公与她一起生活并结识了许多朋友。")
    );
}

#[test]
fn manual_binding_temporarily_enables_selected_source_and_preserves_global_config() {
    let f = Fixture::new();
    let mut config = all_sources();
    config.sources[0].enabled = false;
    config.sources.swap(1, 2);
    save(&f.b, config).unwrap();
    let mut request = f.request();
    assert!(confirm_with(
        &f.b,
        &request,
        |_, _| panic!("disabled"),
        |_, _| panic!("disabled"),
        true,
        false
    )
    .is_err());
    request.manual = true;
    let calls = RefCell::new(vec![]);
    confirm_with(
        &f.b,
        &request,
        |b, q| {
            calls.borrow_mut().push(q.provider.clone());
            apply_fields(b, q, q.provider == "bangumi")
        },
        |_, q| Ok(vec![candidate(&q.providers[0], "2")]),
        true,
        false,
    )
    .unwrap();
    assert_eq!(*calls.borrow(), vec!["hikarinagi", "vndb", "bangumi"]);
    assert_eq!(get(&f.b).unwrap().enabled(), vec!["vndb", "bangumi"]);
    assert!(f
        .b
        .database()
        .unwrap()
        .get_game(&f.game)
        .unwrap()
        .description
        .unwrap()
        .starts_with("This is"));
}

#[test]
fn automatic_confirmation_keeps_settings_order_even_when_requested_source_is_last() {
    let f = Fixture::new();
    save(&f.b, all_sources()).unwrap();
    let mut request = f.request();
    request.provider = "vndb".into();
    request.title_hint = Some("Shared Title".into());
    let calls = RefCell::new(vec![]);
    confirm_with(
        &f.b,
        &request,
        |b, q| {
            calls.borrow_mut().push(q.provider.clone());
            apply_fields(b, q, q.provider == "bangumi")
        },
        |_, q| Ok(vec![candidate(&q.providers[0], "2")]),
        true,
        false,
    )
    .unwrap();
    assert_eq!(*calls.borrow(), vec!["hikarinagi", "bangumi", "vndb"]);
    assert_eq!(
        f.b.database()
            .unwrap()
            .get_game(&f.game)
            .unwrap()
            .summary
            .publisher
            .as_deref(),
        Some("Foreign Publisher")
    );
}

#[test]
fn manual_search_allows_disabled_source_without_saving_settings() {
    let f = Fixture::new();
    let mut config = all_sources();
    config.sources[0].enabled = false;
    save(&f.b, config).unwrap();
    let mut request = SearchMetadataRequest {
        manual: false,
        batch_id: None,
        query: "Shared Title".into(),
        providers: vec!["hikarinagi".into()],
        cache: false,
    };
    assert!(search(&f.b, &request).is_err());
    request.manual = true;
    assert!(search(&f.b, &request).is_ok());
    assert_eq!(get(&f.b).unwrap().enabled(), vec!["bangumi", "vndb"]);
    request.providers.push("bangumi".into());
    assert!(search(&f.b, &request).is_ok());
    request.providers.push("vndb".into());
    request.providers.push("ymgal".into());
    assert!(search(&f.b, &request).is_ok());
}

#[test]
fn failed_match_does_not_change_live_priority_or_metadata() {
    let f = Fixture::new();
    f.b.database()
        .unwrap()
        .set_metadata_priority(
            &f.game,
            &["bangumi".into(), "vndb".into(), "hikarinagi".into()],
        )
        .unwrap();
    let before = serde_json::to_value(f.b.database().unwrap().get_game(&f.game).unwrap()).unwrap();
    let priority: serde_json::Value =
        f.b.database()
            .unwrap()
            .setting(&format!("metadata.priority.{}", f.game))
            .unwrap()
            .unwrap();
    let mut request = f.request();
    request.manual = true;
    let result = confirm_with(
        &f.b,
        &request,
        |_, _| Err(invalid("Fixture network failure")),
        |_, _| Ok(vec![]),
        false,
        false,
    );
    assert!(result.is_err());
    assert_eq!(
        before,
        serde_json::to_value(f.b.database().unwrap().get_game(&f.game).unwrap()).unwrap()
    );
    assert_eq!(
        f.b.database()
            .unwrap()
            .setting::<serde_json::Value>(&format!("metadata.priority.{}", f.game))
            .unwrap(),
        Some(priority)
    );
}

#[test]
fn successful_match_commits_new_cache_but_failed_match_discards_it() {
    let f = Fixture::new();
    confirm_with(
        &f.b,
        &f.request(),
        |b, q| {
            b.database()?.save_metadata_cache(
                &q.provider,
                "success-cache",
                Some("{}"),
                "success",
                None,
                &now(),
            )?;
            apply_fields(b, q, true)
        },
        |_, _| Ok(vec![]),
        false,
        false,
    )
    .unwrap();
    assert!(f
        .b
        .database()
        .unwrap()
        .metadata_cache_response("hikarinagi", "success-cache")
        .unwrap()
        .is_some());
    assert!(confirm_with(
        &f.b,
        &f.request(),
        |b, q| {
            b.database()?.save_metadata_cache(
                &q.provider,
                "failed-cache",
                Some("{}"),
                "success",
                None,
                &now(),
            )?;
            Err(invalid("Fixture failure"))
        },
        |_, _| Ok(vec![]),
        false,
        false
    )
    .is_err());
    assert!(f
        .b
        .database()
        .unwrap()
        .metadata_cache_response("hikarinagi", "failed-cache")
        .unwrap()
        .is_none());
}

#[test]
fn scraper_confirmation_cannot_detach_owned_store_metadata_on_title_variations() {
    let f = Fixture::new();
    let app: crate::backend::hikarifield::App = serde_json::from_value(
        serde_json::json!({"id":7,"tag":"fixture","name":"game","have":1,"released":1}),
    )
    .unwrap();
    f.b.database()
        .unwrap()
        .confirm_external_id(
            &f.game,
            "hikarifield",
            crate::database::external_ids::ExternalEntity::StoreApp,
            "7",
            crate::database::external_ids::IdentityOrigin::Manual,
            None,
        )
        .unwrap();
    f.b.database()
        .unwrap()
        .import_hf_app(10, &app, None)
        .unwrap();
    let q = f.request();
    confirm_with(
        &f.b,
        &q,
        |b, q| apply_fields(b, q, true),
        |_, _| panic!("single-source confirmation"),
        false,
        false,
    )
    .unwrap();
    let detail = f.b.database().unwrap().get_game(&f.game).unwrap();
    assert_eq!(detail.summary.title, "game");
    assert_eq!(
        detail.description.as_deref(),
        Some("这是来源维护的中文简介，人物名字也保留中文。")
    );
    assert!(detail
        .metadata
        .iter()
        .any(|m| m.provider == "hikarifield" && m.field == "title"));
    assert!(detail.summary.hikari_field.is_some());
}

#[test]
fn scraper_confirmation_cannot_detach_steam_metadata_on_title_variations() {
    let f = Fixture::new();
    f.b.database()
        .unwrap()
        .apply_remote_fields(
            &f.game,
            "steam",
            "123",
            &[("title".into(), "Steam 商店原名".into())],
            &[],
            &now(),
            true,
        )
        .unwrap();
    confirm_with(
        &f.b,
        &f.request(),
        |b, q| apply_fields(b, q, true),
        |_, _| panic!("single-source confirmation"),
        false,
        false,
    )
    .unwrap();
    let detail = f.b.database().unwrap().get_game(&f.game).unwrap();
    assert_eq!(detail.summary.title, "Steam 商店原名");
    assert!(detail
        .metadata
        .iter()
        .any(|field| field.provider == "steam" && field.field == "title"));
}

#[test]
fn steam_import_keeps_its_name_and_cover_when_every_source_misses() {
    let f = Fixture::new();
    let q = f.request();
    confirm_with(
        &f.b,
        &q,
        |b, q| {
            b.database()?.apply_remote_fields(
                &q.game_id,
                "steam",
                &q.remote_id,
                &[("title".into(), "Steam 商店名".into())],
                &[],
                &now(),
                true,
            )
        },
        |_, _| Ok(vec![]),
        true,
        true,
    )
    .unwrap();
    let detail = f.b.database().unwrap().get_game(&f.game).unwrap();
    assert_eq!(detail.summary.title, "Steam 商店名");
    assert!(detail.description.is_none());
    assert!(detail
        .metadata
        .iter()
        .any(|m| m.provider == "steam" && m.field == "title"));
    assert!(detail
        .metadata
        .iter()
        .all(|m| m.provider == "steam" || m.provider == "manual"));
    // The saved order keeps the Steam name ahead of every scraper.
    assert_eq!(
        f.b.database()
            .unwrap()
            .setting::<serde_json::Value>(&format!("metadata.priority.{}", f.game))
            .unwrap(),
        Some(serde_json::json!(["steam", "hikarinagi"]))
    );
}

#[test]
fn legacy_configuration_gains_opt_in_ymgal_and_independent_orders() {
    let f = Fixture::new();
    let legacy = serde_json::json!({"sources":[{"provider":"vndb","enabled":true},{"provider":"bangumi","enabled":true},{"provider":"hikarinagi","enabled":false}]});
    f.b.database()
        .unwrap()
        .put_setting(SETTING, &legacy)
        .unwrap();
    let mut config = get(&f.b).unwrap();
    assert_eq!(config.sources.last().unwrap().provider, "kun");
    assert!(!config.sources.last().unwrap().enabled);
    assert_eq!(config.order("description"), vec!["vndb", "bangumi"]);
    config
        .field_orders
        .insert("description".into(), vec!["bangumi".into(), "vndb".into()]);
    assert_eq!(
        config.order("description_zh_translation"),
        vec!["bangumi", "vndb"]
    );
    assert_eq!(config.order("title_ja"), vec!["vndb", "bangumi"]);
    config.source_timeouts.insert("ymgal".into(), 0);
    assert!(config.validate().is_err());
    config.source_timeouts.insert("ymgal".into(), 3);
    assert!(config.validate().is_ok());
    config
        .field_orders
        .insert("title_ja".into(), vec!["vndb".into(), "vndb".into()]);
    assert!(config.validate().is_err());
}
#[test]
fn legacy_display_name_order_migrates_to_japanese_title_without_a_fourth_field() {
    let mut config = Config::default();
    config
        .field_orders
        .insert("title".into(), vec!["vndb".into(), "bangumi".into()]);
    config
        .field_orders
        .insert("title_alt".into(), vec!["hikarinagi".into()]);
    config.normalize();
    assert_eq!(
        config.field_orders.get("title_ja"),
        Some(&vec!["vndb".into(), "bangumi".into()])
    );
    assert!(!config.field_orders.contains_key("title"));
    assert!(!config.field_orders.contains_key("title_alt"));
    assert_eq!(
        config.order("title"),
        config.order("title_ja"),
        "legacy title fields share the Japanese title order"
    );
    assert_eq!(FIELDS.len(), 14);
}
#[test]
fn mixed_projection_uses_separate_title_intro_tags_and_extra_sources_and_commits_them() {
    let f = Fixture::new();
    let mut config = all_sources();
    config
        .sources
        .iter_mut()
        .find(|s| s.provider == "ymgal")
        .unwrap()
        .enabled = true;
    config.field_orders.insert(
        "title".into(),
        vec![
            "vndb".into(),
            "bangumi".into(),
            "ymgal".into(),
            "hikarinagi".into(),
        ],
    );
    config
        .field_orders
        .insert("description".into(), vec!["ymgal".into(), "bangumi".into()]);
    config
        .field_orders
        .insert("tags".into(), vec!["bangumi".into(), "vndb".into()]);
    config
        .field_orders
        .insert("staff".into(), vec!["ymgal".into(), "bangumi".into()]);
    save(&f.b, config).unwrap();
    let request = f.request();
    confirm_with(
        &f.b,
        &request,
        |b, q| {
            b.database()?.apply_remote_fields(
                &q.game_id,
                &q.provider,
                &q.remote_id,
                &[
                    ("title".into(), "Shared Title".into()),
                    ("description".into(), format!("{} summary", q.provider)),
                    ("source_tags".into(), format!("{} tag", q.provider)),
                    (
                        "staff".into(),
                        format!(r#"[{{"name":"{} author"}}]"#, q.provider),
                    ),
                ],
                &[],
                &now(),
                true,
            )
        },
        |_, q| Ok(vec![candidate(&q.providers[0], "2")]),
        true,
        false,
    )
    .unwrap();
    let game = f.b.database().unwrap().get_game(&f.game).unwrap();
    assert_eq!(game.description.as_deref(), Some("ymgal summary"));
    assert_eq!(game.summary.source_tags, vec!["bangumi tag"]);
    assert_eq!(game.extra_metadata["staff"].provider, "ymgal");
    let orders =
        f.b.database()
            .unwrap()
            .metadata_field_orders(&f.game)
            .unwrap();
    assert_eq!(orders["title_ja"][0], "vndb");
    assert_eq!(orders["description"][0], "ymgal");
}
#[test]
fn timed_out_first_provider_is_skipped_with_later_provider_success() {
    let f = Fixture::new();
    save(&f.b, all_sources()).unwrap();
    apply_fields(&f.b, &f.request(), true).unwrap();
    let mut request = f.request();
    request.title_hint = Some("Shared Title".into());
    let result = confirm_with(
        &f.b,
        &request,
        |b, q| {
            if q.provider == "hikarinagi" {
                let mut expired = b.clone();
                expired.metadata_deadline =
                    Some(std::time::Instant::now() - std::time::Duration::from_millis(1));
                expired.ensure_search_active()?;
            }
            apply_fields(b, q, false)
        },
        |_, q| Ok(vec![candidate(&q.providers[0], "2")]),
        true,
        false,
    )
    .unwrap();
    assert_eq!(result.provider, "bangumi");
    assert_eq!(
        f.b.database()
            .unwrap()
            .get_game(&f.game)
            .unwrap()
            .description
            .as_deref(),
        Some("This is an English source summary.")
    );
    assert!(result.supplementation_message.unwrap().contains("等待超时"));
}

#[test]
fn real_http_timeout_is_bounded_and_does_not_expire_the_next_source() {
    use std::{
        io::Read,
        net::TcpListener,
        time::{Duration, Instant},
    };
    let f = Fixture::new();
    let mut config = all_sources();
    config.source_timeouts.insert("hikarinagi".into(), 1);
    save(&f.b, config).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/stall", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0u8; 4096];
        let _ = stream.read(&mut request);
        std::thread::sleep(Duration::from_millis(1250));
    });
    let scope = source_scope(&f.b, "hikarinagi").unwrap();
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .build()
        .unwrap();
    let started = Instant::now();
    let result = super::super::http_retry::send_checked(
        || client.get(&url).timeout(remaining(&scope)),
        || scope.ensure_search_active(),
    );
    assert!(result.unwrap_err().1.contains("等待超时"));
    assert!(started.elapsed() < Duration::from_millis(1800));
    source_scope(&f.b, "bangumi")
        .unwrap()
        .ensure_search_active()
        .unwrap();
    server.join().unwrap();
}

#[test]
fn explicit_field_lists_control_sources_and_allow_retaining_existing_fields() {
    let mut config = all_sources();
    config.field_orders = FIELDS
        .into_iter()
        .map(|field| (field.into(), vec![]))
        .collect();
    config
        .field_orders
        .insert("description".into(), vec!["ymgal".into()]);
    config
        .sources
        .iter_mut()
        .for_each(|source| source.enabled = true);
    config.validate().unwrap();
    assert_eq!(config.enabled(), vec!["ymgal"]);
    assert!(config.order("title").is_empty());
    assert_eq!(config.order("description"), vec!["ymgal"]);
    config.field_orders.insert("description".into(), vec![]);
    config.validate().unwrap();
    assert!(config.enabled().is_empty());
}

#[test]
fn empty_field_order_preserves_prior_data_when_provider_returns_other_fields() {
    let f = Fixture::new();
    let q = f.request();
    f.b.database()
        .unwrap()
        .apply_remote_fields(
            &f.game,
            "hikarinagi",
            "1",
            &[
                ("title".into(), "Original Title".into()),
                ("description".into(), "Old Summary".into()),
            ],
            &[],
            "2020-01-01T00:00:00Z",
            true,
        )
        .unwrap();
    let mut config = Config::default();
    let mut field_orders = FIELDS
        .into_iter()
        .map(|field| (field.to_owned(), vec![]))
        .collect::<std::collections::BTreeMap<_, _>>();
    field_orders.insert("description".into(), vec!["hikarinagi".into()]);
    config.field_orders = field_orders;
    save(&f.b, config).unwrap();
    confirm_with(
        &f.b,
        &q,
        |b, q| {
            b.database()?.apply_remote_fields(
                &q.game_id,
                &q.provider,
                &q.remote_id,
                &[
                    ("title".into(), "Unexpected Title".into()),
                    ("description".into(), "New Summary".into()),
                ],
                &[],
                &now(),
                true,
            )
        },
        |_, _| Ok(vec![]),
        false,
        false,
    )
    .unwrap();
    let detail = f.b.database().unwrap().get_game(&f.game).unwrap();
    assert_eq!(detail.summary.title, "Original Title");
    assert_eq!(detail.description.as_deref(), Some("New Summary"));
}

#[test]
fn manual_identity_preserves_mixed_field_orders_and_excluded_groups() {
    for manual in [false, true] {
        let f = Fixture::new();
        f.b.database()
            .unwrap()
            .set_metadata_priority(&f.game, &["bangumi".into()])
            .unwrap();
        f.b.database()
            .unwrap()
            .apply_remote_fields(
                &f.game,
                "bangumi",
                "123",
                &[
                    ("title".into(), "Shared Title".into()),
                    ("source_tags".into(), "原有标签".into()),
                ],
                &[],
                &now(),
                true,
            )
            .unwrap();
        let before_tags =
            f.b.database()
                .unwrap()
                .get_game(&f.game)
                .unwrap()
                .summary
                .source_tags;
        let mut config = Config::default();
        for source in &mut config.sources {
            source.enabled = matches!(source.provider.as_str(), "vndb" | "ymgal");
        }
        config.field_orders = FIELDS.into_iter().map(|f| (f.into(), vec![])).collect();
        config
            .field_orders
            .insert("title_ja".into(), vec!["ymgal".into()]);
        config
            .field_orders
            .insert("description".into(), vec!["vndb".into()]);
        config
            .field_orders
            .insert("cover".into(), vec!["vndb".into()]);
        save(&f.b, config.clone()).unwrap();
        let mut request = f.request();
        request.manual = manual;
        request.provider = "ymgal".into();
        request.title_hint = Some("Shared Title".into());
        fs::create_dir_all(f.b.data_directory.join("covers")).unwrap();
        confirm_with(
            &f.b,
            &request,
            |b, q| {
                let cover = format!("covers/{}.png", q.provider);
                image::RgbImage::new(2, 3)
                    .save(b.data_directory.join(&cover))
                    .unwrap();
                b.database()?.apply_remote_fields(
                    &q.game_id,
                    &q.provider,
                    &q.remote_id,
                    &[
                        ("title".into(), format!("{} title", q.provider)),
                        ("description".into(), format!("{} summary", q.provider)),
                        ("cover_path".into(), cover),
                        ("source_tags".into(), "不应覆盖的标签".into()),
                    ],
                    &[],
                    &now(),
                    true,
                )
            },
            |_, q| Ok(vec![candidate(&q.providers[0], "2")]),
            true,
            false,
        )
        .unwrap();
        let detail = f.b.database().unwrap().get_game(&f.game).unwrap();
        assert_eq!(detail.summary.title_ja.as_deref(), Some("ymgal title"));
        assert_eq!(detail.summary.title_en, None);
        assert_eq!(detail.description.as_deref(), Some("vndb summary"));
        assert_eq!(detail.summary.cover_url.as_deref(), Some("covers/vndb.png"));
        assert_eq!(detail.summary.source_tags, before_tags);
        for (field, provider) in [
            ("title_ja", "ymgal"),
            ("description", "vndb"),
            ("cover", "vndb"),
        ] {
            assert_eq!(detail.metadata_origins[field].provider, provider);
        }
        assert_eq!(
            f.b.database()
                .unwrap()
                .metadata_field_orders(&f.game)
                .unwrap()["description"],
            vec!["vndb"]
        );
        assert_eq!(
            serde_json::to_value(get(&f.b).unwrap()).unwrap(),
            serde_json::to_value(&config).unwrap()
        );
    }
}

#[test]
fn source_origins_respect_field_policy_with_identical_values_and_manual_overrides() {
    let f = Fixture::new();
    let mut config = Config::default();
    for source in &mut config.sources {
        source.enabled = matches!(source.provider.as_str(), "vndb" | "ymgal");
    }
    config
        .field_orders
        .insert("title_ja".into(), vec!["ymgal".into(), "vndb".into()]);
    config
        .field_orders
        .insert("description".into(), vec!["vndb".into(), "ymgal".into()]);
    save(&f.b, config.clone()).unwrap();
    f.b.database()
        .unwrap()
        .set_metadata_field_orders(&f.game, &config.orders())
        .unwrap();
    for provider in ["vndb", "ymgal"] {
        f.b.database()
            .unwrap()
            .apply_remote_fields(
                &f.game,
                provider,
                "1",
                &[
                    ("title".into(), "Same Title".into()),
                    ("description".into(), "Same Summary".into()),
                ],
                &[],
                &now(),
                true,
            )
            .unwrap();
    }
    let detail = f.b.database().unwrap().get_game(&f.game).unwrap();
    assert_eq!(detail.metadata_origins["title_ja"].provider, "ymgal");
    assert_eq!(detail.metadata_origins["description"].provider, "vndb");
    f.b.database()
        .unwrap()
        .edit_metadata(&super::super::detail_metadata::EditRequest {
            game_id: f.game.clone(),
            changes: [("description".into(), serde_json::json!("My Summary"))]
                .into_iter()
                .collect(),
            expected: [("description".into(), serde_json::json!("Same Summary"))]
                .into_iter()
                .collect(),
        })
        .unwrap();
    let changed = f.b.database().unwrap().get_game(&f.game).unwrap();
    assert_eq!(changed.metadata_origins["description"].provider, "manual");
    assert!(changed.metadata_origins["description"].manually_edited);
}
