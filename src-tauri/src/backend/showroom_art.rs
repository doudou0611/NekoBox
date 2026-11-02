//! Landscape presentation assets. Never changes the library's portrait cover.
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
const MIN_LANDSCAPE_ASPECT: f64 = 1.35;
const SELECTION_REVISION: u64 = 3;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Policy {
    #[serde(default = "legacy_policy_version")]
    pub version: u8,
    pub cache_on_scrape: bool,
    pub sources: Vec<String>,
}
fn legacy_policy_version() -> u8 {
    1
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            version: 2,
            cache_on_scrape: true,
            sources: vec!["potatovn".into(), "steam".into(), "kun".into()],
        }
    }
}
impl Policy {
    pub(crate) fn normalize(&mut self) {
        if self.version < 2 {
            if self.sources == ["steam", "kun"] {
                self.sources.insert(0, "potatovn".into());
            }
            self.version = 2;
        }
    }
    pub fn validate(&self) -> Result<()> {
        if self.version != 2
            || self.sources.len() > 3
            || self
                .sources
                .iter()
                .any(|p| !["potatovn", "steam", "kun"].contains(&p.as_str()))
            || self
                .sources
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != self.sources.len()
        {
            return Err(invalid(
                "横版背景来源无效，请选择不重复的 PotatoVN、Steam 或鲲 Galgame。",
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

#[derive(Deserialize)]
pub struct ImportImage {
    pub game_id: String,
    pub path: String,
}
pub fn import_image(b: &Backend, request: ImportImage) -> Result<app_settings::CustomArtwork> {
    use sha2::{Digest, Sha256};
    use std::io::{Cursor, Read};
    b.database()?.get_game(&request.game_id)?;
    let path = std::path::Path::new(&request.path);
    if !path.is_absolute() {
        return Err(invalid("请选择完整的背景图片路径。"));
    }
    let file = std::fs::File::open(path).map_err(|_| invalid("背景图片无法读取。"))?;
    if !file
        .metadata()
        .map_err(|_| invalid("无法读取图片信息。"))?
        .is_file()
    {
        return Err(invalid("请选择背景图片文件。"));
    }
    let mut bytes = Vec::new();
    file.take(32 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid("背景图片读取失败。"))?;
    if bytes.len() > 32 * 1024 * 1024 {
        return Err(invalid("背景图片不能超过 32 MiB。"));
    }
    let image = thumbnails::bounded_image(&bytes).map_err(|_| {
        invalid("请选择有效的 PNG、JPEG、WebP 或 GIF 图片，图片尺寸过大时请先缩小。")
    })?;
    if image.width() < 64
        || image.height() < 64
        || !(0.1..=10.0).contains(&(image.width() as f64 / image.height() as f64))
    {
        return Err(invalid("图片尺寸过小或比例过于极端，请更换图片。"));
    }
    let image = if image.width() > 3840 || image.height() > 2160 {
        image.thumbnail(3840, 2160)
    } else {
        image
    };
    let aspect = image.width() as f64 / image.height() as f64;
    let mut output = Cursor::new(Vec::new());
    image
        .write_to(&mut output, image::ImageFormat::Png)
        .map_err(|_| invalid("无法编码背景图片。"))?;
    let bytes = output.into_inner();
    let hash = format!("{:x}", Sha256::digest(&bytes));
    let relative = format!("covers/{hash}.png");
    std::fs::create_dir_all(b.data_directory.join("covers"))
        .map_err(|_| permission("无法创建图片缓存目录。"))?;
    import_metadata::persist_cover(b, &b.data_directory.join(&relative), &bytes, &relative)?;
    super::asset_registry::record_verified(
        b,
        crate::database::assets::AssetEntity::CustomArtwork,
        &request.game_id,
        &relative,
        &hash,
        bytes.len() as u64,
    )?;
    Ok(app_settings::CustomArtwork {
        path: relative,
        aspect,
    })
}

pub(crate) fn usable(b: &Backend, path: &str) -> bool {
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
    // Explicit catalog banners are chosen for presentation; package fronts are
    // a last resort even when their pixel count exceeds a dedicated banner.
    // Screenshots are handled separately with local spoiler policy, never here.
    let mut images = work["covers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|image| (image, 1_u8))
        .collect::<Vec<_>>();
    if let Some(cover) = work.get("cover").filter(|v| v.is_object()) {
        images.push((cover, 1));
    }
    if let Some(banner) = work
        .get("banner")
        .filter(|v| v.is_object() && v["origin"] == "cover")
    {
        images.push((banner, 0));
    }
    images.retain(|(v, _)| {
        let w = v["width"].as_u64().unwrap_or(0);
        let h = v["height"].as_u64().unwrap_or(0);
        w >= 960
            && h >= 360
            && w as f64 / h as f64 >= MIN_LANDSCAPE_ASPECT
            && w as f64 / h as f64 <= 3.5
            && v["cover_kind"] != "pkgback"
            && v["origin"] != "censored"
            && v["origin"] != "screenshot"
            && v["url"].as_str().is_some_and(kun::trusted_image)
    });
    images.sort_by_key(|(v, purpose)| {
        // Only compare resolution after purpose. Unknown cover kinds remain
        // ordinary cover candidates rather than being guessed as background art.
        let purpose = if *purpose == 0 {
            0
        } else if v["cover_kind"] == "pkgfront" {
            2
        } else {
            1
        };
        (
            purpose,
            std::cmp::Reverse(
                v["width"]
                    .as_u64()
                    .unwrap_or(0)
                    .saturating_mul(v["height"].as_u64().unwrap_or(0)),
            ),
        )
    });
    let mut urls = images
        .into_iter()
        .filter_map(|(v, _)| v["url"].as_str().map(str::to_owned))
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
    let identity = catalog_identity::Input::artwork(b, &request.game_id)?;
    let key = format!("showroom-art:v1:{}", identity.key());
    // Offline display stays independent of source settings. Online scraping must
    // re-evaluate a previously cached selection after its source order changes.
    let policy = if request.cache_only {
        None
    } else {
        Some(metadata_sources::get(b)?.background_art)
    };
    let cached = b
        .database()?
        .metadata_cache_response("kun", &key)?
        .and_then(|(raw, at)| {
            serde_json::from_str::<Option<Artwork>>(&raw)
                .ok()
                .map(|image| {
                    let current = policy
                        .as_ref()
                        .is_some_and(|policy| receipt_matches(&raw, policy));
                    (image, at, current)
                })
        });
    if !request.refresh {
        if let Some((image, at, current)) = &cached {
            let recent = chrono::DateTime::parse_from_rfc3339(at).is_ok_and(|at| {
                (chrono::Utc::now() - at.with_timezone(&chrono::Utc)).num_seconds() < 86400
            });
            // Old selections remain instant/offline. The next scrape or explicit
            // online refresh re-evaluates their purpose without deleting the file.
            if (request.cache_only || *current)
                && (image.as_ref().is_some_and(|image| usable(b, &image.path))
                    || (image.is_none() && recent))
            {
                return Ok(Response {
                    image: image.clone(),
                });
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
    let policy = policy.unwrap_or_default();
    let mut catalog = None;
    let mut catalog_attempted = false;
    let mut image = select_sources(&policy, |provider| {
        b.ensure_search_active()?;
        let scope = metadata_sources::source_scope(b, provider)?;
        if provider == "potatovn" {
            if let Some(id) = identity.vndb_id() {
                return super::potatovn_art::fetch(&scope, id, request.refresh);
            }
            load_catalog(
                &scope,
                &request,
                &identity,
                &mut catalog_attempted,
                &mut catalog,
            )?;
            return match catalog
                .as_ref()
                .and_then(|work| unique_reference(work, "vndb"))
            {
                Some(id) => super::potatovn_art::fetch(&scope, &id, request.refresh),
                None => Ok(None),
            };
        }
        let candidates = if provider == "kun" {
            load_catalog(
                &scope,
                &request,
                &identity,
                &mut catalog_attempted,
                &mut catalog,
            )?;
            match &catalog {
                Some(work) => catalog_landscapes(work),
                None => return Ok(None),
            }
        } else {
            if identity.steam_id().is_none() {
                load_catalog(
                    &scope,
                    &request,
                    &identity,
                    &mut catalog_attempted,
                    &mut catalog,
                )?;
            }
            let catalog_steam = catalog
                .as_ref()
                .and_then(|work| unique_reference(work, "steam"));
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
    if needs_discovered_steam(&policy, image.as_ref()) && identity.steam_id().is_none() {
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
    if catalog_identity::Input::artwork(b, &request.game_id)? != identity {
        return Err(ServiceError(
            ErrorCode::Cancelled,
            "作品绑定已变化，背景未应用。",
        ));
    }
    // Failed downloads must not persist as "this game has no background".
    if let Some(art) = &image {
        // Cached selections can predate content-addressed naming or retain a
        // user-approved image under its existing cache name. The bytes, not the
        // filename, are authoritative for the asset identity.
        let stamp = b.assets.register_existing(&art.path, None)?;
        super::asset_registry::record_verified(
            b,
            crate::database::assets::AssetEntity::CustomArtwork,
            &request.game_id,
            &art.path,
            &stamp.sha256,
            stamp.size_bytes,
        )?;
        let mut receipt = serde_json::to_value(&image).unwrap();
        receipt["selection_revision"] = SELECTION_REVISION.into();
        receipt["policy_sources"] = serde_json::json!(policy.sources);
        b.database()?.save_metadata_cache(
            "kun",
            &key,
            Some(&serde_json::to_string(&receipt).unwrap()),
            "success",
            None,
            &now(),
        )?;
    }
    Ok(Response {
        image: image
            .or_else(|| cached.and_then(|(image, _, _)| image.filter(|art| usable(b, &art.path)))),
    })
}

fn receipt_matches(raw: &str, policy: &Policy) -> bool {
    serde_json::from_str::<Value>(raw)
        .ok()
        .is_some_and(|value| {
            value["selection_revision"].as_u64() == Some(SELECTION_REVISION)
                && value["policy_sources"] == serde_json::json!(policy.sources)
        })
}

fn needs_discovered_steam(policy: &Policy, image: Option<&Artwork>) -> bool {
    let Some(steam) = policy.sources.iter().position(|source| source == "steam") else {
        return false;
    };
    image.is_none()
        || image.is_some_and(|art| {
            policy
                .sources
                .iter()
                .position(|source| source == &art.provider)
                .is_some_and(|current| steam < current)
        })
}

fn unique_reference(work: &Value, provider: &str) -> Option<String> {
    let ids = work["refs"]
        .as_array()?
        .iter()
        .filter(|r| r["source"] == provider)
        .filter_map(|r| r["external_id"].as_str())
        .filter(|id| provider != "vndb" || super::potatovn_art::banner_url(id).is_some())
        .collect::<std::collections::BTreeSet<_>>();
    (ids.len() == 1).then(|| ids.into_iter().next().unwrap().to_owned())
}
fn load_catalog(
    b: &Backend,
    request: &Request,
    identity: &catalog_identity::Input,
    attempted: &mut bool,
    catalog: &mut Option<Value>,
) -> Result<()> {
    if *attempted {
        return Ok(());
    }
    *attempted = true;
    let bindings = identity.resolve_artwork(b, &request.game_id, request.refresh)?;
    if !bindings.is_empty() {
        *catalog = kun::catalog_art_work(b, &bindings)?;
    }
    Ok(())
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
    let identity = catalog_identity::Input::artwork(stage, game)?;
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
    #[test]
    fn catalog_vndb_ref_selects_potatovn_cache_and_preserves_portrait_and_offline_art() {
        let root = std::env::temp_dir().join(id());
        let b = Backend::open(root.clone()).unwrap();
        let game = game(&b);
        let cached = put_art(&b, &game);
        let work = serde_json::json!({"object":"work","id":"517","medium":"galgame","refs":[{"source":"vndb","external_id":"v31813"}],"covers":[]});
        assert_eq!(unique_reference(&work, "vndb").as_deref(), Some("v31813"));
        assert!(unique_reference(&serde_json::json!({"refs":[{"source":"vndb","external_id":"v1"},{"source":"vndb","external_id":"v2"}]}),"vndb").is_none());
        b.database()
            .unwrap()
            .save_metadata_cache(
                "kun",
                "showroom-catalog:v1:517",
                Some(&work.to_string()),
                "success",
                None,
                &now(),
            )
            .unwrap();
        let receipt = serde_json::json!({"path":cached.path});
        b.database()
            .unwrap()
            .save_metadata_cache(
                "potatovn",
                "potatovn-banner:v1:v31813",
                Some(&receipt.to_string()),
                "success",
                None,
                &now(),
            )
            .unwrap();
        let selected = get(
            &b,
            Request {
                game_id: game.clone(),
                refresh: false,
                cache_only: false,
            },
        )
        .unwrap()
        .image
        .unwrap();
        assert_eq!(selected.provider, "potatovn");
        assert_eq!(
            selected.source_url,
            "https://statics.potatovn.net/banner/v31813.png"
        );
        assert_eq!(
            b.database()
                .unwrap()
                .get_game(&game)
                .unwrap()
                .summary
                .cover_url
                .as_deref(),
            Some("covers/portrait.png")
        );
        assert_eq!(
            get(
                &b,
                Request {
                    game_id: game,
                    refresh: false,
                    cache_only: true
                }
            )
            .unwrap()
            .image
            .unwrap()
            .provider,
            "potatovn"
        );
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn steam_discovered_in_catalog_still_respects_the_selected_provider_priority() {
        let art = Artwork {
            path: "covers/fixture.png".into(),
            provider: "kun".into(),
            source_url: String::new(),
        };
        let mut policy = Policy::default();
        assert!(needs_discovered_steam(&policy, Some(&art)));
        policy.sources.reverse();
        assert!(!needs_discovered_steam(&policy, Some(&art)));
        assert!(needs_discovered_steam(&policy, None));
        policy.sources = vec!["kun".into()];
        assert!(!needs_discovered_steam(&policy, None));
    }
    #[test]
    fn changing_background_priority_invalidates_online_selection_without_losing_offline_art() {
        let root = std::env::temp_dir().join(id());
        let b = Backend::open(root.clone()).unwrap();
        let game = game(&b);
        let art = put_art(&b, &game);
        let mut policy = Policy::default();
        let mut receipt = serde_json::to_value(&art).unwrap();
        receipt["selection_revision"] = SELECTION_REVISION.into();
        receipt["policy_sources"] = serde_json::json!(policy.sources);
        let raw = receipt.to_string();
        assert!(receipt_matches(&raw, &policy));
        policy.sources.reverse();
        assert!(!receipt_matches(&raw, &policy));
        assert!(!receipt_matches(
            &serde_json::to_string(&art).unwrap(),
            &policy
        ));
        let mut config = metadata_sources::get(&b).unwrap();
        config.background_art = policy;
        metadata_sources::save(&b, config).unwrap();
        assert_eq!(
            get(
                &b,
                Request {
                    game_id: game,
                    cache_only: true,
                    refresh: false
                }
            )
            .unwrap()
            .image
            .unwrap()
            .path,
            art.path
        );
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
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
        assert_eq!(loaded.background_art.sources, ["potatovn", "steam", "kun"]);
        let mut old: Policy =
            serde_json::from_str(r#"{"cache_on_scrape":true,"sources":["steam","kun"]}"#).unwrap();
        old.normalize();
        assert_eq!(old.sources, ["potatovn", "steam", "kun"]);
        old.sources = vec!["steam".into(), "kun".into()];
        old.normalize();
        assert_eq!(old.sources, ["steam", "kun"]);
        for sources in [vec!["kun".into(), "kun".into()], vec!["unknown".into()]] {
            c.background_art.sources = sources;
            assert!(metadata_sources::save(&b, c.clone()).is_err());
        }
        c.background_art = Policy {
            cache_on_scrape: false,
            sources: vec![],
            ..Default::default()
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
            if source == "potatovn" {
                return Ok(None);
            }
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
        assert_eq!(calls, ["potatovn", "steam", "kun"]);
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
        db.restore_verified_snapshot(&live.database().unwrap())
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
                &stage.database().unwrap(),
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
    fn banner_candidates_prioritize_purpose_before_resolution_and_exclude_story_screenshots() {
        let work = serde_json::json!({"banner":{"url":"https://image.kungal.iloveren.link/banner.webp","origin":"cover","width":1920,"height":1080},"covers":[
            {"url":"https://image.kungal.iloveren.link/wide.webp","width":4800,"height":2400}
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
    fn package_front_is_a_fallback_after_suitable_presentation_covers() {
        let work = serde_json::json!({"covers": [
            {"url":"https://image.kungal.iloveren.link/package.webp", "width":6000,"height":4000,"cover_kind":"pkgfront"},
            {"url":"https://image.kungal.iloveren.link/art.webp", "width":1600,"height":900},
            {"url":"https://image.kungal.iloveren.link/shot.webp", "width":4000,"height":2000,"origin":"screenshot"}
        ]});
        assert_eq!(
            catalog_landscapes(&work),
            [
                "https://image.kungal.iloveren.link/art.webp",
                "https://image.kungal.iloveren.link/package.webp"
            ]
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
    fn custom_image_import_is_portable_and_preserves_the_library_cover() {
        let root = std::env::temp_dir().join(id());
        let b = Backend::open(root.join("data")).unwrap();
        let game = game(&b);
        let original = b
            .database()
            .unwrap()
            .get_game(&game)
            .unwrap()
            .summary
            .cover_url;
        let source = root.join("user-art.png");
        image::RgbImage::new(1600, 900).save(&source).unwrap();
        let imported = import_image(
            &b,
            ImportImage {
                game_id: game.clone(),
                path: source.to_string_lossy().into(),
            },
        )
        .unwrap();
        assert_eq!(imported.aspect, 1600.0 / 900.0);
        std::fs::remove_file(source).unwrap();
        assert!(b.data_directory.join(&imported.path).is_file());
        let hash = imported
            .path
            .strip_prefix("covers/")
            .and_then(|name| name.strip_suffix(".png"))
            .unwrap();
        assert_eq!(
            b.database()
                .unwrap()
                .get_asset(hash)
                .unwrap()
                .unwrap()
                .managed_relative_path,
            imported.path
        );
        let mut settings = app_settings::get(&b).unwrap();
        settings.artwork_compositions.insert(
            game.clone(),
            app_settings::ArtworkComposition {
                image: Some(imported.clone()),
                ..Default::default()
            },
        );
        app_settings::save(&b, settings).unwrap();
        assert_eq!(
            b.database()
                .unwrap()
                .get_game(&game)
                .unwrap()
                .summary
                .cover_url,
            original
        );
        drop(b);
        let b = Backend::open(root.join("data")).unwrap();
        assert_eq!(
            app_settings::get(&b).unwrap().artwork_compositions[&game]
                .image
                .as_ref()
                .unwrap()
                .path,
            imported.path
        );
        let invalid = root.join("bad.png");
        std::fs::write(&invalid, b"not an image").unwrap();
        assert!(import_image(
            &b,
            ImportImage {
                game_id: game.clone(),
                path: invalid.to_string_lossy().into()
            }
        )
        .is_err());
        assert!(import_image(
            &b,
            ImportImage {
                game_id: game,
                path: "relative.png".into()
            }
        )
        .is_err());
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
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
