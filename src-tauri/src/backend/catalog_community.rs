//! Read-only public reviews and full character sheets, with offline snapshots.
use super::*;
use crate::{
    backend::supplemental_media::{self, SupplementalMediaDto, SupplementalMediaSummary},
    database::supplemental::{LinkedSupplementalSnapshot, SupplementalKind, SupplementalSnapshot},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[derive(Deserialize)]
pub struct ReviewsRequest {
    pub game_id: String,
    #[serde(default)]
    pub cursor: String,
    #[serde(default)]
    pub refresh: bool,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct ReviewsSnapshot {
    pub remote_id: String,
    pub items: Vec<Value>,
    pub next_cursor: Option<String>,
    pub fetched_at: String,
    pub stale: bool,
    pub message: Option<String>,
}
#[derive(Serialize)]
pub struct ReviewsResponse {
    pub snapshot: Option<ReviewsSnapshot>,
}
pub fn reviews(b: &Backend, q: ReviewsRequest) -> Result<ReviewsResponse> {
    reviews_with(b, q, |scope, anchors, cursor| {
        if let Some(id) = anchors.get("kun") {
            return Ok((id.clone(), kun::public_reviews(scope, id, cursor)?));
        }
        let work = kun::catalog_work(scope, anchors, "refs")?.ok_or(ServiceError(
            ErrorCode::NotFound,
            "未找到对应的鲲 Galgame 作品。",
        ))?;
        let id = work["id"].as_str().ok_or(invalid("作品标识无效。"))?;
        Ok((id.to_owned(), kun::public_reviews(scope, id, cursor)?))
    })
}

fn review_fingerprint_matches(
    record: &LinkedSupplementalSnapshot,
    identity: &catalog_identity::Input,
    anchors: &std::collections::BTreeMap<String, String>,
) -> bool {
    if record.binding_fingerprint == identity.key() {
        return true;
    }
    let Ok(snapshot) = serde_json::from_value::<ReviewsSnapshot>(record.snapshot.payload.clone())
    else {
        return false;
    };
    anchors
        .get("kun")
        .is_none_or(|bound| bound == &snapshot.remote_id)
}

fn review_record(
    records: &[LinkedSupplementalSnapshot],
    identity: &catalog_identity::Input,
    anchors: &std::collections::BTreeMap<String, String>,
) -> Option<LinkedSupplementalSnapshot> {
    records
        .iter()
        .find(|record| review_fingerprint_matches(record, identity, anchors))
        .cloned()
}

fn review_legacy_key(
    identity: &catalog_identity::Input,
    anchors: &std::collections::BTreeMap<String, String>,
    cursor: &str,
) -> String {
    let anchors = serde_json::to_string(anchors).unwrap_or_else(|_| "{}".into());
    if identity.is_platform() {
        format!("public-reviews:v2:{}:{anchors}:{cursor}", identity.key())
    } else {
        format!("public-reviews:v1:{anchors}:{cursor}")
    }
}

fn import_legacy_reviews(
    b: &Backend,
    q: &ReviewsRequest,
    identity: &catalog_identity::Input,
    anchors: &std::collections::BTreeMap<String, String>,
) -> Result<Option<ReviewsSnapshot>> {
    let key = review_legacy_key(identity, anchors, &q.cursor);
    let Some((raw, fetched_at)) = b.database()?.metadata_cache_response("kun", &key)? else {
        return Ok(None);
    };
    let Some(snapshot) = serde_json::from_str::<ReviewsSnapshot>(&raw).ok() else {
        return Ok(None);
    };
    if anchors
        .get("kun")
        .is_some_and(|bound| bound != &snapshot.remote_id)
    {
        return Ok(None);
    }
    let record = SupplementalSnapshot {
        provider: "kun".into(),
        subject_type: "work".into(),
        subject_id: snapshot.remote_id.clone(),
        kind: SupplementalKind::PublicReviews,
        variant: q.cursor.clone(),
        payload: serde_json::to_value(&snapshot).map_err(|_| invalid("社区评论快照无法保存。"))?,
        result_state: "found".into(),
        fetched_at,
        next_cursor: snapshot.next_cursor.clone(),
    };
    b.database()?.save_supplemental_snapshot(
        &record,
        Some(&q.game_id),
        Some("public_reviews"),
        Some(&identity.key()),
    )?;
    Ok(Some(snapshot))
}

fn reviews_with(
    b: &Backend,
    q: ReviewsRequest,
    fetch: impl FnOnce(
        &Backend,
        &std::collections::BTreeMap<String, String>,
        &str,
    ) -> Result<(String, Value)>,
) -> Result<ReviewsResponse> {
    if !q.cursor.is_empty()
        && (!q.cursor.starts_with("cur_")
            || q.cursor.len() > 512
            || !q.cursor.bytes().all(|c| c.is_ascii_graphic()))
    {
        return Err(invalid("评论分页标识无效。"));
    }
    let identity = catalog_identity::Input::read(b, &q.game_id)?;
    let current_anchors = kun_ratings::anchors(b, &q.game_id)?;
    let linked = b.database()?.linked_supplemental_snapshots(
        &q.game_id,
        "kun",
        SupplementalKind::PublicReviews,
        &q.cursor,
    )?;
    let mut cached = review_record(&linked, &identity, &current_anchors)
        .and_then(|record| serde_json::from_value::<ReviewsSnapshot>(record.snapshot.payload).ok());
    if cached.is_none() {
        cached = import_legacy_reviews(b, &q, &identity, &current_anchors)?;
    }
    if !q.refresh {
        if let Some(snapshot) = cached.clone() {
            return Ok(ReviewsResponse {
                snapshot: Some(snapshot),
            });
        }
    }
    let anchors = match identity.resolve(b, &q.game_id, q.refresh) {
        Ok(anchors) => anchors,
        Err(error) => {
            return match cached {
                Some(mut snapshot) => {
                    snapshot.stale = true;
                    snapshot.message = Some(format!("{} 正在显示本地短评快照。", error.1));
                    Ok(ReviewsResponse {
                        snapshot: Some(snapshot),
                    })
                }
                None => Err(error),
            };
        }
    };
    if anchors.is_empty() {
        return Ok(ReviewsResponse { snapshot: None });
    }
    if !q.refresh && cached.is_none() {
        let linked = b.database()?.linked_supplemental_snapshots(
            &q.game_id,
            "kun",
            SupplementalKind::PublicReviews,
            &q.cursor,
        )?;
        cached = review_record(&linked, &identity, &anchors).and_then(|record| {
            serde_json::from_value::<ReviewsSnapshot>(record.snapshot.payload).ok()
        });
    }
    if !q.refresh && cached.is_none() {
        cached = import_legacy_reviews(b, &q, &identity, &anchors)?;
    }
    if !q.refresh {
        if let Some(snapshot) = cached.clone() {
            return Ok(ReviewsResponse {
                snapshot: Some(snapshot),
            });
        }
    }
    let scope = metadata_sources::source_scope(b, "kun")?;
    let result = fetch(&scope, &anchors, &q.cursor);
    if catalog_identity::Input::read(b, &q.game_id)? != identity {
        return Err(ServiceError(
            ErrorCode::Cancelled,
            "作品绑定已变化，请重新加载评论。",
        ));
    }
    let result = result.and_then(|(remote_id, value)| {
        if anchors.get("kun").is_some_and(|bound| bound != &remote_id) {
            return Err(invalid("评论作品标识与来源绑定不一致。"));
        }
        if value["object"] != "list" {
            return Err(invalid("社区评论列表格式无效。"));
        }
        let items = value["items"]
            .as_array()
            .ok_or(invalid("社区评论格式无效。"))?
            .clone();
        if items.len() > 100
            || items.iter().any(|r| {
                r["object"] != "rating" || r["work_id"].as_str() != Some(remote_id.as_str())
            })
        {
            return Err(invalid("社区评论与当前作品不一致。"));
        }
        let cursor = value["next_cursor"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if cursor
            .as_ref()
            .is_some_and(|c| !c.starts_with("cur_") || c.len() > 512)
        {
            return Err(invalid("社区评论分页格式无效。"));
        }
        let snapshot = ReviewsSnapshot {
            remote_id: remote_id.clone(),
            items,
            next_cursor: cursor,
            fetched_at: now(),
            stale: false,
            message: None,
        };
        let payload =
            serde_json::to_value(&snapshot).map_err(|_| invalid("社区评论快照无法保存。"))?;
        let record = SupplementalSnapshot {
            provider: "kun".into(),
            subject_type: "work".into(),
            subject_id: remote_id.clone(),
            kind: SupplementalKind::PublicReviews,
            variant: q.cursor.clone(),
            payload,
            result_state: "found".into(),
            fetched_at: snapshot.fetched_at.clone(),
            next_cursor: snapshot.next_cursor.clone(),
        };
        b.database()?.save_supplemental_snapshot(
            &record,
            Some(&q.game_id),
            Some("public_reviews"),
            Some(&identity.key()),
        )?;
        Ok(snapshot)
    });
    match result {
        Ok(snapshot) => Ok(ReviewsResponse {
            snapshot: Some(snapshot),
        }),
        Err(e) if e.0 == ErrorCode::Cancelled => Err(e),
        Err(e) => {
            if let Some(mut snapshot) = cached {
                snapshot.stale = true;
                snapshot.message = Some(format!("{} 正在显示本地短评快照。", e.1));
                Ok(ReviewsResponse {
                    snapshot: Some(snapshot),
                })
            } else {
                Err(e)
            }
        }
    }
}
#[derive(Deserialize)]
pub struct CharacterRequest {
    pub game_id: String,
    pub character_id: String,
    #[serde(default)]
    pub refresh: bool,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct CharacterResponse {
    pub character: Value,
    pub stale: bool,
    pub message: Option<String>,
    #[serde(default)]
    pub media: Vec<SupplementalMediaDto>,
    #[serde(default)]
    pub media_summary: SupplementalMediaSummary,
}

fn character_fingerprint(identity: &catalog_identity::Input, character_id: &str) -> String {
    format!("{}:{character_id}", identity.key())
}

fn character_record_matches(
    record: &LinkedSupplementalSnapshot,
    identity: &catalog_identity::Input,
    story_remote_id: &str,
    character_id: &str,
) -> bool {
    record.snapshot.subject_id == character_id
        && (record.binding_fingerprint == character_fingerprint(identity, character_id)
            || record.binding_fingerprint
                == serde_json::to_string(story_remote_id).unwrap_or_default()
            || record.binding_fingerprint == story_remote_id)
}

fn project_character(
    b: &Backend,
    record: &SupplementalSnapshot,
    stale_message: Option<String>,
) -> Result<CharacterResponse> {
    let mut response = serde_json::from_value::<CharacterResponse>(record.payload.clone())
        .map_err(|_| invalid("人物资料快照格式无效。"))?;
    let slots = supplemental_media::character_slots(&record.payload);
    let projection = supplemental_media::snapshot_media(b, record, &slots)?;
    response.media = projection.media;
    response.media_summary = projection.summary;
    response.stale = stale_message.is_some();
    response.message = stale_message;
    Ok(response)
}

fn stable_character_payload(response: &CharacterResponse) -> Result<Value> {
    let mut response = response.clone();
    response.stale = false;
    response.message = None;
    response.media.clear();
    response.media_summary = SupplementalMediaSummary::default();
    serde_json::to_value(response).map_err(|_| invalid("人物资料无法保存。"))
}

fn import_legacy_character(
    b: &Backend,
    q: &CharacterRequest,
    identity: &catalog_identity::Input,
) -> Result<Option<CharacterResponse>> {
    let key = format!("character-sheet:v1:{}", q.character_id);
    let Some((raw, fetched_at)) = b.database()?.metadata_cache_response("kun", &key)? else {
        return Ok(None);
    };
    let Ok(response) = serde_json::from_str::<CharacterResponse>(&raw) else {
        return Ok(None);
    };
    if response.character["id"].as_str() != Some(q.character_id.as_str()) {
        return Ok(None);
    }
    let record = SupplementalSnapshot {
        provider: "kun".into(),
        subject_type: "character".into(),
        subject_id: q.character_id.clone(),
        kind: SupplementalKind::CharacterDetail,
        variant: String::new(),
        payload: stable_character_payload(&response)?,
        result_state: "found".into(),
        fetched_at,
        next_cursor: None,
    };
    b.database()?.save_supplemental_snapshot(
        &record,
        Some(&q.game_id),
        Some(&format!("character_detail:{}", q.character_id)),
        Some(&character_fingerprint(identity, &q.character_id)),
    )?;
    project_character(b, &record, None).map(Some)
}

pub fn character(b: &Backend, q: CharacterRequest) -> Result<CharacterResponse> {
    let identity = catalog_identity::Input::read(b, &q.game_id)?;
    let story = catalog_story::get(
        b,
        catalog_story::Request {
            game_id: q.game_id.clone(),
            refresh: false,
        },
    )?
    .snapshot
    .ok_or(invalid("请先读取作品人物列表。"))?;
    if !story
        .characters
        .iter()
        .any(|c| c["id"].as_str() == Some(q.character_id.as_str()))
    {
        return Err(invalid("该人物不属于当前作品。"));
    }
    let linked = b.database()?.linked_supplemental_snapshots(
        &q.game_id,
        "kun",
        SupplementalKind::CharacterDetail,
        "",
    )?;
    let cached = linked
        .iter()
        .find(|record| {
            character_record_matches(record, &identity, &story.remote_id, &q.character_id)
        })
        .cloned();
    let cached = match cached {
        Some(record) => Some(project_character(b, &record.snapshot, None)?),
        None => import_legacy_character(b, &q, &identity)?,
    };
    if !q.refresh {
        if let Some(c) = cached.clone() {
            return Ok(c);
        }
    }
    let scope = metadata_sources::source_scope(b, "kun")?;
    let result = kun::catalog_character(&scope, &q.character_id);
    if catalog_identity::Input::read(b, &q.game_id)? != identity {
        return Err(ServiceError(
            ErrorCode::Cancelled,
            "作品绑定已变化，请重新加载人物资料。",
        ));
    }
    match result {
        Ok(value) => {
            if value["object"] != "character"
                || value["id"].as_str() != Some(q.character_id.as_str())
            {
                return Err(invalid("人物资料标识不一致。"));
            }
            let response = CharacterResponse {
                character: value,
                stale: false,
                message: None,
                media: Vec::new(),
                media_summary: SupplementalMediaSummary::default(),
            };
            let record = SupplementalSnapshot {
                provider: "kun".into(),
                subject_type: "character".into(),
                subject_id: q.character_id.clone(),
                kind: SupplementalKind::CharacterDetail,
                variant: String::new(),
                payload: stable_character_payload(&response)?,
                result_state: "found".into(),
                fetched_at: now(),
                next_cursor: None,
            };
            let slots = supplemental_media::character_slots(&record.payload);
            let media = supplemental_media::prepare_media(b, &record, &slots)?;
            if catalog_identity::Input::read(b, &q.game_id)? != identity {
                return Err(ServiceError(
                    ErrorCode::Cancelled,
                    "作品绑定已变化，未采用下载中的资料。",
                ));
            }
            b.database()?.save_supplemental_snapshot_with_media(
                &record,
                Some(&q.game_id),
                Some(&format!("character_detail:{}", q.character_id)),
                Some(&character_fingerprint(&identity, &q.character_id)),
                &media,
            )?;
            project_character(b, &record, None)
        }
        Err(e) => {
            if let Some(mut c) = cached {
                c.stale = true;
                c.message = Some(format!("{} 正在显示本地人物资料。", e.1));
                Ok(c)
            } else {
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn library() -> (Backend, String, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("neko-community-{}", id()));
        let b = Backend::open(root.clone()).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                "/fixture/community",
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
                "kun",
                "517",
                &[("title".into(), "fixture".into())],
                &[],
                &now(),
                true,
            )
            .unwrap();
        (b, game, root)
    }
    fn request(game: &str, refresh: bool) -> ReviewsRequest {
        ReviewsRequest {
            game_id: game.into(),
            cursor: String::new(),
            refresh,
        }
    }
    fn page(work: &str) -> Value {
        serde_json::json!({"object":"list","items":[{"object":"rating","id":"1","work_id":work,"user_id":"2","overall":9,"short_summary":"fixture"}],"next_cursor":"cur_next"})
    }
    #[test]
    fn reviews_are_offline_snapshots_with_cursor_and_stale_fallback() {
        let (b, game, root) = library();
        let fresh = reviews_with(&b, request(&game, false), |_, anchors, cursor| {
            assert_eq!(anchors["kun"], "517");
            assert!(cursor.is_empty());
            Ok(("517".into(), page("517")))
        })
        .unwrap()
        .snapshot
        .unwrap();
        assert_eq!(fresh.next_cursor.as_deref(), Some("cur_next"));
        let cached = reviews_with(&b, request(&game, false), |_, _, _| {
            panic!("cached reads must not fetch")
        })
        .unwrap()
        .snapshot
        .unwrap();
        assert_eq!(cached.items, fresh.items);
        let stale = reviews_with(&b, request(&game, true), |_, _, _| {
            Err(ServiceError(ErrorCode::NetworkUnavailable, "offline"))
        })
        .unwrap()
        .snapshot
        .unwrap();
        assert!(stale.stale);
        assert_eq!(stale.items, fresh.items);
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_cross_work_reviews_and_invalid_cursor_without_caching() {
        let (b, game, root) = library();
        assert!(reviews_with(&b, request(&game, false), |_, _, _| Ok((
            "517".into(),
            page("999")
        )))
        .is_err());
        assert!(reviews_with(&b, request(&game, false), |_, _, _| Ok((
            "999".into(),
            page("999")
        )))
        .is_err());
        let mut q = request(&game, false);
        q.cursor = "bad-cursor".into();
        assert!(reviews_with(&b, q, |_, _, _| panic!("invalid cursor must not fetch")).is_err());
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn discards_late_reviews_after_binding_changes() {
        let (b, game, root) = library();
        let result = reviews_with(&b, request(&game, true), |_, _, _| {
            b.database()
                .unwrap()
                .apply_remote_fields(
                    &game,
                    "kun",
                    "999",
                    &[("title".into(), "new".into())],
                    &[],
                    &now(),
                    true,
                )
                .unwrap();
            Ok(("517".into(), page("517")))
        });
        assert!(matches!(result, Err(ServiceError(ErrorCode::Cancelled, _))));
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn platform_only_game_uses_resolved_catalog_id_for_public_reviews() {
        let root = std::env::temp_dir().join(format!("neko-platform-reviews-{}", id()));
        let b = Backend::open(root.clone()).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                "/fixture/platform-reviews",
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
                &[("title".into(), "官方名称".into())],
                &[],
                &now(),
                true,
            )
            .unwrap();
        let identity = catalog_identity::Input::read(&b, &game).unwrap();
        let work = serde_json::json!({"object":"work","id":"517","medium":"galgame","refs":[]});
        b.database()
            .unwrap()
            .save_metadata_cache(
                "kun",
                &format!("platform-catalog:v1:{}", identity.key()),
                Some(&serde_json::to_string(&Some(work)).unwrap()),
                "success",
                None,
                &now(),
            )
            .unwrap();
        let snapshot = reviews_with(&b, request(&game, false), |_, anchors, _| {
            assert_eq!(anchors["kun"], "517");
            Ok(("517".into(), page("517")))
        })
        .unwrap()
        .snapshot
        .unwrap();
        assert_eq!(snapshot.items[0]["work_id"], "517");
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
