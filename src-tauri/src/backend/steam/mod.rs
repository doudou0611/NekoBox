//! Task-local Steam metadata. Community bindings never project catalog fields.
pub mod scan;
use super::*;
use crate::domain::{models::GameDetail, requests::ConfirmMetadataMatchRequest};
use reqwest::{blocking::Client, redirect::Policy};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{io::Read, time::Duration};

#[derive(Deserialize)]
pub struct PrepareRequest {
    pub app_id: String,
    pub directory: String,
    pub batch_id: String,
}
#[derive(Deserialize)]
pub struct ImportRequest {
    pub app_id: String,
    pub directory: String,
    pub preparation_id: Option<String>,
}
#[derive(Serialize)]
pub struct ImportResult {
    pub game: GameDetail,
}

pub fn prepare(b: &Backend, q: PrepareRequest) -> Result<import_metadata::Preparation> {
    let local = scan::verify(&q.directory, &q.app_id)?;
    import_metadata::prepare_with(
        b,
        import_metadata::PrepareRequest {
            manual: false,
            single_source: true,
            title_hint: Some(local.name),
            directory: local.directory,
            batch_id: Some(q.batch_id),
            provider: "steam".into(),
            remote_id: q.app_id,
        },
        confirm,
    )
}
pub fn import(b: &Backend, q: ImportRequest) -> Result<ImportResult> {
    let local = scan::verify(&q.directory, &q.app_id)?;
    let game = import_metadata::commit_steam(
        b,
        import_metadata::CommitRequest {
            game_id: None,
            directory: local.directory,
            title: local.name,
            executable_path: None,
            preparation_id: q.preparation_id,
        },
        &q.app_id,
    )?;
    Ok(ImportResult { game })
}
fn active(b: &Backend) -> Result<()> {
    b.ensure_search_active()?;
    if let Some(id) = &b.import_batch {
        import_metadata::batch_config(b, id)?;
    }
    Ok(())
}
fn client() -> Result<Client> {
    network::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(format!("NekoBox/{}", env!("CARGO_PKG_VERSION")))
        .redirect(Policy::none())
        .build()
        .map_err(|_| ServiceError(ErrorCode::NetworkUnavailable, "无法初始化 Steam 网络请求。"))
}
fn json(b: &Backend, http: &Client, url: &str) -> Result<Value> {
    active(b)?;
    let response = http_retry::send_checked(
        || http.get(url).header("Accept", "application/json"),
        || active(b),
    )?;
    if !response.status().is_success() {
        return Err(ServiceError(
            if response.status().as_u16() == 429 {
                ErrorCode::RateLimited
            } else {
                ErrorCode::NetworkUnavailable
            },
            "Steam 资料服务暂时不可用，请稍后重试。",
        ));
    }
    let mut bytes = vec![];
    response
        .take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ServiceError(ErrorCode::NetworkUnavailable, "Steam 资料读取中断。"))?;
    active(b)?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err(invalid("Steam 资料超过大小限制。"));
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| ServiceError(ErrorCode::InvalidResponse, "Steam 资料返回格式无效。"))
}
fn details<'a>(value: &'a Value, app_id: &str) -> Result<&'a Value> {
    let entry = value
        .get(app_id)
        .ok_or_else(|| invalid("Steam 没有返回该游戏资料。"))?;
    let data = entry
        .get("data")
        .ok_or_else(|| invalid("Steam 游戏资料为空。"))?;
    if entry.get("success").and_then(Value::as_bool) != Some(true)
        || data.get("steam_appid").and_then(Value::as_u64) != app_id.parse::<u64>().ok()
        || text(data, "name").is_none()
    {
        return Err(ServiceError(
            ErrorCode::InvalidResponse,
            "Steam 游戏身份或资料无效。",
        ));
    }
    Ok(data)
}
fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}
// An implicit region can hide an otherwise available game (for example 1044620).
// Keep the requested language while retrying an explicit alternate storefront.
fn store_details_with(app_id: &str, mut fetch: impl FnMut(&str) -> Result<Value>) -> Result<Value> {
    let mut failure = None;
    for country in ["cn", "us"] {
        let url = format!(
            "https://store.steampowered.com/api/appdetails?appids={app_id}&l=schinese&cc={country}"
        );
        match fetch(&url).and_then(|payload| details(&payload, app_id).cloned()) {
            Ok(data) => return Ok(data),
            Err(error) if error.0 == ErrorCode::Cancelled => return Err(error),
            Err(error) => failure = Some(error),
        }
    }
    Err(failure.unwrap())
}
pub(crate) fn trusted_steam_image(url: &str) -> bool {
    let Ok(value) = reqwest::Url::parse(url) else {
        return false;
    };
    value.scheme() == "https"
        && value.username().is_empty()
        && value.password().is_none()
        && value.port().is_none()
        && matches!(
            value.host_str(),
            Some(
                "cdn.akamai.steamstatic.com"
                    | "shared.akamai.steamstatic.com"
                    | "cdn.cloudflare.steamstatic.com"
                    | "shared.cloudflare.steamstatic.com"
                    | "shared.fastly.steamstatic.com"
                    | "store.fastly.steamstatic.com"
                    | "steamcdn-a.akamaihd.net"
            )
        )
        && (value.path().starts_with("/steam/apps/")
            || value.path().starts_with("/store_item_assets/steam/apps/"))
}
fn asset_images(item: &Value, id: &str, keys: &[&str]) -> Vec<String> {
    let assets = &item["assets"];
    let format = text(assets, "asset_url_format")
        .unwrap_or_else(|| format!("steam/apps/{id}/${{FILENAME}}"));
    keys.iter()
        .copied()
        .filter_map(|key| text(assets, key))
        .filter_map(|path| {
            let url = if path.starts_with("https://") {
                path
            } else if format.contains("${FILENAME}") {
                let url = format.replace("${FILENAME}", path.trim_start_matches('/'));
                if url.starts_with("https://") {
                    url
                } else {
                    format!(
                        "https://shared.akamai.steamstatic.com/store_item_assets/{}",
                        url.trim_start_matches('/')
                    )
                }
            } else {
                return None;
            };
            trusted_steam_image(&url).then_some(url)
        })
        .collect()
}
fn modern_covers(b: &Backend, http: &Client, id: &str) -> Result<Vec<String>> {
    modern_images(b, http, id, &["library_capsule_2x", "library_capsule"])
}
fn modern_images(b: &Backend, http: &Client, id: &str, keys: &[&str]) -> Result<Vec<String>> {
    let input = serde_json::json!({"ids":[{"appid":scan::app_id(id)?}],"context":{"language":"schinese","country_code":"CN","steam_realm":1},"data_request":{"include_assets":true,"include_basic_info":true}});
    let mut url =
        reqwest::Url::parse("https://api.steampowered.com/IStoreBrowseService/GetItems/v1/")
            .map_err(|_| invalid("Steam 资料地址无效。"))?;
    url.query_pairs_mut()
        .append_pair("input_json", &input.to_string());
    let payload = json(b, http, url.as_str())?;
    Ok(payload
        .pointer("/response/store_items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| {
            item["appid"].as_u64() == id.parse().ok() && item["success"].as_u64() == Some(1)
        })
        .flat_map(|item| asset_images(item, id, keys))
        .collect())
}
/// Official library artwork, kept separate from the portrait library cover.
pub(crate) fn landscape_candidates(b: &Backend, id: &str) -> Result<Vec<String>> {
    scan::app_id(id)?;
    let mut urls =
        modern_images(b, &client()?, id, &["library_hero_2x", "library_hero"]).unwrap_or_default();
    urls.push(format!(
        "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{id}/library_hero.jpg"
    ));
    urls.push(format!(
        "https://shared.akamai.steamstatic.com/steam/apps/{id}/library_hero.jpg"
    ));
    Ok(urls)
}
pub(crate) fn bind_community(b: &Backend, game_id: &str, remote_id: &str) -> Result<()> {
    if remote_id.is_empty()
        || remote_id.len() > 20
        || !remote_id.bytes().all(|c| c.is_ascii_digit())
        || !remote_id.bytes().any(|c| c != b'0')
    {
        return Err(invalid("Hikarinagi 安利墙标识无效。"));
    }
    b.database()?.apply_remote_fields(
        game_id,
        "hikarinagi",
        remote_id,
        &[("community_binding".into(), remote_id.into())],
        &[],
        &now(),
        true,
    )?;
    Ok(())
}
/// Only the Steam name and cover are authoritative here. Every other field is
/// scraped from the enabled sources in their configured order, like HIKARI FIELD.
pub(crate) fn confirm(b: &Backend, q: &ConfirmMetadataMatchRequest) -> Result<Option<String>> {
    scan::app_id(&q.remote_id)?;
    let http = client()?;
    let data = store_details_with(&q.remote_id, |url| json(b, &http, url))?;
    let title = text(&data, "name").ok_or_else(|| invalid("Steam 游戏标题为空。"))?;
    let cover = match store_cover(b, &http, &q.remote_id, &data) {
        Ok(cover) => Some(cover),
        Err(e) if e.0 == ErrorCode::Cancelled => return Err(e),
        Err(_) => None,
    };
    let mut order = vec!["steam".to_owned()];
    order.extend(metadata_sources::get(b)?.enabled());
    b.database()?.set_metadata_priority(&q.game_id, &order)?;
    let mut fields = vec![("title".to_owned(), title.clone())];
    if let Some(path) = cover {
        fields.push(("cover_path".to_owned(), path));
    }
    b.database()?.apply_remote_fields(
        &q.game_id,
        "steam",
        &q.remote_id,
        &fields,
        &[],
        &now(),
        true,
    )?;
    let result = metadata_sources::confirm(
        b,
        &ConfirmMetadataMatchRequest {
            title_hint: Some(title),
            game_id: q.game_id.clone(),
            provider: "steam".into(),
            remote_id: q.remote_id.clone(),
            manual: false,
        },
    )?;
    let snapshot = b.database()?.prepared_metadata(&q.game_id)?;
    if import_metadata::validate_cover(b, &snapshot.cover_path).is_err() {
        return Err(invalid("Steam 封面未能保存，请重试刮削。"));
    }
    Ok(result.supplementation_message)
}
/// Store art is the only Steam field with a fallback chain; text stays out of it.
fn store_cover(b: &Backend, http: &Client, app_id: &str, data: &Value) -> Result<String> {
    let mut candidates = vec![
        Some(format!(
            "https://cdn.akamai.steamstatic.com/steam/apps/{}/library_600x900_schinese.jpg",
            app_id
        )),
        Some(format!(
            "https://cdn.akamai.steamstatic.com/steam/apps/{}/library_600x900.jpg",
            app_id
        )),
        text(data, "header_image"),
    ];
    match modern_covers(b, http, app_id) {
        Ok(urls) => {
            candidates.splice(0..0, urls.into_iter().map(Some));
        }
        Err(e) => {
            if e.0 == ErrorCode::Cancelled {
                return Err(e);
            }
        }
    }
    let mut failure = None;
    for url in candidates
        .into_iter()
        .flatten()
        .filter(|u| trusted_steam_image(u))
    {
        active(b)?;
        match bangumi::cache_image_for(b, "steam", &url) {
            Ok(path) => return Ok(path),
            Err(e) => {
                if e.0 == ErrorCode::Cancelled {
                    return Err(e);
                }
                failure = Some(e);
            }
        }
    }
    Err(failure.unwrap_or_else(|| invalid("Steam 封面未能保存，请重试刮削。")))
}

#[cfg(test)]
mod tests;
