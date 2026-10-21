//! Read-only public reviews and full character sheets, with offline snapshots.
use super::*;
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
    let anchors = identity.resolve(b, &q.game_id, q.refresh)?;
    if anchors.is_empty() {
        return Ok(ReviewsResponse { snapshot: None });
    }
    let key = if identity.is_platform() {
        format!(
            "public-reviews:v2:{}:{}:{}",
            identity.key(),
            serde_json::to_string(&anchors).unwrap(),
            q.cursor
        )
    } else {
        format!(
            "public-reviews:v1:{}:{}",
            serde_json::to_string(&anchors).unwrap(),
            q.cursor
        )
    };
    let cached = b
        .database()?
        .metadata_cache_response("kun", &key)?
        .and_then(|(raw, _)| serde_json::from_str::<ReviewsSnapshot>(&raw).ok());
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
            remote_id,
            items,
            next_cursor: cursor,
            fetched_at: now(),
            stale: false,
            message: None,
        };
        b.database()?.save_metadata_cache(
            "kun",
            &key,
            Some(&serde_json::to_string(&snapshot).unwrap()),
            "success",
            None,
            &snapshot.fetched_at,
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
}
pub fn character(b: &Backend, q: CharacterRequest) -> Result<CharacterResponse> {
    let bindings = catalog_identity::Input::read(b, &q.game_id)?;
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
    let key = format!("character-sheet:v1:{}", q.character_id);
    let cached = b
        .database()?
        .metadata_cache_response("kun", &key)?
        .and_then(|(raw, _)| serde_json::from_str::<CharacterResponse>(&raw).ok());
    if !q.refresh {
        if let Some(c) = cached.clone() {
            return Ok(c);
        }
    }
    let scope = metadata_sources::source_scope(b, "kun")?;
    let result = kun::catalog_character(&scope, &q.character_id);
    if catalog_identity::Input::read(b, &q.game_id)? != bindings {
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
            };
            b.database()?.save_metadata_cache(
                "kun",
                &key,
                Some(&serde_json::to_string(&response).unwrap()),
                "success",
                None,
                &now(),
            )?;
            Ok(response)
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
