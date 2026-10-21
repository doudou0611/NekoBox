//! Community scores are a local snapshot, independent of metadata field priority.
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
    pub ratings: Vec<Value>,
    pub refs: Vec<Value>,
    pub fetched_at: Option<String>,
    pub cached: bool,
    pub stale: bool,
    pub message: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Response {
    pub snapshot: Option<Snapshot>,
}

pub(crate) fn anchors(b: &Backend, game: &str) -> Result<BTreeMap<String, String>> {
    let mut anchors = BTreeMap::new();
    for source in b.database()?.list_external_sources(game)? {
        if !["kun", "vndb", "bangumi", "steam"].contains(&source.provider.as_str()) {
            continue;
        }
        let Some(id) = source.remote_id else { continue };
        let digits = if source.provider == "vndb" {
            id.strip_prefix('v').unwrap_or("")
        } else {
            &id
        };
        if digits.is_empty() || digits.len() > 20 || !digits.bytes().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if anchors
            .insert(source.provider, id.clone())
            .is_some_and(|old| old != id)
        {
            return Err(invalid("同一来源存在多个作品绑定，请先确认作品身份。"));
        }
    }
    Ok(anchors)
}

fn matches(snapshot: &Snapshot, anchors: &BTreeMap<String, String>) -> bool {
    matches_work(&snapshot.remote_id, &snapshot.refs, anchors)
}

pub(crate) fn matches_work(
    remote_id: &str,
    refs: &[Value],
    anchors: &BTreeMap<String, String>,
) -> bool {
    if remote_id.is_empty()
        || !remote_id.bytes().all(|c| c.is_ascii_digit())
        || anchors.get("kun").is_some_and(|id| id != remote_id)
    {
        return false;
    }
    let mut matched = anchors.contains_key("kun");
    for (provider, id) in anchors.iter().filter(|(p, _)| p.as_str() != "kun") {
        let ids = refs
            .iter()
            .filter_map(|r| {
                (r["source"].as_str() == Some(provider.as_str()))
                    .then(|| r["external_id"].as_str())
                    .flatten()
                    .filter(|id| provider != "vndb" || id.starts_with('v'))
            })
            .collect::<Vec<_>>();
        if !ids.is_empty() {
            if !ids.contains(&id.as_str()) {
                return false;
            }
            matched = true;
        }
    }
    matched
}

fn local_snapshot(
    b: &Backend,
    game: &str,
    anchors: &BTreeMap<String, String>,
) -> Result<Option<Snapshot>> {
    let detail = b.database()?.get_game(game)?;
    let Some(field) = detail.metadata.iter().find(|f| {
        f.provider == "kun"
            && f.field == "source_ratings"
            && !f.manually_edited
            && f.remote_id.as_ref() == anchors.get("kun")
    }) else {
        return Ok(None);
    };
    let decode = |value: &str| {
        serde_json::from_str::<String>(value)
            .ok()
            .and_then(|raw| serde_json::from_str::<Vec<Value>>(&raw).ok())
    };
    let Some(ratings) = decode(&field.value) else {
        return Ok(None);
    };
    let refs = detail
        .metadata
        .iter()
        .find(|f| {
            f.provider == "kun"
                && f.field == "external_refs"
                && !f.manually_edited
                && f.remote_id == field.remote_id
        })
        .and_then(|f| decode(&f.value))
        .unwrap_or_default();
    let snapshot = Snapshot {
        remote_id: field.remote_id.clone().unwrap_or_default(),
        ratings,
        refs,
        fetched_at: field.fetched_at.clone(),
        cached: true,
        stale: false,
        message: None,
    };
    Ok(matches(&snapshot, anchors).then_some(snapshot))
}

pub fn get(b: &Backend, request: Request) -> Result<Response> {
    get_with(b, request, kun::ratings_work)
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
            "ratings-wall:v2:{}:{}",
            identity.key(),
            serde_json::to_string(&bindings).unwrap()
        )
    } else {
        format!("ratings-wall:{}", serde_json::to_string(&bindings).unwrap())
    };
    let cached = b
        .database()?
        .metadata_cache_response("kun", &key)?
        .and_then(|(raw, _)| serde_json::from_str::<Snapshot>(&raw).ok())
        .filter(|s| matches(s, &bindings));
    let local = local_snapshot(b, &request.game_id, &bindings)?;
    let mut previous = [cached, local]
        .into_iter()
        .flatten()
        .max_by(|a, b| a.fetched_at.cmp(&b.fetched_at));
    if !request.refresh {
        if let Some(mut snapshot) = previous.take() {
            snapshot.cached = true;
            return Ok(Response {
                snapshot: Some(snapshot),
            });
        }
        // An explicit refresh may resolve an exact existing site ID. Opening a
        // detail page must not silently enable another metadata provider.
        if !bindings.contains_key("kun") && !identity.is_platform() {
            return Ok(Response { snapshot: None });
        }
    }
    let scope = metadata_sources::source_scope(b, "kun")?;
    let result = fetch(&scope, &bindings);
    if catalog_identity::Input::read(b, &request.game_id)? != identity {
        return Err(ServiceError(
            ErrorCode::Cancelled,
            "作品绑定已变化，请重新加载安利墙。",
        ));
    }
    let result = result.and_then(|work| {
        let work = work.ok_or(ServiceError(
            ErrorCode::NotFound,
            "鲲 Galgame 暂未找到对应作品的评分。",
        ))?;
        let snapshot = Snapshot {
            remote_id: work["id"].as_str().unwrap_or_default().into(),
            ratings: work["ratings"]
                .as_array()
                .cloned()
                .ok_or(invalid("鲲 Galgame 评分格式无效。"))?,
            refs: work["refs"].as_array().cloned().unwrap_or_default(),
            fetched_at: Some(now()),
            cached: false,
            stale: false,
            message: None,
        };
        if !matches(&snapshot, &bindings) {
            return Err(ServiceError(
                ErrorCode::Conflict,
                "评分与当前作品的来源绑定不一致，未应用本次结果。",
            ));
        }
        b.database()?.save_metadata_cache(
            "kun",
            &key,
            Some(&serde_json::to_string(&snapshot).unwrap()),
            "success",
            None,
            snapshot.fetched_at.as_deref().unwrap(),
        )?;
        Ok(snapshot)
    });
    match result {
        Ok(snapshot) => Ok(Response {
            snapshot: Some(snapshot),
        }),
        Err(error) if error.0 == ErrorCode::Cancelled => Err(error),
        Err(error) => match previous.take() {
            Some(mut snapshot) => {
                snapshot.cached = true;
                snapshot.stale = true;
                snapshot.message = Some(format!("{} 正在显示上次获取的数据。", error.1));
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
        serde_json::from_str(include_str!("fixtures/kun-517-ratings.json")).unwrap()
    }
    fn library(
        provider: &str,
        remote: &str,
        with_ratings: bool,
    ) -> (Backend, String, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("neko-wall-{}", id()));
        let b = Backend::open(root.clone()).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                "/fixture/wall",
                "fixture",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "fixture",
            )
            .unwrap();
        let mut fields = vec![("title".into(), "fixture".into())];
        if with_ratings {
            fields.extend([
                ("source_ratings".into(), work()["ratings"].to_string()),
                ("external_refs".into(), work()["refs"].to_string()),
            ]);
        }
        b.database()
            .unwrap()
            .apply_remote_fields(
                &game,
                provider,
                remote,
                &fields,
                &[],
                "2026-10-17T00:00:00Z",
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
    fn scraped_scores_are_read_offline_and_refresh_failure_retains_original_scales() {
        let (b, game, root) = library("kun", "517", true);
        let read = get_with(&b, request(&game, false), |_, _| {
            panic!("snapshot read must be offline")
        })
        .unwrap()
        .snapshot
        .unwrap();
        assert_eq!(read.ratings, work()["ratings"].as_array().unwrap().clone());
        assert_eq!(read.fetched_at.as_deref(), Some("2026-10-17T00:00:00Z"));
        let stale = get_with(&b, request(&game, true), |_, _| {
            Err(ServiceError(ErrorCode::NetworkUnavailable, "offline"))
        })
        .unwrap()
        .snapshot
        .unwrap();
        assert!(stale.stale && stale.cached);
        assert_eq!(
            stale
                .ratings
                .iter()
                .find(|r| r["source"] == "erogamescape")
                .unwrap()["score"],
            87
        );
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn exact_site_id_requires_explicit_refresh_then_reads_its_cache_without_network() {
        let (b, game, root) = library("vndb", "v31813", false);
        assert!(get_with(&b, request(&game, false), |_, _| panic!(
            "do not silently enable Kun"
        ))
        .unwrap()
        .snapshot
        .is_none());
        let fresh = get_with(&b, request(&game, true), |scope, anchors| {
            assert_eq!(anchors.get("vndb").unwrap(), "v31813");
            assert!(scope.metadata_deadline.is_some());
            Ok(Some(work()))
        })
        .unwrap()
        .snapshot
        .unwrap();
        let cached = get_with(&b, request(&game, false), |_, _| {
            panic!("must reuse snapshot")
        })
        .unwrap()
        .snapshot
        .unwrap();
        assert_eq!(cached.ratings, fresh.ratings);
        assert!(cached.cached);
        assert!(!b
            .database()
            .unwrap()
            .list_external_sources(&game)
            .unwrap()
            .iter()
            .any(|s| s.provider == "kun"));
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn changed_binding_and_conflicting_work_never_publish_old_or_mismatched_scores() {
        let (b, game, root) = library("kun", "517", false);
        let error = get_with(&b, request(&game, true), |_, _| {
            b.database()
                .unwrap()
                .apply_remote_fields(
                    &game,
                    "kun",
                    "999",
                    &[("title".into(), "other".into())],
                    &[],
                    &now(),
                    true,
                )
                .unwrap();
            Ok(Some(work()))
        })
        .unwrap_err();
        assert_eq!(error.0, ErrorCode::Cancelled);
        assert!(get_with(&b, request(&game, true), |_, _| Ok(Some(work()))).is_err());
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
        let (b, game, root) = library("vndb", "v1", false);
        assert!(get_with(&b, request(&game, true), |_, _| Ok(Some(work()))).is_err());
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn platform_mapping_loads_community_scores_on_first_visit_without_explicit_refresh() {
        let (b, game, root) = library("hikarifield", "123", false);
        let identity = catalog_identity::Input::read(&b, &game).unwrap();
        let mut mapping = work();
        mapping["medium"] = "galgame".into();
        b.database()
            .unwrap()
            .save_metadata_cache(
                "kun",
                &format!("platform-catalog:v1:{}", identity.key()),
                Some(&serde_json::to_string(&Some(mapping)).unwrap()),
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
        assert!(!snapshot.ratings.is_empty());
        assert!(b
            .database()
            .unwrap()
            .get_game(&game)
            .unwrap()
            .metadata
            .iter()
            .all(|f| f.provider == "hikarifield"));

        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
}
