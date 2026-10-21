//! Public upcoming VN releases, cached separately from the user's imported library.
use super::*;
use chrono::{Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;

#[derive(Debug, Deserialize)]
pub struct Request {
    pub start_date: String,
    #[serde(default)]
    pub cache_only: bool,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Entry {
    pub remote_id: String,
    pub title: String,
    pub date: String,
    pub cover_url: String,
    pub source_url: String,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Response {
    pub items: Vec<Entry>,
    pub fetched_at: Option<String>,
    pub stale: bool,
}
fn date(value: &str) -> Option<NaiveDate> {
    let d = NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()?;
    (d.to_string() == value).then_some(d)
}
fn parse(value: &Value, start: NaiveDate) -> Result<Vec<Entry>> {
    let rows = value["results"].as_array().ok_or(ServiceError(
        ErrorCode::InvalidResponse,
        "发售日历资料格式无效。",
    ))?;
    let end = start + Duration::days(30);
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for row in rows {
        let Some(id) = row["id"].as_str().filter(|id| {
            id.starts_with('v')
                && id.len() > 1
                && id.len() < 22
                && id[1..].bytes().all(|c| c.is_ascii_digit())
        }) else {
            continue;
        };
        let Some(released) = row["released"]
            .as_str()
            .and_then(date)
            .filter(|d| *d >= start && *d < end)
        else {
            continue;
        };
        if !seen.insert(id.to_owned()) {
            continue;
        }
        let title = row["alttitle"]
            .as_str()
            .filter(|t| !t.trim().is_empty())
            .or_else(|| row["title"].as_str())
            .unwrap_or("")
            .trim();
        if title.is_empty() {
            continue;
        }
        let image = &row["image"];
        // Do not turn the public homepage feed into an explicit-image feed.
        let cover_url = image["url"]
            .as_str()
            .filter(|url| {
                super::bangumi::trusted_vndb_image(url)
                    && image["sexual"].as_f64().is_some_and(|v| v < 0.5)
                    && image["violence"].as_f64().is_some_and(|v| v < 0.5)
            })
            .unwrap_or("")
            .to_owned();
        items.push(Entry {
            remote_id: id.into(),
            title: title.chars().take(300).collect(),
            date: released.to_string(),
            cover_url,
            source_url: format!("https://vndb.org/{id}"),
        });
    }
    items.sort_by(|a, b| a.date.cmp(&b.date).then(a.remote_id.cmp(&b.remote_id)));
    Ok(items)
}
pub fn get(b: &Backend, q: Request) -> Result<Response> {
    let start = date(&q.start_date).ok_or(invalid("日历日期格式无效。"))?;
    if (start - Utc::now().date_naive()).num_days().abs() > 2 {
        return Err(invalid("只能读取当前日期附近的发售日历。"));
    }
    let key = format!("release-calendar-v1:{start}");
    let cached = b
        .database()?
        .metadata_cache_response("vndb", &key)?
        .and_then(|(raw, _)| serde_json::from_str::<Response>(&raw).ok())
        .map(|mut result| {
            result.stale = result
                .fetched_at
                .as_deref()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .is_none_or(|at| {
                    let age = Utc::now().signed_duration_since(at);
                    age < Duration::zero() || age > Duration::hours(6)
                });
            result
        });
    if q.cache_only || cached.as_ref().is_some_and(|c| !c.stale) {
        return Ok(cached.unwrap_or(Response {
            items: vec![],
            fetched_at: None,
            stale: true,
        }));
    }
    let scope = metadata_sources::source_scope(b, "vndb")?;
    let fetched = super::vndb::request_json(&scope, json!({
        "filters": ["and", ["released", ">=", start.to_string()], ["released", "<", (start + Duration::days(30)).to_string()]],
        "fields": "title,alttitle,released,image.url,image.sexual,image.violence",
        "sort": "released", "results": 100
    })).and_then(|value| parse(&value, start));
    match fetched {
        Ok(items) => {
            let result = Response {
                items,
                fetched_at: Some(now()),
                stale: false,
            };
            let _ = b.database()?.save_metadata_cache(
                "vndb",
                &key,
                Some(&serde_json::to_string(&result).unwrap()),
                "success",
                None,
                result.fetched_at.as_deref().unwrap(),
            );
            Ok(result)
        }
        Err(error) => cached.ok_or(error),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requires_exact_dates_deduplicates_and_keeps_only_safe_trusted_covers() {
        let start = date("2026-10-20").unwrap();
        let row = json!({"id":"v17","title":"English","alttitle":"作品标题","released":"2026-10-21","image":{"url":"https://t.vndb.org/cv/01/1.jpg","sexual":0,"violence":0}});
        let mut explicit = row.clone();
        explicit["id"] = json!("v18");
        explicit["image"]["sexual"] = json!(2);
        let mut partial = row.clone();
        partial["id"] = json!("v19");
        partial["released"] = json!("2026-10");
        let mut late = row.clone();
        late["id"] = json!("v20");
        late["released"] = json!("2026-11-19");
        let mut untrusted = row.clone();
        untrusted["id"] = json!("v21");
        untrusted["image"]["url"] = json!("https://example.com/cover.jpg");
        let list = parse(
            &json!({"results":[row.clone(), row, explicit, partial, late, untrusted]}),
            start,
        )
        .unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].title, "作品标题");
        assert!(!list[0].cover_url.is_empty());
        assert!(list[1].cover_url.is_empty() && list[2].cover_url.is_empty());
        assert_eq!(list[0].source_url, "https://vndb.org/v17");
        assert!(date("2026-02-30").is_none());
    }
    #[test]
    fn cache_only_never_requires_network_and_reuses_a_fresh_snapshot() {
        let root = std::env::temp_dir().join(id());
        let b = Backend::open(root.clone()).unwrap();
        let start_date = Utc::now().date_naive().to_string();
        let empty = get(
            &b,
            Request {
                start_date: start_date.clone(),
                cache_only: true,
            },
        )
        .unwrap();
        assert!(empty.stale && empty.items.is_empty() && empty.fetched_at.is_none());
        let stored = Response {
            items: vec![],
            fetched_at: Some(now()),
            stale: false,
        };
        b.database()
            .unwrap()
            .save_metadata_cache(
                "vndb",
                &format!("release-calendar-v1:{start_date}"),
                Some(&serde_json::to_string(&stored).unwrap()),
                "success",
                None,
                &now(),
            )
            .unwrap();
        let hit = get(
            &b,
            Request {
                start_date,
                cache_only: false,
            },
        )
        .unwrap();
        assert!(!hit.stale && hit.fetched_at.is_some());
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
}
