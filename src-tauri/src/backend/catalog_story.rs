//! Supplementary story information, cached separately from scraped library fields.
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Deserialize)]
pub struct Request {
    pub game_id: String,
    #[serde(default)]
    pub refresh: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Snapshot {
    pub remote_id: String,
    pub refs: Vec<Value>,
    pub characters: Vec<Value>,
    pub credits: Vec<Value>,
    pub relations: Vec<Value>,
    pub series: Vec<Value>,
    pub playtimes: Vec<Value>,
    pub fetched_at: String,
    pub cached: bool,
    pub stale: bool,
    pub message: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Response {
    pub snapshot: Option<Snapshot>,
}

pub fn get(b: &Backend, request: Request) -> Result<Response> {
    get_with(b, request, |scope, anchors| {
        kun::catalog_work(
            scope,
            anchors,
            "refs,characters,credits,relations,series,playtimes",
        )
    })
}

fn get_with(
    b: &Backend,
    request: Request,
    fetch: impl FnOnce(&Backend, &BTreeMap<String, String>) -> Result<Option<Value>>,
) -> Result<Response> {
    let identity = catalog_identity::Input::read(b, &request.game_id)?;
    let bindings = identity.resolve(b, &request.game_id, request.refresh)?;
    if bindings.is_empty() {
        return Ok(Response { snapshot: None });
    }
    let key = if identity.is_platform() {
        format!(
            "catalog-story:v2:{}:{}",
            identity.key(),
            serde_json::to_string(&bindings).unwrap()
        )
    } else {
        format!(
            "catalog-story:v1:{}",
            serde_json::to_string(&bindings).unwrap()
        )
    };
    // Cache empty matches too, so absent catalog entries do not cost a lookup on every visit.
    let cached = b
        .database()?
        .metadata_cache_response("kun", &key)?
        .and_then(|(raw, _)| serde_json::from_str::<Option<Snapshot>>(&raw).ok())
        .filter(|entry| {
            entry
                .as_ref()
                .is_none_or(|s| kun_ratings::matches_work(&s.remote_id, &s.refs, &bindings))
        });
    if !request.refresh {
        if let Some(mut snapshot) = cached.clone() {
            if let Some(s) = &mut snapshot {
                s.cached = true;
            }
            return Ok(Response { snapshot });
        }
    }
    let scope = metadata_sources::source_scope(b, "kun")?;
    let result = fetch(&scope, &bindings);
    if catalog_identity::Input::read(b, &request.game_id)? != identity {
        return Err(ServiceError(
            ErrorCode::Cancelled,
            "作品绑定已变化，请重新加载作品资料。",
        ));
    }
    let result = result.and_then(|work| {
        let snapshot = work
            .map(|w| -> Result<Snapshot> {
                let rows = |key: &str| {
                    w[key]
                        .as_array()
                        .cloned()
                        .ok_or(invalid("Catalog 作品资料格式无效。"))
                };
                let snapshot = Snapshot {
                    remote_id: w["id"].as_str().unwrap_or_default().into(),
                    refs: rows("refs")?,
                    characters: rows("characters")?,
                    credits: rows("credits")?,
                    relations: rows("relations")?,
                    series: rows("series")?,
                    playtimes: rows("playtimes")?,
                    fetched_at: now(),
                    cached: false,
                    stale: false,
                    message: None,
                };
                if !kun_ratings::matches_work(&snapshot.remote_id, &snapshot.refs, &bindings) {
                    return Err(ServiceError(
                        ErrorCode::Conflict,
                        "人物资料与当前作品的来源绑定不一致，未应用本次结果。",
                    ));
                }
                Ok(snapshot)
            })
            .transpose()?;
        b.database()?.save_metadata_cache(
            "kun",
            &key,
            Some(&serde_json::to_string(&snapshot).unwrap()),
            "success",
            None,
            &now(),
        )?;
        Ok(snapshot)
    });
    match result {
        Ok(snapshot) => Ok(Response { snapshot }),
        Err(error) if error.0 == ErrorCode::Cancelled => Err(error),
        Err(error) => match cached.flatten() {
            Some(mut snapshot) => {
                snapshot.cached = true;
                snapshot.stale = true;
                snapshot.message = Some(format!("{} 正在显示上次获取的资料。", error.1));
                Ok(Response {
                    snapshot: Some(snapshot),
                })
            }
            None => Err(error),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn work() -> Value {
        serde_json::from_str(include_str!("fixtures/kun-517-story.json")).unwrap()
    }
    fn library() -> (Backend, String, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("neko-story-{}", id()));
        let b = Backend::open(root.clone()).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                "/fixture/story",
                "fixture",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "fixture",
            )
            .unwrap();
        b.database()
            .unwrap()
            .apply_remote_fields(
                &game,
                "vndb",
                "v31813",
                &[("title".into(), "fixture".into())],
                &[],
                &now(),
                true,
            )
            .unwrap();
        (b, game, root)
    }
    fn request(game: &str, refresh: bool) -> Request {
        Request {
            game_id: game.into(),
            refresh,
        }
    }
    #[test]
    fn exact_lookup_caches_roster_and_falls_back_offline_without_changing_metadata() {
        let (b, game, root) = library();
        let fresh = get_with(&b, request(&game, false), |scope, anchors| {
            assert_eq!(anchors.get("vndb").unwrap(), "v31813");
            assert!(scope.metadata_deadline.is_some());
            Ok(Some(work()))
        })
        .unwrap()
        .snapshot
        .unwrap();
        assert_eq!(fresh.characters.len(), 35);
        let cached = get_with(&b, request(&game, false), |_, _| panic!("must be offline"))
            .unwrap()
            .snapshot
            .unwrap();
        assert!(cached.cached);
        assert_eq!(cached.characters, fresh.characters);
        let stale = get_with(&b, request(&game, true), |_, _| {
            Err(ServiceError(ErrorCode::NetworkUnavailable, "offline"))
        })
        .unwrap()
        .snapshot
        .unwrap();
        assert!(stale.stale && stale.cached);
        assert_eq!(stale.credits, fresh.credits);
        assert!(!b
            .database()
            .unwrap()
            .list_external_sources(&game)
            .unwrap()
            .iter()
            .any(|s| s.provider == "kun"));
        assert_eq!(
            b.database()
                .unwrap()
                .get_game(&game)
                .unwrap()
                .metadata
                .len(),
            1
        );
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn no_match_is_cached_but_can_be_explicitly_refreshed() {
        let (b, game, root) = library();
        assert!(get_with(&b, request(&game, false), |_, _| Ok(None))
            .unwrap()
            .snapshot
            .is_none());
        assert!(get_with(&b, request(&game, false), |_, _| panic!(
            "empty result is cached"
        ))
        .unwrap()
        .snapshot
        .is_none());
        assert!(get_with(&b, request(&game, true), |_, _| Ok(Some(work())))
            .unwrap()
            .snapshot
            .is_some());
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn mismatched_work_and_inflight_rebind_are_not_cached() {
        let (b, game, root) = library();
        let mut wrong = work();
        wrong["refs"] = serde_json::json!([]);
        assert_eq!(
            get_with(&b, request(&game, true), |_, _| Ok(Some(wrong)))
                .unwrap_err()
                .0,
            ErrorCode::Conflict
        );
        let result = get_with(&b, request(&game, true), |_, _| {
            b.database()
                .unwrap()
                .apply_remote_fields(
                    &game,
                    "vndb",
                    "v1",
                    &[("title".into(), "other".into())],
                    &[],
                    &now(),
                    true,
                )
                .unwrap();
            Ok(Some(work()))
        });
        assert_eq!(result.unwrap_err().0, ErrorCode::Cancelled);
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn platform_only_library_loads_characters_from_catalog_without_overwriting_native_fields() {
        let root = std::env::temp_dir().join(format!("neko-platform-story-{}", id()));
        let b = Backend::open(root.clone()).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                "/fixture/platform-story",
                "folder",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "fixture",
            )
            .unwrap();
        b.database()
            .unwrap()
            .apply_remote_fields(
                &game,
                "hikarifield",
                "123",
                &[
                    ("title".into(), "官方名称".into()),
                    ("description".into(), "官方简介".into()),
                ],
                &[],
                &now(),
                true,
            )
            .unwrap();
        let before = serde_json::to_value(b.database().unwrap().get_game(&game).unwrap()).unwrap();
        let identity = catalog_identity::Input::read(&b, &game).unwrap();
        b.database()
            .unwrap()
            .save_metadata_cache(
                "kun",
                &format!("platform-catalog:v1:{}", identity.key()),
                Some(&serde_json::to_string(&Some(work())).unwrap()),
                "success",
                None,
                &now(),
            )
            .unwrap();
        let snapshot = get_with(&b, request(&game, false), |_, anchors| {
            assert_eq!(anchors["kun"], "517");
            Ok(Some(work()))
        })
        .unwrap()
        .snapshot
        .unwrap();
        assert_eq!(snapshot.characters.len(), 35);
        let detail = b.database().unwrap().get_game(&game).unwrap();
        assert_eq!(detail.summary.title, "官方名称");
        assert_eq!(serde_json::to_value(&detail).unwrap(), before);
        assert!(detail.metadata.iter().all(|f| f.provider == "hikarifield"));

        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
}
