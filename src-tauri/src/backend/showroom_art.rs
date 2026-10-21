//! Landscape presentation assets. Never changes the library's portrait cover.
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
const MIN_LANDSCAPE_ASPECT: f64 = 1.35;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Policy {
    pub cache_on_scrape: bool,
    pub sources: Vec<String>,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            cache_on_scrape: true,
            sources: vec!["steam".into(), "kun".into()],
        }
    }
}
impl Policy {
    pub fn validate(&self) -> Result<()> {
        if self.sources.len() > 2
            || self
                .sources
                .iter()
                .any(|p| !["steam", "kun"].contains(&p.as_str()))
            || self
                .sources
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != self.sources.len()
        {
            return Err(invalid(
                "横版背景来源无效，请选择不重复的 Steam 或鲲 Galgame。",
            ));
        }
        Ok(())
    }
}

#[derive(Deserialize)]
pub struct Request {
    pub game_id: String,
    #[serde(default)]
    pub refresh: bool,
    #[serde(default)]
    pub cache_only: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Artwork {
    pub path: String,
    pub provider: String,
    pub source_url: String,
}
#[derive(Serialize)]
pub struct Response {
    pub image: Option<Artwork>,
}

fn usable(b: &Backend, path: &str) -> bool {
    // Only the existing content-addressed image cache can be returned over IPC.
    let Some(file) = path.strip_prefix("covers/") else {
        return false;
    };
    let Some((hash, ext)) = file.split_once('.') else {
        return false;
    };
    if hash.len() != 64
        || !hash.bytes().all(|c| c.is_ascii_hexdigit())
        || !["png", "jpg", "webp", "gif"].contains(&ext)
    {
        return false;
    }
    image::image_dimensions(b.data_directory.join(path)).is_ok_and(|(w, h)| {
        w >= 960
            && h >= 360
            && w as f64 / h as f64 >= MIN_LANDSCAPE_ASPECT
            && w as f64 / h as f64 <= 3.5
    })
}
fn download(b: &Backend, provider: &str, url: &str) -> Option<Artwork> {
    let path = bangumi::cache_image_for(b, provider, url).ok()?;
    usable(b, &path).then(|| Artwork {
        path,
        provider: provider.into(),
        source_url: url.into(),
    })
}
fn catalog_landscapes(work: &Value) -> Vec<String> {
    let mut images = work["covers"]
        .as_array()
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    if let Some(cover) = work.get("cover").filter(|v| v.is_object()) {
        images.push(cover);
    }
    if let Some(banner) = work
        .get("banner")
        .filter(|v| v.is_object() && v["origin"] == "cover")
    {
        images.push(banner);
    }
    images.retain(|v| {
        let w = v["width"].as_u64().unwrap_or(0);
        let h = v["height"].as_u64().unwrap_or(0);
        w >= 960
            && h >= 360
            && w as f64 / h as f64 >= MIN_LANDSCAPE_ASPECT
            && w as f64 / h as f64 <= 3.5
            && v["cover_kind"] != "pkgback"
            && v["origin"] != "censored"
            && v["url"].as_str().is_some_and(kun::trusted_image)
    });
    images.sort_by_key(|v| {
        std::cmp::Reverse(
            v["width"]
                .as_u64()
                .unwrap_or(0)
                .saturating_mul(v["height"].as_u64().unwrap_or(0)),
        )
    });
    let mut urls = images
        .into_iter()
        .filter_map(|v| v["url"].as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    let mut seen = std::collections::HashSet::new();
    urls.retain(|url| seen.insert(url.clone()));
    urls.truncate(3);
    urls
}

fn select_sources(
    policy: &Policy,
    mut fetch: impl FnMut(&str) -> Result<Option<Artwork>>,
) -> Result<Option<Artwork>> {
    for provider in &policy.sources {
        match fetch(provider) {
            Ok(Some(art)) => return Ok(Some(art)),
            Err(e) if e.0 == ErrorCode::Cancelled => return Err(e),
            _ => {}
        }
    }
    Ok(None)
}

pub fn get(b: &Backend, request: Request) -> Result<Response> {
    let identity = catalog_identity::Input::read(b, &request.game_id)?;
    let key = format!("showroom-art:v1:{}", identity.key());
    let cached = b
        .database()?
        .metadata_cache_response("kun", &key)?
        .and_then(|(raw, at)| {
            serde_json::from_str::<Option<Artwork>>(&raw)
                .ok()
                .map(|image| (image, at))
        });
    if !request.refresh {
        if let Some((image, at)) = cached {
            let recent = chrono::DateTime::parse_from_rfc3339(&at).is_ok_and(|at| {
                (chrono::Utc::now() - at.with_timezone(&chrono::Utc)).num_seconds() < 86400
            });
            if image.as_ref().is_some_and(|image| usable(b, &image.path))
                || (image.is_none() && recent)
            {
                return Ok(Response { image });
            }
        }
    }
    if request.cache_only {
        // Some older imports already have a suitable wide cover on disk. Use it
        // immediately rather than making an unnecessary online lookup block it.
        let local = b
            .database()?
            .get_game(&request.game_id)?
            .summary
            .cover_url
            .filter(|path| usable(b, path))
            .map(|path| Artwork {
                path,
                provider: "local".into(),
                source_url: String::new(),
            });
        return Ok(Response { image: local });
    }
    let policy = metadata_sources::get(b)?.background_art;
    let mut catalog = None;
    let mut image = select_sources(&policy, |provider| {
        b.ensure_search_active()?;
        let scope = metadata_sources::source_scope(b, provider)?;
        let candidates = if provider == "kun" {
            let bindings = match identity.resolve(&scope, &request.game_id, request.refresh) {
                Ok(bindings) => bindings,
                Err(e) if e.0 == ErrorCode::Cancelled => return Err(e),
                _ => return Ok(None),
            };
            if bindings.is_empty() {
                return Ok(None);
            }
            match kun::catalog_art_work(&scope, &bindings) {
                Ok(Some(work)) => {
                    let urls = catalog_landscapes(&work);
                    catalog = Some(work);
                    urls
                }
                Err(e) if e.0 == ErrorCode::Cancelled => return Err(e),
                _ => return Ok(None),
            }
        } else {
            let catalog_steam = catalog.as_ref().and_then(|work| {
                let ids = work["refs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|r| r["source"] == "steam")
                    .filter_map(|r| r["external_id"].as_str())
                    .collect::<std::collections::BTreeSet<_>>();
                (ids.len() == 1).then(|| ids.into_iter().next().unwrap().to_owned())
            });
            let Some(steam_id) = identity.steam_id().map(str::to_owned).or(catalog_steam) else {
                return Ok(None);
            };
            match steam::landscape_candidates(&scope, &steam_id) {
                Ok(urls) => urls,
                Err(e) if e.0 == ErrorCode::Cancelled => return Err(e),
                _ => return Ok(None),
            }
        };
        for url in candidates.into_iter().take(3) {
            match scope.ensure_search_active() {
                Err(e) if e.0 == ErrorCode::Cancelled => return Err(e),
                Err(_) => break,
                Ok(()) => {}
            }
            if let Some(found) = download(&scope, provider, &url) {
                return Ok(Some(found));
            }
        }
        Ok(None)
    })?;
    // A Catalog-only binding can reveal a Steam ID after its first lane was
    // skipped. Resume that allowed fallback without guessing ambiguous refs.
    if image.is_none()
        && identity.steam_id().is_none()
        && policy.sources.iter().any(|s| s == "steam")
    {
        if let Some(work) = &catalog {
            let ids = work["refs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r["source"] == "steam")
                .filter_map(|r| r["external_id"].as_str())
                .collect::<std::collections::BTreeSet<_>>();
            if ids.len() == 1 {
                let scope = metadata_sources::source_scope(b, "steam")?;
                if let Ok(urls) =
                    steam::landscape_candidates(&scope, ids.into_iter().next().unwrap())
                {
                    for url in urls.into_iter().take(3) {
                        if scope.ensure_search_active().is_err() {
                            break;
                        }
                        if let Some(found) = download(&scope, "steam", &url) {
                            image = Some(found);
                            break;
                        }
                    }
                }
            }
        }
    }
    b.ensure_search_active()?;
    if catalog_identity::Input::read(b, &request.game_id)? != identity {
        return Err(ServiceError(
            ErrorCode::Cancelled,
            "作品绑定已变化，背景未应用。",
        ));
    }
    // Failed downloads must not persist as "this game has no background".
    if image.is_some() {
        b.database()?.save_metadata_cache(
            "kun",
            &key,
            Some(&serde_json::to_string(&image).unwrap()),
            "success",
            None,
            &now(),
        )?;
    }
    Ok(Response { image })
}

/// Runs inside the scraper's staged database, so cancellation or a conflicting
/// metadata edit cannot publish a background for an uncommitted identity.
pub(crate) fn prefetch(b: &Backend, game: &str) -> Result<()> {
    prefetch_with(b, game, get)
}
fn prefetch_with(
    b: &Backend,
    game: &str,
    fetch: impl FnOnce(&Backend, Request) -> Result<Response>,
) -> Result<()> {
    if !metadata_sources::get(b)?.background_art.cache_on_scrape {
        return Ok(());
    }
    match fetch(
        b,
        Request {
            game_id: game.into(),
            refresh: false,
            cache_only: false,
        },
    ) {
        Err(e) if e.0 == ErrorCode::Cancelled => Err(e),
        _ => {
            b.ensure_search_active()?;
            Ok(())
        }
    }
}

/// Prepared imports keep metadata isolated; a content-addressed image receipt
/// can safely enter the shared cache before the new game receives its final ID.
pub(crate) fn copy_prepared_cache(stage: &Backend, live: &Backend, game: &str) -> Result<()> {
    let identity = catalog_identity::Input::read(stage, game)?;
    let key = format!("showroom-art:v1:{}", identity.key());
    let cached = stage.database()?.metadata_cache_response("kun", &key)?;
    if let Some((raw, at)) = cached {
        if serde_json::from_str::<Option<Artwork>>(&raw)
            .ok()
            .flatten()
            .is_some_and(|art| usable(live, &art.path))
        {
            stage.ensure_search_active()?;
            live.database()?
                .save_metadata_cache("kun", &key, Some(&raw), "success", None, &at)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn game(b: &Backend) -> String {
        let game = b
            .database()
            .unwrap()
            .import_installation(
                "/fixture/background",
                "Background fixture",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "fixture",
            )
            .unwrap();
        b.database()
            .unwrap()
            .set_metadata_priority(&game, &["kun".into()])
            .unwrap();
        b.database()
            .unwrap()
            .apply_remote_fields(
                &game,
                "kun",
                "517",
                &[
                    ("title".into(), "Background fixture".into()),
                    ("cover_path".into(), "covers/portrait.png".into()),
                ],
                &[],
                &now(),
                false,
            )
            .unwrap();
        game
    }
    fn put_art(b: &Backend, game: &str) -> Artwork {
        let path = format!("covers/{}.png", "b".repeat(64));
        std::fs::create_dir_all(b.data_directory.join("covers")).unwrap();
        image::RgbImage::new(1600, 900)
            .save(b.data_directory.join(&path))
            .unwrap();
        let art = Artwork {
            path,
            provider: "kun".into(),
            source_url: "https://image.kungal.iloveren.link/art.webp".into(),
        };
        let key = format!(
            "showroom-art:v1:{}",
            catalog_identity::Input::read(b, game).unwrap().key()
        );
        b.database()
            .unwrap()
            .save_metadata_cache(
                "kun",
                &key,
                Some(&serde_json::to_string(&Some(art.clone())).unwrap()),
                "success",
                None,
                &now(),
            )
            .unwrap();
        art
    }
    #[test]
    fn background_policy_preserves_legacy_defaults_and_explicit_offline_choices() {
        let root = std::env::temp_dir().join(id());
        let b = Backend::open(root.clone()).unwrap();
        let mut c = metadata_sources::get(&b).unwrap();
        let mut legacy = serde_json::to_value(&c).unwrap();
        legacy.as_object_mut().unwrap().remove("background_art");
        let loaded: metadata_sources::Config = serde_json::from_value(legacy).unwrap();
        assert!(loaded.background_art.cache_on_scrape);
        assert_eq!(loaded.background_art.sources, ["steam", "kun"]);
        for sources in [vec!["kun".into(), "kun".into()], vec!["unknown".into()]] {
            c.background_art.sources = sources;
            assert!(metadata_sources::save(&b, c.clone()).is_err());
        }
        c.background_art = Policy {
            cache_on_scrape: false,
            sources: vec![],
        };
        metadata_sources::save(&b, c).unwrap();
        drop(b);
        let b = Backend::open(root.clone()).unwrap();
        let c = metadata_sources::get(&b).unwrap();
        assert!(!c.background_art.cache_on_scrape && c.background_art.sources.is_empty());
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn ordered_sources_fall_back_on_failure_stop_on_success_and_cancel() {
        let mut policy = Policy::default();
        let mut calls = vec![];
        let art = select_sources(&policy, |source| {
            calls.push(source.to_owned());
            if source == "steam" {
                return Err(ServiceError(ErrorCode::NetworkUnavailable, "fixture"));
            }
            Ok(Some(Artwork {
                path: "fixture".into(),
                provider: source.into(),
                source_url: "fixture".into(),
            }))
        })
        .unwrap()
        .unwrap();
        assert_eq!(calls, ["steam", "kun"]);
        assert_eq!(art.provider, "kun");
        policy.sources.reverse();
        calls.clear();
        select_sources(&policy, |source| {
            calls.push(source.to_owned());
            Ok(Some(art.clone()))
        })
        .unwrap();
        assert_eq!(calls, ["kun"]);
        assert_eq!(
            select_sources(&policy, |_| Err(ServiceError(
                ErrorCode::Cancelled,
                "fixture"
            )))
            .err()
            .unwrap()
            .0,
            ErrorCode::Cancelled
        );
        policy.sources.clear();
        assert!(
            select_sources(&policy, |_| panic!("disabled source contacted"))
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn cache_only_miss_never_starts_provider_lookup_and_optional_prefetch_can_be_disabled() {
        let root = std::env::temp_dir().join(id());
        let b = Backend::open(root.clone()).unwrap();
        let game = game(&b);
        // The local lane must not even parse the network acquisition policy.
        let mut invalid_policy = serde_json::to_value(metadata_sources::get(&b).unwrap()).unwrap();
        invalid_policy["background_art"]["sources"] = serde_json::json!(["unsupported"]);
        b.database()
            .unwrap()
            .put_setting(metadata_sources::SETTING, &invalid_policy)
            .unwrap();
        assert!(get(
            &b,
            Request {
                game_id: game.clone(),
                cache_only: true,
                refresh: false
            }
        )
        .unwrap()
        .image
        .is_none());
        b.database()
            .unwrap()
            .delete_setting(metadata_sources::SETTING)
            .unwrap();
        let mut c = metadata_sources::get(&b).unwrap();
        c.background_art.cache_on_scrape = false;
        metadata_sources::save(&b, c.clone()).unwrap();
        prefetch_with(&b, &game, |_, _| panic!("prefetch disabled")).unwrap();
        c.background_art.cache_on_scrape = true;
        metadata_sources::save(&b, c).unwrap();
        let old = put_art(&b, &game);
        prefetch_with(&b, &game, |_, _| {
            Err(ServiceError(ErrorCode::NetworkUnavailable, "fixture"))
        })
        .unwrap();
        assert_eq!(
            get(
                &b,
                Request {
                    game_id: game.clone(),
                    cache_only: true,
                    refresh: false
                }
            )
            .unwrap()
            .image
            .unwrap()
            .path,
            old.path
        );
        assert_eq!(
            prefetch_with(&b, &game, |_, _| Err(ServiceError(
                ErrorCode::Cancelled,
                "fixture"
            )))
            .unwrap_err()
            .0,
            ErrorCode::Cancelled
        );
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn prepared_import_receipt_is_reused_after_game_id_changes_without_publishing_a_half_game() {
        let root = std::env::temp_dir().join(id());
        let live = Backend::open(root.clone()).unwrap();
        let mut stage = live.clone();
        stage.db = Arc::new(Mutex::new(Database::in_memory().unwrap()));
        let staged_game = game(&stage);
        prefetch_with(&stage, &staged_game, |b, q| {
            Ok(Response {
                image: Some(put_art(b, &q.game_id)),
            })
        })
        .unwrap();
        copy_prepared_cache(&stage, &live, &staged_game).unwrap();
        assert!(live.database().unwrap().get_game(&staged_game).is_err());
        let snapshot = stage
            .database()
            .unwrap()
            .prepared_metadata(&staged_game)
            .unwrap();
        let imported = live
            .database()
            .unwrap()
            .import_prepared("/fixture/imported", "fixture", None, &[], Some(&snapshot))
            .unwrap();
        assert_ne!(imported.summary.id, staged_game);
        let cached = get(
            &live,
            Request {
                game_id: imported.summary.id.clone(),
                cache_only: true,
                refresh: false,
            },
        )
        .unwrap()
        .image
        .unwrap();
        assert_eq!(cached.provider, "kun");
        assert_eq!(
            imported.summary.cover_url.as_deref(),
            Some("covers/portrait.png")
        );
        drop(stage);
        drop(live);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn conflicting_metadata_commit_does_not_publish_staged_background_cache() {
        let root = std::env::temp_dir().join(id());
        let live = Backend::open(root.clone()).unwrap();
        let game = game(&live);
        let expected =
            serde_json::to_string(&live.database().unwrap().get_game(&game).unwrap().metadata)
                .unwrap();
        let before = live.database().unwrap().metadata_cache_snapshot().unwrap();
        let mut db = Database::in_memory().unwrap();
        db.restore_verified_snapshot(&*live.database().unwrap())
            .unwrap();
        let mut stage = live.clone();
        stage.db = Arc::new(Mutex::new(db));
        put_art(&stage, &game);
        live.database()
            .unwrap()
            .apply_remote_fields(
                &game,
                "kun",
                "517",
                &[("title".into(), "Changed while loading".into())],
                &[],
                &now(),
                false,
            )
            .unwrap();
        assert!(live
            .database()
            .unwrap()
            .commit_metadata_refresh_with_cache(
                &game,
                &expected,
                &*stage.database().unwrap(),
                &["kun".into()],
                Some(&before)
            )
            .is_err());
        assert!(get(
            &live,
            Request {
                game_id: game,
                cache_only: true,
                refresh: false
            }
        )
        .unwrap()
        .image
        .is_none());
        drop(stage);
        drop(live);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn banner_candidates_use_resolution_and_do_not_automatically_include_story_screenshots() {
        let work = serde_json::json!({"banner":{"url":"https://image.kungal.iloveren.link/banner.webp","origin":"cover","width":1920,"height":1080},"covers":[
            {"url":"https://image.kungal.iloveren.link/wide.webp","width":2400,"height":800}
        ]});
        assert_eq!(
            catalog_landscapes(&work)[0],
            "https://image.kungal.iloveren.link/banner.webp"
        );
        let mut work = work;
        work["banner"]["origin"] = "screenshot".into();
        assert_eq!(
            catalog_landscapes(&work),
            ["https://image.kungal.iloveren.link/wide.webp"]
        );
        let cover = serde_json::json!({"covers":[{"url":"https://image.kungal.iloveren.link/amaka.webp", "width":1538,"height":1080,"cover_kind":"pkgfront"}]});
        assert_eq!(
            catalog_landscapes(&cover),
            ["https://image.kungal.iloveren.link/amaka.webp"]
        );
    }
    #[test]
    fn existing_wide_cover_is_an_immediate_local_fallback_without_creating_a_network_cache_receipt()
    {
        let root = std::env::temp_dir().join(id());
        let b = Backend::open(root.clone()).unwrap();
        let game = game(&b);
        let path = format!("covers/{}.png", "c".repeat(64));
        std::fs::create_dir_all(root.join("covers")).unwrap();
        image::RgbImage::new(1538, 1080)
            .save(root.join(&path))
            .unwrap();
        b.database()
            .unwrap()
            .apply_remote_fields(
                &game,
                "kun",
                "517",
                &[("cover_path".into(), path.clone())],
                &[],
                &now(),
                false,
            )
            .unwrap();
        let image = get(
            &b,
            Request {
                game_id: game,
                cache_only: true,
                refresh: false,
            },
        )
        .unwrap()
        .image
        .unwrap();
        assert_eq!(image.path, path);
        assert_eq!(image.provider, "local");
        assert!(b
            .database()
            .unwrap()
            .metadata_cache_snapshot()
            .unwrap()
            .is_empty());
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[ignore = "requires the live Steam public artwork service; uses only a temporary library"]
    fn live_steam_landscape_download_and_offline_reuse() {
        let root = std::env::temp_dir().join(format!("showroom-live-{}", id()));
        let b = Backend::open(root.clone()).unwrap();
        let result = (|| {
            let game = b.database()?.import_installation(
                "/fixture/live-showroom",
                "Aokana",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "fixture",
            )?;
            b.database()?.apply_remote_fields(
                &game,
                "steam",
                "1044620",
                &[("title".into(), "Aokana".into())],
                &[],
                &now(),
                true,
            )?;
            prefetch(&b, &game)?;
            let image = get(
                &b,
                Request {
                    game_id: game.clone(),
                    refresh: false,
                    cache_only: true,
                },
            )?
            .image
            .ok_or(invalid("未获取到横图。"))?;
            assert!(usable(&b, &image.path));
            assert_eq!(image.provider, "steam");
            let cached = get(
                &b,
                Request {
                    game_id: game.clone(),
                    refresh: false,
                    cache_only: false,
                },
            )?
            .image
            .unwrap();
            assert_eq!(image.path, cached.path);
            assert!(b.database()?.get_game(&game)?.summary.cover_url.is_none());
            Ok::<_, ServiceError>(())
        })();
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
        result.unwrap();
    }
    #[test]
    fn landscape_selection_excludes_portraits_backs_censored_and_untrusted_images() {
        let work = serde_json::json!({"covers": [
            {"url":"https://image.kungal.iloveren.link/portrait.jpg", "width":1200,"height":1600},
            {"url":"https://image.kungal.iloveren.link/back.jpg", "width":1920,"height":1080,"cover_kind":"pkgback"},
            {"url":"https://image.kungal.iloveren.link/blur.jpg", "width":1920,"height":1080,"origin":"censored"},
            {"url":"https://untrusted.test/art.jpg", "width":1920,"height":1080},
            {"url":"https://image.kungal.iloveren.link/small.jpg", "width":640,"height":360},
            {"url":"https://image.kungal.iloveren.link/good.jpg", "width":1920,"height":1080}
        ]});
        assert_eq!(
            catalog_landscapes(&work),
            ["https://image.kungal.iloveren.link/good.jpg"]
        );
    }
    #[test]
    fn cached_art_survives_reopen_without_replacing_the_library_cover() {
        let root = std::env::temp_dir().join(format!("showroom-cache-{}", id()));
        let b = Backend::open(root.clone()).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                "/fixture/showroom",
                "fixture",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "fixture",
            )
            .unwrap();
        let identity = catalog_identity::Input::read(&b, &game).unwrap();
        let key = format!("showroom-art:v1:{}", identity.key());
        let path = format!("covers/{}.png", "b".repeat(64));
        std::fs::create_dir_all(root.join("covers")).unwrap();
        image::RgbImage::new(1600, 900)
            .save(root.join(&path))
            .unwrap();
        let artwork = Some(Artwork {
            path: path.clone(),
            provider: "steam".into(),
            source_url: "https://shared.akamai.steamstatic.com/steam/apps/123/library_hero.jpg"
                .into(),
        });
        b.database()
            .unwrap()
            .save_metadata_cache(
                "kun",
                &key,
                Some(&serde_json::to_string(&artwork).unwrap()),
                "success",
                None,
                &now(),
            )
            .unwrap();
        drop(b);
        let b = Backend::open(root.clone()).unwrap();
        let response = get(
            &b,
            Request {
                game_id: game.clone(),
                refresh: false,
                cache_only: false,
            },
        )
        .unwrap();
        assert_eq!(response.image.unwrap().path, path);
        assert!(b
            .database()
            .unwrap()
            .get_game(&game)
            .unwrap()
            .summary
            .cover_url
            .is_none());
        b.database()
            .unwrap()
            .apply_remote_fields(
                &game,
                "steam",
                "456",
                &[("title".into(), "New identity".into())],
                &[],
                &now(),
                true,
            )
            .unwrap();
        assert_ne!(
            catalog_identity::Input::read(&b, &game).unwrap().key(),
            identity.key()
        );
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn cached_landscape_checks_real_dimensions_and_never_accepts_arbitrary_paths() {
        let root = std::env::temp_dir().join(format!("showroom-art-{}", id()));
        let b = Backend::open(root.clone()).unwrap();
        std::fs::create_dir_all(root.join("covers")).unwrap();
        let path = format!("covers/{}.png", "a".repeat(64));
        image::RgbImage::new(1600, 900)
            .save(root.join(&path))
            .unwrap();
        assert!(usable(&b, &path));
        image::RgbImage::new(900, 1200)
            .save(root.join(&path))
            .unwrap();
        assert!(!usable(&b, &path));
        for path in ["../secret.png", "/tmp/art.png", "covers/../../art.png"] {
            assert!(!usable(&b, path));
        }
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
}
