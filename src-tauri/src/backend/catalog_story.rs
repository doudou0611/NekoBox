//! Supplementary story information, cached separately from scraped library fields.
use super::*;
use crate::{
    backend::supplemental_media::{self, SupplementalMediaDto, SupplementalMediaSummary},
    database::supplemental::{LinkedSupplementalSnapshot, SupplementalKind, SupplementalSnapshot},
};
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
    #[serde(default)]
    pub media: Vec<SupplementalMediaDto>,
    #[serde(default)]
    pub media_summary: SupplementalMediaSummary,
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

fn decode_snapshot(payload: Value) -> Option<Snapshot> {
    if payload.is_null() {
        return None;
    }
    if payload.get("snapshot").is_some() {
        return payload
            .get("snapshot")
            .cloned()
            .and_then(|value| serde_json::from_value(value).ok());
    }
    serde_json::from_value(payload).ok()
}

fn stable_payload(snapshot: &Snapshot) -> Result<Value> {
    let mut snapshot = snapshot.clone();
    snapshot.cached = false;
    snapshot.stale = false;
    snapshot.message = None;
    snapshot.media.clear();
    snapshot.media_summary = SupplementalMediaSummary::default();
    serde_json::to_value(snapshot).map_err(|_| invalid("Catalog 作品资料无法保存。"))
}

fn legacy_fingerprint_matches(
    fingerprint: &str,
    identity: &catalog_identity::Input,
    anchors: &BTreeMap<String, String>,
) -> bool {
    if fingerprint == identity.key() {
        return true;
    }
    let Ok(stored) = serde_json::from_str::<BTreeMap<String, String>>(fingerprint) else {
        return false;
    };
    !anchors.is_empty()
        && anchors
            .iter()
            .all(|(provider, id)| stored.get(provider) == Some(id))
}

fn linked_record<'a>(
    records: &'a [LinkedSupplementalSnapshot],
    identity: &catalog_identity::Input,
    anchors: &BTreeMap<String, String>,
) -> Option<&'a LinkedSupplementalSnapshot> {
    records
        .iter()
        .find(|record| legacy_fingerprint_matches(&record.binding_fingerprint, identity, anchors))
}

fn response_from_record(
    b: &Backend,
    record: &LinkedSupplementalSnapshot,
    stale_message: Option<String>,
) -> Result<Option<Snapshot>> {
    let Some(mut snapshot) = decode_snapshot(record.snapshot.payload.clone()) else {
        return Ok(None);
    };
    let slots = supplemental_media::story_slots(&record.snapshot.payload);
    let projection = supplemental_media::snapshot_media(b, &record.snapshot, &slots)?;
    snapshot.media = projection.media;
    snapshot.media_summary = projection.summary;
    snapshot.cached = true;
    snapshot.stale = stale_message.is_some();
    snapshot.message = stale_message;
    Ok(Some(snapshot))
}

fn legacy_cache_key(
    identity: &catalog_identity::Input,
    bindings: &BTreeMap<String, String>,
) -> String {
    let anchors = serde_json::to_string(bindings).unwrap_or_else(|_| "{}".into());
    if identity.is_platform() {
        format!("catalog-story:v2:{}:{anchors}", identity.key())
    } else {
        format!("catalog-story:v1:{anchors}")
    }
}

fn import_legacy(
    b: &Backend,
    game_id: &str,
    identity: &catalog_identity::Input,
    bindings: &BTreeMap<String, String>,
) -> Result<Option<LinkedSupplementalSnapshot>> {
    let key = legacy_cache_key(identity, bindings);
    let Some((raw, fetched_at)) = b.database()?.metadata_cache_response("kun", &key)? else {
        return Ok(None);
    };
    let Some(mut snapshot) = serde_json::from_str::<Option<Snapshot>>(&raw)
        .ok()
        .flatten()
    else {
        return Ok(None);
    };
    if !kun_ratings::matches_work(&snapshot.remote_id, &snapshot.refs, bindings) {
        return Ok(None);
    }
    snapshot.cached = false;
    snapshot.stale = false;
    snapshot.message = None;
    let record = SupplementalSnapshot {
        provider: "kun".into(),
        subject_type: "work".into(),
        subject_id: snapshot.remote_id.clone(),
        kind: SupplementalKind::Story,
        variant: String::new(),
        payload: stable_payload(&snapshot)?,
        result_state: "found".into(),
        fetched_at,
        next_cursor: None,
    };
    b.database()?.save_supplemental_snapshot(
        &record,
        Some(game_id),
        Some("story"),
        Some(&identity.key()),
    )?;
    Ok(Some(LinkedSupplementalSnapshot {
        snapshot: record,
        binding_fingerprint: identity.key(),
    }))
}

fn get_with(
    b: &Backend,
    request: Request,
    fetch: impl FnOnce(&Backend, &BTreeMap<String, String>) -> Result<Option<Value>>,
) -> Result<Response> {
    let identity = catalog_identity::Input::read(b, &request.game_id)?;
    let anchors = kun_ratings::anchors(b, &request.game_id)?;
    let linked = b.database()?.linked_supplemental_snapshots(
        &request.game_id,
        "kun",
        SupplementalKind::Story,
        "",
    )?;
    let previous = match linked_record(&linked, &identity, &anchors).cloned() {
        Some(record) => Some(record),
        None => import_legacy(b, &request.game_id, &identity, &anchors)?,
    };
    if !request.refresh {
        if let Some(record) = previous.as_ref() {
            return Ok(Response {
                snapshot: response_from_record(b, record, None)?,
            });
        }
    }
    let bindings = match identity.resolve(b, &request.game_id, request.refresh) {
        Ok(bindings) => bindings,
        Err(error) => {
            return match previous.as_ref() {
                Some(record) => Ok(Response {
                    snapshot: response_from_record(
                        b,
                        record,
                        Some(format!("{} 正在显示上次获取的资料。", error.1)),
                    )?,
                }),
                None => Err(error),
            };
        }
    };
    if bindings.is_empty() {
        return Ok(Response { snapshot: None });
    }
    if !request.refresh {
        if let Some(record) = import_legacy(b, &request.game_id, &identity, &bindings)? {
            return Ok(Response {
                snapshot: response_from_record(b, &record, None)?,
            });
        }
        let linked = b.database()?.linked_supplemental_snapshots(
            &request.game_id,
            "kun",
            SupplementalKind::Story,
            "",
        )?;
        if let Some(record) = linked_record(&linked, &identity, &bindings) {
            return Ok(Response {
                snapshot: response_from_record(b, record, None)?,
            });
        }
    }
    if !request.refresh {
        if let Some(record) = previous.as_ref() {
            return Ok(Response {
                snapshot: response_from_record(b, record, None)?,
            });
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
                    media: Vec::new(),
                    media_summary: SupplementalMediaSummary::default(),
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
        let (record, slots) = match snapshot.as_ref() {
            Some(snapshot) => {
                let payload = stable_payload(snapshot)?;
                let record = SupplementalSnapshot {
                    provider: "kun".into(),
                    subject_type: "work".into(),
                    subject_id: snapshot.remote_id.clone(),
                    kind: SupplementalKind::Story,
                    variant: String::new(),
                    payload,
                    result_state: "found".into(),
                    fetched_at: snapshot.fetched_at.clone(),
                    next_cursor: None,
                };
                let slots = supplemental_media::story_slots(&record.payload);
                (record, slots)
            }
            None => {
                let subject_id = bindings.get("kun").cloned().unwrap_or_else(|| {
                    format!(
                        "bindings:{}",
                        serde_json::to_string(&bindings).unwrap_or_default()
                    )
                });
                (
                    SupplementalSnapshot {
                        provider: "kun".into(),
                        subject_type: "work".into(),
                        subject_id,
                        kind: SupplementalKind::Story,
                        variant: String::new(),
                        payload: serde_json::json!({"snapshot": null}),
                        result_state: "not_found".into(),
                        fetched_at: now(),
                        next_cursor: None,
                    },
                    Vec::new(),
                )
            }
        };
        let media = supplemental_media::prepare_media(b, &record, &slots)?;
        if catalog_identity::Input::read(b, &request.game_id)? != identity {
            return Err(ServiceError(
                ErrorCode::Cancelled,
                "作品绑定已变化，未采用下载中的资料。",
            ));
        }
        b.database()?.save_supplemental_snapshot_with_media(
            &record,
            Some(&request.game_id),
            Some("story"),
            Some(&identity.key()),
            &media,
        )?;
        match snapshot {
            Some(mut snapshot) => {
                let projection = supplemental_media::snapshot_media(b, &record, &slots)?;
                snapshot.media = projection.media;
                snapshot.media_summary = projection.summary;
                Ok(Some(snapshot))
            }
            None => Ok(None),
        }
    });
    match result {
        Ok(snapshot) => Ok(Response { snapshot }),
        Err(error) if error.0 == ErrorCode::Cancelled => Err(error),
        Err(error) => match previous.as_ref() {
            Some(record) => Ok(Response {
                snapshot: response_from_record(
                    b,
                    record,
                    Some(format!("{} 正在显示上次获取的资料。", error.1)),
                )?,
            }),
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
        b.database()
            .unwrap()
            .save_metadata_cache(
                "kun",
                &format!("platform-catalog:v1:{}", identity.key()),
                Some("null"),
                "success",
                None,
                "2020-01-01T00:00:00Z",
            )
            .unwrap();
        let local = get_with(&b, request(&game, false), |_, _| {
            panic!("a linked snapshot must win before identity resolution")
        })
        .unwrap()
        .snapshot
        .unwrap();
        assert!(local.cached);
        assert_eq!(local.characters.len(), 35);

        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
}
