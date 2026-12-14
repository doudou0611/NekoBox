//! PotatoVN's optional public VNDB-keyed banners, cached separately from portraits.
use super::*;
use serde::{Deserialize, Serialize};

const PREFIX: &str = "https://statics.potatovn.net/banner/";
fn valid_id(id: &str) -> bool {
    id.strip_prefix('v').is_some_and(|digits| {
        !digits.is_empty()
            && digits.len() <= 20
            && !digits.starts_with('0')
            && digits.bytes().all(|c| c.is_ascii_digit())
    })
}
pub(crate) fn banner_url(id: &str) -> Option<String> {
    valid_id(id).then(|| format!("{PREFIX}{id}.png"))
}
pub(crate) fn trusted_image(url: &str) -> bool {
    let Some(id) = url
        .strip_prefix(PREFIX)
        .and_then(|path| path.strip_suffix(".png"))
    else {
        return false;
    };
    valid_id(id)
}
pub(crate) fn client() -> Result<reqwest::blocking::Client> {
    network::builder()
        .user_agent(concat!(
            "NekoBox/",
            env!("CARGO_PKG_VERSION"),
            " (PotatoVN banner client)"
        ))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| {
            ServiceError(
                ErrorCode::NetworkUnavailable,
                "无法初始化 PotatoVN 图片请求。",
            )
        })
}
#[derive(Serialize, Deserialize)]
struct Receipt {
    path: Option<String>,
}
pub(crate) fn fetch(b: &Backend, id: &str, refresh: bool) -> Result<Option<showroom_art::Artwork>> {
    fetch_with(b, id, refresh, |b, url| {
        let _permit = source_requests::acquire(b, "potatovn")?;
        source_requests::pace(b, "potatovn")?;
        bangumi::cache_image_for(b, "potatovn", url)
    })
}
fn fetch_with(
    b: &Backend,
    id: &str,
    refresh: bool,
    download: impl FnOnce(&Backend, &str) -> Result<String>,
) -> Result<Option<showroom_art::Artwork>> {
    let Some(url) = banner_url(id) else {
        return Ok(None);
    };
    let key = format!("potatovn-banner:v1:{id}");
    if !refresh {
        if let Some((raw, at)) = b.database()?.metadata_cache_response("potatovn", &key)? {
            if let Ok(receipt) = serde_json::from_str::<Receipt>(&raw) {
                let absent = receipt.path.is_none();
                if let Some(path) = receipt.path.filter(|p| showroom_art::usable(b, p)) {
                    return Ok(Some(showroom_art::Artwork {
                        path,
                        provider: "potatovn".into(),
                        source_url: url,
                    }));
                }
                if absent
                    && chrono::DateTime::parse_from_rfc3339(&at).is_ok_and(|t| {
                        (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds() < 86400
                    })
                {
                    return Ok(None);
                }
            }
        }
    }
    let path = match download(b, &url) {
        Ok(path) if showroom_art::usable(b, &path) => Some(path),
        Ok(_) => {
            return Err(ServiceError(
                ErrorCode::InvalidResponse,
                "PotatoVN 返回的图片不适合横版展示。",
            ))
        }
        Err(e) if e.0 == ErrorCode::NotFound => None,
        Err(e) => return Err(e),
    };
    b.ensure_search_active()?;
    b.database()?.save_metadata_cache(
        "potatovn",
        &key,
        Some(&serde_json::to_string(&Receipt { path: path.clone() }).unwrap()),
        "success",
        None,
        &now(),
    )?;
    Ok(path.map(|path| showroom_art::Artwork {
        path,
        provider: "potatovn".into(),
        source_url: url,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_missing_banners_are_negative_cached_and_explicit_refresh_can_retry() {
        let root = std::env::temp_dir().join(id());
        let b = Backend::open(root.clone()).unwrap();
        assert!(fetch_with(&b, "v31813", false, |_, _| Err(ServiceError(
            ErrorCode::NotFound,
            "missing"
        )))
        .unwrap()
        .is_none());
        assert!(fetch_with(&b, "v31813", false, |_, _| panic!(
            "negative cache must avoid requests"
        ))
        .unwrap()
        .is_none());
        assert!(fetch_with(&b, "v31813", true, |_, _| Err(ServiceError(
            ErrorCode::NetworkUnavailable,
            "offline"
        )))
        .is_err());
        for _ in 0..2 {
            assert!(fetch_with(&b, "v17", false, |_, _| Err(ServiceError(
                ErrorCode::NetworkUnavailable,
                "403"
            )))
            .is_err());
        }
        assert!(b
            .database()
            .unwrap()
            .metadata_cache_response("potatovn", "potatovn-banner:v1:v17")
            .unwrap()
            .is_none());
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn banner_urls_accept_only_canonical_vndb_ids_and_the_exact_public_host() {
        assert_eq!(
            banner_url("v31813").as_deref(),
            Some("https://statics.potatovn.net/banner/v31813.png")
        );
        assert!(trusted_image(&banner_url("v31813").unwrap()));
        for value in ["31813", "r31813", "v0", "v01", "v1/../../secret", "v1?x=1"] {
            assert!(banner_url(value).is_none());
        }
        for value in [
            "http://statics.potatovn.net/banner/v1.png",
            "https://statics.potatovn.net.evil/banner/v1.png",
            "https://statics.potatovn.net/banner/v1.png?x=1",
            "https://statics.potatovn.net/banner/v1.png#x",
        ] {
            assert!(!trusted_image(value));
        }
    }
    #[test]
    #[ignore = "requires the public PotatoVN image CDN; writes only a temporary library"]
    fn live_banner_download_and_offline_reuse() {
        let root = std::env::temp_dir().join(format!("potatovn-live-{}", id()));
        let b = Backend::open(root.clone()).unwrap();
        let scope = metadata_sources::source_scope(&b, "potatovn").unwrap();
        let result = fetch(&scope, "v31813", true).map(|art| {
            let art = art.expect("banner");
            assert!(showroom_art::usable(&b, &art.path));
            assert_eq!(
                fetch_with(&b, "v31813", false, |_, _| panic!("cache miss"))
                    .unwrap()
                    .unwrap()
                    .path,
                art.path
            );
        });
        drop(scope);
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
        result.unwrap();
    }
}
