//! 月幕 Galgame public archive API. Protocol reference: https://www.ymgal.games/developer
use super::*;
use crate::domain::{
    models::{MatchResult, MetadataCandidate},
    requests::{ConfirmMetadataMatchRequest, SearchMetadataRequest},
};
use reqwest::blocking::Client;
use serde_json::Value;
use std::{sync::OnceLock, time::Duration};
const BASE: &str = "https://www.ymgal.games";
static TOKEN: OnceLock<Mutex<Option<String>>> = OnceLock::new();
fn client() -> Result<Client> {
    network::builder()
        .timeout(Duration::from_secs(15))
        .user_agent("NekoBox/0.3 (metadata)")
        .build()
        .map_err(|_| ServiceError(ErrorCode::NetworkUnavailable, "无法初始化月幕网络请求。"))
}
fn token(b: &Backend, http: &Client) -> Result<String> {
    let saved = TOKEN
        .get_or_init(|| Mutex::new(None))
        .lock()
        .map_err(|_| invalid("月幕授权服务不可用。"))?
        .clone();
    if let Some(token) = saved {
        return Ok(token);
    }
    // Public read-only application credentials published by YMGal and used by PotatoVN.
    let url = reqwest::Url::parse_with_params(
        &format!("{BASE}/oauth/token"),
        &[
            ("grant_type", "client_credentials"),
            ("client_id", "ymgal"),
            ("client_secret", "luna0327"),
            ("scope", "public"),
        ],
    )
    .map_err(|_| invalid("月幕授权地址无效。"))?;
    let response = http_retry::send_source(b, "ymgal", || {
        http.get(url.clone())
            .timeout(metadata_sources::remaining(b))
    })?;
    if !response.status().is_success() {
        return Err(ServiceError(
            ErrorCode::PermissionDenied,
            "月幕公共授权失败，请稍后重试。",
        ));
    }
    let value: Value = response
        .json()
        .map_err(|_| invalid("月幕授权响应格式无效。"))?;
    let token = text(&value, "access_token").ok_or_else(|| invalid("月幕未返回访问令牌。"))?;
    *TOKEN
        .get()
        .unwrap()
        .lock()
        .map_err(|_| invalid("月幕授权服务不可用。"))? = Some(token.clone());
    Ok(token)
}
fn get(b: &Backend, path: &str, params: &[(&str, &str)]) -> Result<Value> {
    // Hold through authentication and body parsing: YMGal asks clients to avoid concurrency.
    let _permit = super::source_requests::acquire(b, "ymgal")?;
    let http = client()?;
    let url = reqwest::Url::parse_with_params(&format!("{BASE}{path}"), params)
        .map_err(|_| invalid("月幕请求地址无效。"))?;
    for attempt in 0..2 {
        let token = token(b, &http)?;
        let response = http_retry::send_source(b, "ymgal", || {
            http.get(url.clone())
                .timeout(metadata_sources::remaining(b))
                .bearer_auth(&token)
                .header("version", "1")
                .header("Accept", "application/json;charset=utf-8")
        })?;
        if matches!(response.status().as_u16(), 401 | 403) && attempt == 0 {
            *TOKEN
                .get()
                .unwrap()
                .lock()
                .map_err(|_| invalid("月幕授权服务不可用。"))? = None;
            continue;
        }
        if !response.status().is_success() {
            return Err(ServiceError(
                if response.status().as_u16() == 429 {
                    ErrorCode::RateLimited
                } else {
                    ErrorCode::NetworkUnavailable
                },
                "月幕资料请求失败，请稍后重试。",
            ));
        }
        let value: Value = response
            .json()
            .map_err(|_| ServiceError(ErrorCode::InvalidResponse, "月幕返回资料格式无效。"))?;
        b.ensure_search_active()?;
        if value.get("success").and_then(Value::as_bool) == Some(false) {
            if value.get("code").and_then(Value::as_u64) == Some(429) {
                super::source_requests::cooldown("ymgal", Duration::from_secs(60));
                return Err(ServiceError(
                    ErrorCode::RateLimited,
                    "月幕请求过于频繁，请稍后重试。",
                ));
            }
            return Err(ServiceError(
                ErrorCode::InvalidResponse,
                "月幕未返回可用档案。",
            ));
        }
        return Ok(value.get("data").unwrap_or(&value).clone());
    }
    Err(ServiceError(
        ErrorCode::PermissionDenied,
        "月幕授权已失效。",
    ))
}
fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}
fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
pub fn trusted_image(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && matches!(
                u.host_str(),
                Some("store.ymgal.games" | "cdn.ymgal.games" | "www.ymgal.games")
            )
            && u.username().is_empty()
            && u.password().is_none()
            && u.port_or_known_default() == Some(443)
    })
}
fn candidates(data: &Value, query: &str) -> Result<Vec<MetadataCandidate>> {
    let items = data
        .get("result")
        .and_then(Value::as_array)
        .ok_or(ServiceError(
            ErrorCode::InvalidResponse,
            "月幕搜索结果结构无效。",
        ))?;
    Ok(items
        .iter()
        .filter_map(|g| {
            let id = g.get("id").or_else(|| g.get("gid"))?.as_u64()?;
            if id == 0 {
                return None;
            }
            let title = text(g, "name")?;
            let subtitle = text(g, "chineseName");
            let key = normalize(query);
            let exact = [Some(title.as_str()), subtitle.as_deref()]
                .into_iter()
                .flatten()
                .any(|t| normalize(t) == key);
            Some(MetadataCandidate {
                title_ja: Some(title.clone()),
                title_zh: subtitle.clone(),
                title_en: None,
                provider: "ymgal".into(),
                remote_id: id.to_string(),
                title,
                subtitle,
                cover_url: text(g, "mainImg").filter(|u| trusted_image(u)),
                has_chinese_description: None,
                confidence: if exact { 1.0 } else { 0.55 },
                matched_fields: vec!["title".into()],
                explanation: "月幕档案搜索结果，请确认作品。".into(),
                fetched_at: now(),
                cached: false,
            })
        })
        .take(20)
        .collect())
}
pub fn search(b: &Backend, q: &SearchMetadataRequest) -> Result<Vec<MetadataCandidate>> {
    if q.query.trim().is_empty() || q.query.chars().count() > 200 {
        return Err(invalid("资料搜索关键词需要 1～200 个字符。"));
    }
    if cfg!(test) {
        return Ok(vec![]);
    }
    search_archive(b, q.query.trim())
}
pub(super) fn search_archive(b: &Backend, query: &str) -> Result<Vec<MetadataCandidate>> {
    candidates(
        &get(
            b,
            "/open/archive/search-game",
            &[
                ("keyword", query),
                ("pageNum", "1"),
                ("pageSize", "20"),
                ("mode", "list"),
            ],
        )?,
        query,
    )
}
fn fields(data: &Value) -> Result<Vec<(String, String)>> {
    let g = data
        .get("game")
        .ok_or_else(|| invalid("月幕响应缺少游戏档案。"))?;
    let title = text(g, "name").ok_or_else(|| invalid("月幕档案缺少作品标题。"))?;
    let mut result = vec![("title".into(), title.clone()), ("title_ja".into(), title)];
    for (field, key) in [
        ("title_zh", "chineseName"),
        ("release_date", "releaseDate"),
        ("cover_url", "mainImg"),
    ] {
        if let Some(value) = text(g, key).filter(|v| key != "releaseDate" || v != "0000-00-00") {
            result.push((field.into(), value));
        }
    }
    result.extend(metadata_text::description_fields(text(g, "introduction")));
    if let Some(characters) = g
        .get("characters")
        .and_then(Value::as_array)
        .filter(|c| !c.is_empty())
    {
        let values = characters.iter().map(|c| {
            let id = c.get("cid").and_then(Value::as_u64).unwrap_or(0).to_string();
            serde_json::json!({"id": id, "name": data.get("cidMapping").and_then(|m| m.get(&id)).and_then(|m| text(m, "name")), "role": if c.get("characterPosition").and_then(Value::as_u64) == Some(1) {"主角"} else {"配角"}})
        }).collect::<Vec<_>>();
        result.push(("characters".into(), serde_json::to_string(&values).unwrap()));
    }
    if let Some(staff) = g
        .get("staff")
        .and_then(Value::as_array)
        .filter(|s| !s.is_empty())
    {
        let values = staff.iter().map(|s| {
            let id = s.get("pid").or_else(|| s.get("sid")).and_then(Value::as_u64).unwrap_or(0).to_string();
            serde_json::json!({"id": id, "name": text(s, "empName").or_else(|| data.get("pidMapping").and_then(|m| m.get(&id)).and_then(|m| text(m, "name"))), "role": text(s, "jobName")})
        }).collect::<Vec<_>>();
        result.push(("staff".into(), serde_json::to_string(&values).unwrap()));
    }
    Ok(result)
}
pub fn confirm(b: &Backend, q: &ConfirmMetadataMatchRequest) -> Result<MatchResult> {
    b.database()?.ensure_metadata_unlocked(&q.game_id)?;
    if q.provider != "ymgal"
        || q.remote_id
            .parse::<u64>()
            .ok()
            .filter(|id| *id > 0)
            .is_none()
    {
        return Err(invalid("月幕远程标识无效。"));
    }
    if cfg!(test) {
        return Err(ServiceError(
            ErrorCode::NetworkUnavailable,
            "测试环境不调用月幕网络。",
        ));
    }
    let data = get(b, "/open/archive", &[("gid", &q.remote_id)])?;
    let fields = fields(&data)?;
    let result = b.database()?.apply_remote_fields(
        &q.game_id,
        "ymgal",
        &q.remote_id,
        &fields,
        &[],
        &now(),
        false,
    )?;
    super::metadata_fetch::finish(
        b,
        result,
        || {
            let config = metadata_sources::get(b)?;
            if !config.order("developer").contains(&"ymgal".into()) {
                return Ok(());
            }
            if let Some(id) = data
                .get("game")
                .and_then(|g| g.get("developerId"))
                .and_then(Value::as_u64)
                .filter(|i| *i > 0)
            {
                let org = get(b, "/open/archive", &[("orgId", &id.to_string())])?;
                if let Some(name) = org.get("org").and_then(|o| text(o, "name")) {
                    b.database()?.apply_remote_fields(
                        &q.game_id,
                        "ymgal",
                        &q.remote_id,
                        &[("developer".into(), name)],
                        &[],
                        &now(),
                        false,
                    )?;
                }
            }
            Ok(())
        },
        |cover| {
            super::metadata_fetch::cover(
                cover,
                &q.game_id,
                "ymgal",
                &q.remote_id,
                data.get("game").and_then(|g| text(g, "mainImg")).as_deref(),
            )
        },
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn parses_archive_and_search_without_guessing_unknown_fields() {
        let data = json!({"result":[{"id":31147,"name":"原名","chineseName":"中文名","mainImg":"https://store.ymgal.games/a.jpg"}]});
        let found = candidates(&data, "中文名").unwrap();
        assert_eq!(found[0].confidence, 1.0);
        assert_eq!(found[0].remote_id, "31147");
        let data = json!({"game":{"name":"原名","chineseName":"中文名","introduction":"中文简介","releaseDate":"0000-00-00","staff":[{"pid":1,"empName":"作者","jobName":"脚本"}],"characters":[{"cid":2,"characterPosition":1}]},"cidMapping":{"2":{"name":"角色"}}});
        let fields = fields(&data).unwrap();
        assert!(fields.contains(&("title_zh".into(), "中文名".into())));
        assert!(!fields
            .iter()
            .any(|(f, _)| f == "source_tags" || f == "publisher" || f == "release_date"));
        assert!(fields
            .iter()
            .any(|(f, v)| f == "characters" && v.contains("角色")));
    }
    #[test]
    fn image_hosts_are_limited_to_official_https_storage() {
        assert!(trusted_image("https://store.ymgal.games/archive/a.webp"));
        for url in [
            "http://store.ymgal.games/a",
            "https://store.ymgal.games.evil/a",
            "https://user@store.ymgal.games/a",
            "https://127.0.0.1/a",
        ] {
            assert!(!trusted_image(url));
        }
    }
}
