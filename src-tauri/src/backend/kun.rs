//! 鲲 Galgame / NextMoe public catalog v2. No bundled application credentials.
use super::*;
use crate::domain::{
    models::{MatchResult, MetadataCandidate},
    requests::{ConfirmMetadataMatchRequest, SearchMetadataRequest},
};
use serde_json::{json, Value};
use std::{
    cmp::Reverse,
    sync::OnceLock,
    time::{Duration, Instant},
};

const BASE: &str = "https://api.nextmoe.dev/v2/catalog";
const DETAIL_BLOCKS: &str = "titles,refs,intros,covers,companies,ratings,tags,credits,playtimes";
static NEXT_REQUEST: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}
fn array<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 20
        && id.bytes().all(|c| c.is_ascii_digit())
        && id.bytes().any(|c| c != b'0')
}
fn normalized(s: &str) -> String {
    s.chars()
        .map(|c| {
            if ('\u{ff01}'..='\u{ff5e}').contains(&c) {
                char::from_u32(c as u32 - 0xfee0).unwrap_or(c)
            } else {
                c
            }
        })
        .filter(|c| c.is_alphanumeric() || *c == '+')
        .flat_map(char::to_lowercase)
        .collect()
}
fn localized(v: &Value, language: &str) -> Option<String> {
    let map = v.get("localized")?.as_object()?;
    let mut names = map
        .iter()
        .filter(|(lang, _)| lang.split('-').next() == Some(language))
        .collect::<Vec<_>>();
    names.sort_by_key(|(lang, value)| {
        (
            value
                .get("is_machine")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            match lang.as_str() {
                "zh-Hans" => 0,
                "zh" => 1,
                "zh-Hant" => 2,
                _ => 3,
            },
        )
    });
    names.into_iter().find_map(|(_, name)| text(name, "value"))
}
fn names(work: &Value) -> Vec<(String, String)> {
    let mut result = Vec::new();
    for key in ["display_name", "latin"] {
        if let Some(name) = text(work, key) {
            result.push((name, String::new()));
        }
    }
    if let Some(localized) = work.get("localized").and_then(Value::as_object) {
        for (language, name) in localized {
            if let Some(name) = text(name, "value") {
                result.push((name, language.clone()));
            }
        }
    }
    for title in array(work, "titles") {
        if let Some(name) = text(title, "title") {
            result.push((name, text(title, "lang").unwrap_or_default()));
        }
        if let Some(name) = text(title, "latin") {
            result.push((name, String::new()));
        }
    }
    result.sort();
    result.dedup();
    result
}

pub fn trusted_image(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str() == Some("image.kungal.iloveren.link")
            && u.username().is_empty()
            && u.password().is_none()
            && u.port_or_known_default() == Some(443)
    })
}
/// Never turn package backs or intentionally blurred stand-ins into a cover.
fn cover(work: &Value) -> Option<String> {
    let mut images = array(work, "covers").iter().collect::<Vec<_>>();
    if let Some(default) = work.get("cover").filter(|v| v.is_object()) {
        images.push(default);
    }
    images.retain(|v| {
        text(v, "url").is_some_and(|u| trusted_image(&u))
            && text(v, "cover_kind").as_deref() != Some("pkgback")
            && text(v, "origin").as_deref() != Some("censored")
    });
    images.sort_by_key(|v| {
        let w = v.get("width").and_then(Value::as_u64).unwrap_or(0);
        let h = v.get("height").and_then(Value::as_u64).unwrap_or(0);
        let adequate = w >= 300 && h >= 400;
        let portrait = w > 0 && h > 0 && w <= h;
        let ratio_error = if w > 0 && h > 0 {
            ((w as f64 / h as f64 - 0.75).abs() * 1000.0) as u64
        } else {
            u64::MAX
        };
        (
            !adequate,
            !portrait,
            Reverse(w.saturating_mul(h)),
            ratio_error,
        )
    });
    images.first().and_then(|v| text(v, "url"))
}

fn wait_turn(b: &Backend, interval: Duration) -> Result<()> {
    loop {
        b.ensure_search_active()?;
        let mut next = NEXT_REQUEST
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| invalid("鲲 Galgame 请求队列不可用。"))?;
        let remaining = next
            .map(|at| at.saturating_duration_since(Instant::now()))
            .unwrap_or_default();
        if remaining.is_zero() {
            *next = Some(Instant::now() + interval);
            return Ok(());
        }
        drop(next);
        std::thread::sleep(remaining.min(Duration::from_millis(100)));
    }
}
fn get(b: &Backend, path: &str, params: &[(&str, &str)]) -> Result<Value> {
    request(b, BASE, path, params)
}
pub(crate) fn catalog_character(b: &Backend, id: &str) -> Result<Value> {
    if !valid_id(id) {
        return Err(invalid("人物标识无效。"));
    }
    get(
        b,
        &format!("/characters/{id}"),
        &[
            ("view", "full"),
            ("include", "image,figure,traits,aliases,intros,refs"),
            ("spoiler", "none"),
        ],
    )
}
pub(crate) fn public_reviews(b: &Backend, work: &str, cursor: &str) -> Result<Value> {
    let mut params = vec![("work_id", work), ("limit", "12")];
    if !cursor.is_empty() {
        params.push(("cursor", cursor));
    }
    request(b, "https://api.nextmoe.dev/v2", "/ratings", &params).map_err(|e| {
        if e.0 == ErrorCode::PermissionDenied {
            ServiceError(e.0, "请先登录 NextMoe 账户，以读取社区公开短评。")
        } else {
            e
        }
    })
}
fn request(b: &Backend, base: &str, path: &str, params: &[(&str, &str)]) -> Result<Value> {
    let _permit = super::source_requests::acquire(b, "kun")?;
    let user_token = nextmoe_account::token(b)?;
    let access_key = if user_token.is_none() {
        nextmoe_access::key()?
    } else {
        None
    };
    let http = network::builder()
        .user_agent(concat!(
            "NekoBox/",
            env!("CARGO_PKG_VERSION"),
            " (Kun Galgame metadata)"
        ))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| {
            ServiceError(
                ErrorCode::NetworkUnavailable,
                "无法初始化鲲 Galgame 网络请求。",
            )
        })?;
    let mut params = params.to_vec();
    params.push(("nsfw", "true"));
    let url = reqwest::Url::parse_with_params(&format!("{base}{path}"), params)
        .map_err(|_| invalid("鲲 Galgame 请求地址无效。"))?;
    // Rate limiting and waits share the source deadline and search cancellation.
    let mut attempt = 0;
    let response = loop {
        let interval = Duration::from_millis(if user_token.is_some() {
            650
        } else if access_key.is_some() {
            1100
        } else {
            2100
        });
        wait_turn(b, interval)?;
        super::source_requests::pace(b, "kun")?;
        let request = http
            .get(url.clone())
            .timeout(metadata_sources::remaining(b));
        let request = if let Some(token) = &user_token {
            request.bearer_auth(token)
        } else {
            nextmoe_access::authorize(request, access_key.as_deref())?
        };
        let response = request.send();
        attempt += 1;
        match response {
            Ok(response) if response.status().is_server_error() && attempt < 3 => continue,
            Err(_) if attempt < 3 => continue,
            Ok(response) => break response,
            Err(_) => {
                return Err(ServiceError(
                    ErrorCode::NetworkUnavailable,
                    "鲲 Galgame 请求超时或网络不可用。",
                ))
            }
        }
    };
    super::source_requests::observe("kun", &response);
    b.ensure_search_active()?;
    let status = response.status().as_u16();
    if status == 429 {
        let seconds = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(60)
            .min(86400);
        let mut next = NEXT_REQUEST
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| invalid("鲲 Galgame 请求队列不可用。"))?;
        let until = Instant::now() + Duration::from_secs(seconds);
        *next = Some(next.map_or(until, |at| at.max(until)));
    }
    let value = response
        .json::<Value>()
        .map_err(|_| ServiceError(ErrorCode::InvalidResponse, "鲲 Galgame 返回资料格式无效。"))?;
    b.ensure_search_active()?;
    match status {
        200 => Ok(value),
        429 => Err(ServiceError(
            ErrorCode::RateLimited,
            if text(&value, "code").as_deref() == Some("QUOTA_EXCEEDED") {
                "NextMoe 今日请求额度已用完，请明日再试。"
            } else {
                "鲲 Galgame 请求过于频繁，请稍后再试。"
            },
        )),
        401 | 403 => Err(ServiceError(
            ErrorCode::PermissionDenied,
            "NextMoe 授权无效或缺少 catalog:read 权限，请检查密钥配置。",
        )),
        404 => Err(ServiceError(
            ErrorCode::NotFound,
            "鲲 Galgame 条目不存在或已合并，请重新搜索。",
        )),
        _ => Err(ServiceError(
            ErrorCode::NetworkUnavailable,
            "鲲 Galgame 资料服务暂不可用，请稍后重试。",
        )),
    }
}
fn candidates(
    data: &Value,
    query: &str,
    cached: bool,
    fetched_at: &str,
) -> Result<Vec<MetadataCandidate>> {
    if data.get("object").and_then(Value::as_str) != Some("list")
        || !data.get("items").is_some_and(Value::is_array)
    {
        return Err(ServiceError(
            ErrorCode::InvalidResponse,
            "鲲 Galgame 搜索结果结构无效。",
        ));
    }
    let key = normalized(query);
    Ok(array(data, "items")
        .iter()
        .filter(|w| text(w, "medium").as_deref() == Some("galgame"))
        .filter_map(|work| {
            let remote_id = text(work, "id").filter(|id| valid_id(id))?;
            let title = text(work, "display_name")?;
            let all_names = names(work);
            let exact = all_names.iter().any(|(name, _)| normalized(name) == key);
            Some(MetadataCandidate {
                title_ja: localized(work, "ja")
                    .or_else(|| {
                        all_names
                            .iter()
                            .find(|(_, lang)| lang.split('-').next() == Some("ja"))
                            .map(|(name, _)| name.clone())
                    })
                    .or_else(|| {
                        (text(work, "olang").as_deref() == Some("ja")).then(|| title.clone())
                    }),
                title_zh: localized(work, "zh").or_else(|| {
                    all_names
                        .iter()
                        .find(|(_, lang)| lang.split('-').next() == Some("zh"))
                        .map(|(name, _)| name.clone())
                }),
                title_en: localized(work, "en").or_else(|| {
                    all_names
                        .iter()
                        .find(|(_, lang)| lang.split('-').next() == Some("en"))
                        .map(|(name, _)| name.clone())
                }),
                provider: "kun".into(),
                remote_id,
                title: title.clone(),
                subtitle: localized(work, "zh")
                    .filter(|t| t != &title)
                    .or_else(|| localized(work, "en").filter(|t| t != &title)),
                cover_url: cover(work),
                has_chinese_description: work.get("intros").and_then(Value::as_array).map(
                    |intros| {
                        intros.iter().any(|v| {
                            text(v, "lang").is_some_and(|l| l.starts_with("zh"))
                                && text(v, "value").is_some()
                        })
                    },
                ),
                confidence: if exact { 1.0 } else { 0.55 },
                matched_fields: vec!["title".into()],
                explanation: "鲲 Galgame 目录搜索结果，请确认作品。".into(),
                fetched_at: fetched_at.into(),
                cached,
            })
        })
        .take(20)
        .collect())
}
pub fn search(b: &Backend, q: &SearchMetadataRequest) -> Result<Vec<MetadataCandidate>> {
    b.ensure_search_active()?;
    let query = q.query.trim();
    if query.is_empty() || query.chars().count() > 200 {
        return Err(invalid("资料搜索关键词需要 1～200 个字符。"));
    }
    let cache_key = format!("works:titles:{query}");
    if q.cache {
        let cached = b.database()?.metadata_cache_response("kun", &cache_key)?;
        if let Some((raw, fetched_at)) = cached {
            if chrono::DateTime::parse_from_rfc3339(&fetched_at).is_ok_and(|t| {
                (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds() < 900
            }) {
                if let Ok(data) = serde_json::from_str(&raw) {
                    return candidates(&data, query, true, &fetched_at);
                }
            }
        }
    }
    if cfg!(test) {
        return Ok(Vec::new());
    }
    let data = get(
        b,
        "/works",
        &[("q", query), ("limit", "20"), ("include", "titles")],
    )?;
    let fetched = now();
    let result = candidates(&data, query, false, &fetched)?;
    let raw = serde_json::to_string(&data).map_err(|_| invalid("鲲 Galgame 搜索资料无法缓存。"))?;
    b.database()?
        .save_metadata_cache("kun", &cache_key, Some(&raw), "success", None, &fetched)?;
    Ok(result)
}
fn json_field(fields: &mut Vec<(String, String)>, key: &str, value: &[Value]) {
    if !value.is_empty() {
        fields.push((key.into(), Value::Array(value.to_vec()).to_string()));
    }
}
pub(crate) fn is_auxiliary(field: &str) -> bool {
    matches!(
        field,
        "external_refs" | "source_ratings" | "source_playtimes" | "source_intros"
    )
}
fn fields(work: &Value) -> Result<Vec<(String, String)>> {
    if text(work, "object").as_deref() != Some("work")
        || text(work, "medium").as_deref() != Some("galgame")
    {
        return Err(ServiceError(
            ErrorCode::InvalidResponse,
            "鲲 Galgame 未返回有效游戏条目。",
        ));
    }
    let title =
        text(work, "display_name").ok_or_else(|| invalid("鲲 Galgame 条目缺少作品标题。"))?;
    let mut result = vec![("title".into(), title)];
    for (field, lang) in [("title_zh", "zh"), ("title_en", "en"), ("title_ja", "ja")] {
        if let Some(name) = localized(work, lang) {
            result.push((field.into(), name));
        }
    }
    let mut intros = array(work, "intros")
        .iter()
        .filter(|i| text(i, "value").is_some())
        .collect::<Vec<_>>();
    intros.sort_by_key(|i| {
        (
            i.get("is_machine")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            match text(i, "lang").as_deref() {
                Some("zh-Hans" | "zh") => 0,
                Some("zh-Hant") => 1,
                Some("ja") => 2,
                Some("en") => 3,
                _ => 4,
            },
        )
    });
    if let Some(intro) = intros
        .iter()
        .find(|i| text(i, "lang").is_some_and(|l| l.starts_with("zh")))
    {
        result.push(("description_zh".into(), text(intro, "value").unwrap()));
    }
    if let Some(intro) = intros.first() {
        result.push(("description".into(), text(intro, "value").unwrap()));
    }
    if let Some(date) = text(work, "release_date")
        .filter(|v| chrono::NaiveDate::parse_from_str(v, "%Y-%m-%d").is_ok())
    {
        result.push(("release_date".into(), date));
    }
    if let Some(url) = cover(work) {
        result.push(("cover_url".into(), url));
    }
    for (field, roles) in [
        ("developer", &["developer", "brand", "circle"][..]),
        ("publisher", &["publisher"][..]),
    ] {
        let selected = roles.iter().find_map(|role| {
            let mut companies = array(work, "companies")
                .iter()
                .filter(|c| text(c, "attribution_role").as_deref() == Some(role))
                .filter_map(|c| text(c, "display_name"))
                .collect::<Vec<_>>();
            companies.sort();
            companies.dedup();
            (!companies.is_empty()).then(|| companies.join("、"))
        });
        if let Some(value) = selected {
            result.push((field.into(), value));
        }
    }
    let mut tags = array(work, "tags")
        .iter()
        .filter_map(|v| text(v, "display_name"))
        .collect::<Vec<_>>();
    tags.sort();
    tags.dedup();
    tags.truncate(48);
    if !tags.is_empty() {
        result.push(("source_tags".into(), tags.join("\n")));
    }
    // Keep all original source scales, while exposing one deterministic /10 value.
    for source in ["nextmoe", "vndb", "bangumi", "erogamescape", "dlsite"] {
        if let Some(score) = array(work, "ratings")
            .iter()
            .find(|r| text(r, "source").as_deref() == Some(source))
            .and_then(|r| r.get("score"))
            .and_then(Value::as_f64)
            .map(|s| match source {
                "erogamescape" => s / 10.0,
                "dlsite" => s * 2.0,
                _ => s,
            })
            .filter(|s| s.is_finite() && (0.0..=10.0).contains(s))
        {
            result.push(("source_rating".into(), format!("{score:.2}")));
            break;
        }
    }
    for source in ["vndb", "nextmoe", "erogamescape", "howlongtobeat"] {
        if let Some(minutes) = array(work, "playtimes")
            .iter()
            .find(|p| text(p, "source").as_deref() == Some(source))
            .and_then(|p| p.get("minutes"))
            .and_then(Value::as_u64)
            .filter(|m| *m > 0)
        {
            result.push((
                "expected_play_time".into(),
                format!("{} 小时 {} 分钟", minutes / 60, minutes % 60),
            ));
            break;
        }
    }
    let staff = array(work, "credits").iter().flat_map(|group| array(group, "credits").iter().filter_map(|p| {
        Some(json!({"id":text(p,"id"),"name":text(p,"display_name")?,"role":text(group,"role_name").or_else(||text(group,"role_key"))}))
    })).collect::<Vec<_>>();
    json_field(&mut result, "staff", &staff);
    // Identity anchors are retained as metadata, not mistaken for fetched bindings.
    for (key, block) in [
        ("external_refs", "refs"),
        ("source_ratings", "ratings"),
        ("source_playtimes", "playtimes"),
        ("source_intros", "intros"),
    ] {
        json_field(&mut result, key, array(work, block));
    }
    Ok(result)
}
fn collection(b: &Backend, id: &str, resource: &str) -> Result<Vec<Value>> {
    let mut items = Vec::new();
    let mut cursor = String::new();
    for _ in 0..10 {
        let mut params = vec![("limit", "100")];
        if !cursor.is_empty() {
            params.push(("cursor", &cursor));
        }
        let data = get(b, &format!("/works/{id}/{resource}"), &params)?;
        if text(&data, "object").as_deref() != Some("list")
            || !data.get("items").is_some_and(Value::is_array)
        {
            return Err(ServiceError(
                ErrorCode::InvalidResponse,
                "鲲 Galgame 附加资料格式无效。",
            ));
        }
        items.extend_from_slice(array(&data, "items"));
        let Some(next) = text(&data, "next_cursor") else {
            return Ok(items);
        };
        if next == cursor {
            return Err(invalid("鲲 Galgame 分页游标重复。"));
        }
        cursor = next;
    }
    Err(invalid("鲲 Galgame 附加资料过多，请稍后重试。"))
}
/// Resolve identity independently of whether Kun contributes display fields.
/// Cache belongs to the caller's staged database and never creates fetched bindings.
pub(crate) fn identity(
    b: &Backend,
    anchors: &std::collections::BTreeMap<String, String>,
    aliases: &[String],
) -> Result<Option<Value>> {
    identity_lookup(b, anchors, aliases, false)
}

pub(crate) fn identity_lookup(
    b: &Backend,
    anchors: &std::collections::BTreeMap<String, String>,
    aliases: &[String],
    refresh: bool,
) -> Result<Option<Value>> {
    if anchors.get("kun").is_some_and(|id| !valid_id(id)) {
        return Err(invalid("Catalog 作品关联 ID 无效。"));
    }
    let reference = ["vndb", "bangumi", "steam"]
        .into_iter()
        .find_map(|source| anchors.get(source).map(|id| format!("{source}:{id}")));
    let (path, params) = if let Some(id) = anchors.get("kun") {
        (
            format!("/works/{id}"),
            vec![("include", "titles,refs".to_owned())],
        )
    } else if let Some(reference) = reference {
        (
            "/works".into(),
            vec![("refs", reference), ("include", "titles,refs".into())],
        )
    } else if let Some(alias) = aliases.first() {
        (
            "/works".into(),
            vec![
                ("q", alias.clone()),
                ("limit", "20".into()),
                ("include", "titles,refs".into()),
            ],
        )
    } else {
        return Ok(None);
    };
    let key = format!(
        "identity:{path}:{}",
        serde_json::to_string(&params).map_err(|_| invalid("作品关联参数无效。"))?
    );
    if let Some((raw, fetched)) = b
        .database()?
        .metadata_cache_response("kun", &key)?
        .filter(|_| !refresh)
    {
        if chrono::DateTime::parse_from_rfc3339(&fetched).is_ok_and(|t| {
            (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds() < 86400
        }) {
            if let Ok(data) = serde_json::from_str::<Value>(&raw) {
                return identity_work(&data, anchors, aliases);
            }
        }
    }
    if cfg!(test) {
        return Ok(None);
    }
    let params = params
        .iter()
        .map(|(k, v)| (*k, v.as_str()))
        .collect::<Vec<_>>();
    let data = get(b, &path, &params)?;
    let result = identity_work(&data, anchors, aliases)?;
    b.database()?.save_metadata_cache(
        "kun",
        &key,
        Some(&data.to_string()),
        "success",
        None,
        &now(),
    )?;
    Ok(result)
}

fn identity_work(
    data: &Value,
    anchors: &std::collections::BTreeMap<String, String>,
    aliases: &[String],
) -> Result<Option<Value>> {
    let works = if text(data, "object").as_deref() == Some("work") {
        vec![data]
    } else if text(data, "object").as_deref() == Some("list") {
        array(data, "items").iter().collect()
    } else {
        return Err(invalid("Catalog 作品关联响应格式无效。"));
    };
    let mut matches = works
        .into_iter()
        .filter(|work| {
            if text(work, "medium").as_deref() != Some("galgame") {
                return false;
            }
            if let Some(id) = anchors.get("kun") {
                return text(work, "id").as_ref() == Some(id);
            }
            for source in ["vndb", "bangumi", "steam"] {
                if let Some(id) = anchors.get(source) {
                    return array(work, "refs").iter().any(|r| {
                        text(r, "source").as_deref() == Some(source)
                            && text(r, "external_id").as_ref() == Some(id)
                    });
                }
            }
            names(work)
                .iter()
                .any(|(name, _)| aliases.iter().any(|a| normalized(a) == normalized(name)))
        })
        .collect::<Vec<_>>();
    matches.sort_by_key(|w| text(w, "id"));
    matches.dedup_by(|a, b| text(a, "id") == text(b, "id"));
    Ok((matches.len() == 1).then(|| matches[0].clone()))
}

pub(crate) fn ratings_work(
    b: &Backend,
    anchors: &std::collections::BTreeMap<String, String>,
) -> Result<Option<Value>> {
    catalog_work(b, anchors, "ratings,refs")
}

pub(crate) fn catalog_work(
    b: &Backend,
    anchors: &std::collections::BTreeMap<String, String>,
    blocks: &str,
) -> Result<Option<Value>> {
    let (path, params) = if let Some(id) = anchors.get("kun") {
        (format!("/works/{id}"), vec![("include", blocks.to_owned())])
    } else if let Some(reference) = ["vndb", "bangumi", "steam"]
        .into_iter()
        .find_map(|p| anchors.get(p).map(|id| format!("{p}:{id}")))
    {
        (
            "/works".into(),
            vec![("refs", reference), ("include", "refs".into())],
        )
    } else {
        return Ok(None);
    };
    let params = params
        .iter()
        .map(|(k, v)| (*k, v.as_str()))
        .collect::<Vec<_>>();
    let data = get(b, &path, &params)?;
    let Some(work) = identity_work(&data, anchors, &[])? else {
        return Ok(None);
    };
    if anchors.contains_key("kun") {
        return Ok(Some(work));
    }
    // List faces omit distributions even with include=ratings. Resolve by
    // exact reference first, then read the detail face under the same budget.
    let id = text(&work, "id")
        .filter(|id| valid_id(id))
        .ok_or(invalid("鲲 Galgame 评分作品标识无效。"))?;
    let detail = get(b, &format!("/works/{id}"), &[("include", blocks)])?;
    if text(&detail, "id").as_deref() != Some(&id) {
        return Err(invalid("鲲 Galgame 评分作品标识不一致。"));
    }
    identity_work(&detail, anchors, &[])
}

/// Reuse the full work response already fetched by the current scrape.
pub(crate) fn catalog_art_work(
    b: &Backend,
    anchors: &std::collections::BTreeMap<String, String>,
) -> Result<Option<Value>> {
    if let Some(id) = anchors.get("kun") {
        if let Some((raw, at)) = b
            .database()?
            .metadata_cache_response("kun", &format!("showroom-catalog:v1:{id}"))?
        {
            let recent = chrono::DateTime::parse_from_rfc3339(&at).is_ok_and(|at| {
                (chrono::Utc::now() - at.with_timezone(&chrono::Utc)).num_seconds() < 86400
            });
            if recent {
                if let Ok(work) = serde_json::from_str::<Value>(&raw) {
                    if work["covers"].is_array() {
                        return identity_work(&work, anchors, &[]);
                    }
                }
            }
        }
    }
    catalog_work(b, anchors, "refs,covers")
}

pub(crate) fn identity_names(work: &Value) -> Vec<String> {
    names(work).into_iter().map(|(name, _)| name).collect()
}
pub fn confirm(b: &Backend, q: &ConfirmMetadataMatchRequest) -> Result<MatchResult> {
    b.database()?.ensure_metadata_unlocked(&q.game_id)?;
    if q.provider != "kun" || !valid_id(&q.remote_id) {
        return Err(invalid("鲲 Galgame 远程标识无效。"));
    }
    if cfg!(test) {
        return Err(ServiceError(
            ErrorCode::NetworkUnavailable,
            "测试环境不调用鲲 Galgame 网络。",
        ));
    }
    let work = get(
        b,
        &format!("/works/{}", q.remote_id),
        &[("include", DETAIL_BLOCKS)],
    )?;
    if text(&work, "id").as_deref() != Some(&q.remote_id) {
        return Err(invalid("鲲 Galgame 返回的作品标识不一致。"));
    }
    let parsed = fields(&work)?;
    b.database()?.save_metadata_cache(
        "kun",
        &format!("showroom-catalog:v1:{}", q.remote_id),
        Some(&work.to_string()),
        "success",
        None,
        &now(),
    )?;
    let aliases = names(&work);
    let result = b.database()?.apply_remote_fields(
        &q.game_id,
        "kun",
        &q.remote_id,
        &parsed,
        &aliases,
        &now(),
        false,
    )?;
    let config = metadata_sources::get(b)?;
    super::metadata_fetch::finish(
        b,
        result,
        || {
            std::thread::scope(|scope| {
                let jobs = ["characters", "engines"].into_iter()
                .filter(|resource| config.order(if *resource == "engines" { "engine" } else { resource }).contains(&"kun".into()))
                .map(|resource| scope.spawn(move || -> Result<()> {
                    let items = collection(b, &q.remote_id, resource)?;
                    let mut parsed = vec![];
                    if resource == "engines" {
                        let mut names = items.iter().filter_map(|v| text(v, "display_name")).collect::<Vec<_>>();
                        names.sort(); names.dedup();
                        if !names.is_empty() { parsed.push(("engine".into(), names.join("、"))); }
                    } else {
                        let people = items.iter().filter_map(|p| Some(json!({"id":text(p,"id"),"name":text(p,"display_name")?,"role":text(p,"roster_role"),"voices":p.get("voices"),"image":p.get("image"),"figure":p.get("figure")}))).collect::<Vec<_>>();
                        json_field(&mut parsed, "characters", &people);
                    }
                    b.database()?.apply_remote_fields(&q.game_id, "kun", &q.remote_id, &parsed, &[], &now(), false)?;
                    Ok(())
                })).collect::<Vec<_>>();
                let results = jobs
                    .into_iter()
                    .map(|job| {
                        job.join()
                            .unwrap_or_else(|_| Err(invalid("鲲附加资料任务异常。")))
                    })
                    .collect::<Vec<_>>();
                results.into_iter().collect()
            })
        },
        |cover_b| {
            super::metadata_fetch::cover(
                cover_b,
                &q.game_id,
                "kun",
                &q.remote_id,
                cover(&work).as_deref(),
            )
        },
    )
}

#[cfg(test)]
mod tests;
