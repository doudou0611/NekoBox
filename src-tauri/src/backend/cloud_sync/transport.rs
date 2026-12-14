//! Object storage used by cloud sync.
//!
//! Sync snapshots and cover attachments are immutable objects. The transport
//! deliberately accepts a narrow set of safe object names so callers cannot
//! turn this into a general-purpose filesystem client.

use super::super::{invalid, ErrorCode, Result, ServiceError};
use chrono::Utc;
use quick_xml::{events::Event, Reader};
use reqwest::{
    blocking::{Client, RequestBuilder, Response},
    header::{AUTHORIZATION, HOST},
    Method, StatusCode, Url,
};
use ring::hmac;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    io::Read,
    time::{Duration, Instant},
};

mod transfer;
pub(super) use transfer::file_hash;

const SNAPSHOT_LIMIT: u64 = 64 * 1024 * 1024;
const LIST_LIMIT: u64 = 4 * 1024 * 1024;
const MAX_LIST_PAGES: usize = 1024;
const MAX_LIST_ITEMS: usize = 100_000;
const MAX_CONTINUATION_TOKEN: usize = 8 * 1024;
const MAX_RATE_LIMIT_RETRIES: u32 = 3;
const MAX_RATE_LIMIT_WAIT: Duration = Duration::from_secs(30);
const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn default_prefix() -> String {
    "nekobox-sync".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageConfig {
    pub provider: String,
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    #[serde(default = "default_prefix")]
    pub prefix: String,
    pub access_key_id: String,
    pub username: String,
    #[serde(default)]
    pub path_style: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Provider {
    S3,
    WebDav,
}

pub struct Storage {
    provider: Provider,
    client: Client,
    pub(super) endpoint: Url,
    webdav_collection: Option<Url>,
    bucket: String,
    region: String,
    prefix: String,
    prefix_segments: Vec<String>,
    access_key_id: String,
    username: String,
    secret: String,
    path_style: bool,
}

impl Storage {
    pub(super) fn sibling(&self, config: &StorageConfig) -> Result<Self> {
        Self::new(config, &self.secret)
    }

    pub fn new(config: &StorageConfig, secret: &str) -> super::super::Result<Self> {
        let provider = match config.provider.trim().to_ascii_lowercase().as_str() {
            "r2" | "s3" => Provider::S3,
            "webdav" => Provider::WebDav,
            _ => return Err(invalid("云同步存储类型无效。")),
        };
        let endpoint_text = config.endpoint.trim();
        if endpoint_text.len() > 4096 {
            return Err(invalid("云同步服务地址无效。"));
        }
        let mut endpoint = parse_endpoint(endpoint_text, provider == Provider::WebDav)?;
        let prefix_segments = parse_prefix(&config.prefix)?;
        let prefix = prefix_segments.join("/");

        let (bucket, region, access_key_id, username, webdav_collection) = match provider {
            Provider::S3 => {
                let bucket = config.bucket.trim().to_ascii_lowercase();
                if !valid_bucket(&bucket) {
                    return Err(invalid("云同步存储桶名称无效。"));
                }
                if config.access_key_id.trim().is_empty() || secret.is_empty() {
                    return Err(invalid("云同步访问凭据无效。"));
                }
                let region = if config.provider.trim().eq_ignore_ascii_case("r2") {
                    if !config.region.trim().is_empty()
                        && !config.region.trim().eq_ignore_ascii_case("auto")
                    {
                        return Err(invalid("R2 区域必须设置为 auto。"));
                    }
                    "auto".into()
                } else {
                    let region = config.region.trim().to_ascii_lowercase();
                    if region.is_empty()
                        || region.len() > 64
                        || !region
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                    {
                        return Err(invalid("S3 区域无效。"));
                    }
                    region
                };
                if !config.path_style && endpoint.host_str().is_some_and(is_ip_host) {
                    return Err(invalid("IP 地址端点必须使用 path-style。"));
                }
                endpoint.set_path("/");
                (
                    bucket,
                    region,
                    config.access_key_id.trim().to_owned(),
                    String::new(),
                    None,
                )
            }
            Provider::WebDav => {
                if !config.username.is_empty() && secret.is_empty() {
                    return Err(invalid("填写 WebDAV 用户名时必须同时提供密码。"));
                }
                ensure_trailing_slash(&mut endpoint)?;
                let mut collection = endpoint.clone();
                for segment in &prefix_segments {
                    collection
                        .path_segments_mut()
                        .map_err(|_| invalid("WebDAV 服务地址无效。"))?
                        .pop_if_empty()
                        .push(segment)
                        .push("");
                }
                (
                    String::new(),
                    String::new(),
                    String::new(),
                    config.username.clone(),
                    Some(collection),
                )
            }
        };

        let client = super::super::network::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(120))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| invalid("云同步连接初始化失败。"))?;

        Ok(Self {
            provider,
            client,
            endpoint,
            webdav_collection,
            bucket,
            region,
            prefix,
            prefix_segments,
            access_key_id,
            username,
            secret: secret.to_owned(),
            path_style: config.path_style,
        })
    }

    pub fn list(&self) -> Result<Vec<String>> {
        match self.provider {
            Provider::S3 => self.list_s3(),
            Provider::WebDav => self.list_webdav(),
        }
    }

    pub fn get(&self, name: &str) -> Result<Vec<u8>> {
        validate_object_name(name)?;
        match self.provider {
            Provider::S3 => self.get_s3(name),
            Provider::WebDav => self.get_webdav(name),
        }
    }

    pub fn put(&self, name: &str, bytes: Vec<u8>) -> Result<()> {
        validate_object_name(name)?;
        match self.provider {
            Provider::S3 => self.put_s3(name, bytes),
            Provider::WebDav => self.put_webdav(name, bytes),
        }
    }

    pub fn delete(&self, name: &str) -> Result<()> {
        validate_object_name(name)?;
        match self.provider {
            Provider::S3 => self.delete_s3(name),
            Provider::WebDav => self.delete_webdav(name),
        }
    }

    pub fn test(&self) -> Result<()> {
        let bytes = uuid::Uuid::new_v4().into_bytes();
        self.test_object(format!(".probe-{}", uuid::Uuid::new_v4()), bytes.to_vec())?;
        self.test_object(format!("cover-{}.png", sha256_hex(&bytes)), bytes.to_vec())
    }

    fn test_object(&self, name: String, value: Vec<u8>) -> Result<()> {
        if let Err(error) = self.put(&name, value.clone()) {
            let _ = self.delete(&name);
            return Err(error);
        }
        let read = self.get(&name);
        let cleanup = self.delete(&name);
        cleanup.map_err(|_| sync_error("云同步测试临时对象无法清理。"))?;
        let received = read.map_err(|_| sync_error("云同步读写测试失败。"))?;
        if received != value {
            return Err(sync_error("云同步读写测试失败。"));
        }
        Ok(())
    }

    fn list_s3(&self) -> Result<Vec<String>> {
        let list_prefix = format!("{}/", self.prefix);
        let mut continuation: Option<String> = None;
        let mut seen_tokens = BTreeSet::new();
        let mut names = BTreeSet::new();

        for _ in 0..MAX_LIST_PAGES {
            let mut params = vec![
                ("delimiter", "/"),
                ("list-type", "2"),
                ("prefix", list_prefix.as_str()),
            ];
            if let Some(token) = continuation.as_deref() {
                params.push(("continuation-token", token));
            }
            // ListObjectsV2 is a bucket-level request. The prefix belongs in
            // the query string, not at the end of the request path.
            let (url, canonical_uri) = self.s3_url("", &params)?;
            let response = send_with_transient_retry(|| {
                self.signed_s3_request(Method::GET, &url, &canonical_uri, EMPTY_SHA256, 25)
            })?;
            require_status(response.status(), "云同步列表请求失败。")?;
            let body = bounded(response, LIST_LIMIT)?;
            let page = parse_s3_list_page(&body)?;
            for key in page.keys {
                let Some(name) = key.strip_prefix(&list_prefix) else {
                    continue;
                };
                if !name.contains('/') && is_snapshot_name(name) {
                    names.insert(name.to_owned());
                    if names.len() > MAX_LIST_ITEMS {
                        return Err(response_error("云同步列表超过大小限制。"));
                    }
                }
            }
            if !page.truncated {
                return Ok(names.into_iter().collect());
            }
            let token = page
                .next_token
                .filter(|value| !value.is_empty() && value.len() <= MAX_CONTINUATION_TOKEN)
                .ok_or_else(|| response_error("云同步列表响应无效。"))?;
            if !seen_tokens.insert(token.clone()) {
                return Err(response_error("云同步列表响应无效。"));
            }
            continuation = Some(token);
        }
        Err(response_error("云同步列表超过大小限制。"))
    }

    fn get_s3(&self, name: &str) -> Result<Vec<u8>> {
        let key = self.s3_key(name);
        let (url, canonical_uri) = self.s3_url(&key, &[])?;
        let response = self
            .signed_s3_request(Method::GET, &url, &canonical_uri, EMPTY_SHA256, 75)?
            .send()
            .map_err(|_| network_error())?;
        require_object_status(response.status())?;
        bounded(response, SNAPSHOT_LIMIT)
    }

    fn put_s3(&self, name: &str, bytes: Vec<u8>) -> Result<()> {
        let key = self.s3_key(name);
        let response = send_with_transient_retry(|| {
            let (url, canonical_uri) = self.s3_url(&key, &[])?;
            let payload_hash = sha256_hex(&bytes);
            Ok(self
                .signed_s3_request(Method::PUT, &url, &canonical_uri, &payload_hash, 120)?
                .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
                .body(bytes.clone()))
        })?;
        require_status(response.status(), "云同步上传失败。")
    }

    fn delete_s3(&self, name: &str) -> Result<()> {
        let key = self.s3_key(name);
        let (url, canonical_uri) = self.s3_url(&key, &[])?;
        let response = self
            .signed_s3_request(Method::DELETE, &url, &canonical_uri, EMPTY_SHA256, 30)?
            .send()
            .map_err(|_| network_error())?;
        if response.status() == StatusCode::NOT_FOUND || response.status().is_success() {
            Ok(())
        } else {
            Err(status_error(response.status()))
        }
    }

    fn s3_key(&self, name: &str) -> String {
        format!("{}/{}", self.prefix, name)
    }

    fn s3_url(&self, key: &str, params: &[(&str, &str)]) -> Result<(Url, String)> {
        let mut url = self.endpoint.clone();
        if !self.path_style {
            let host = url
                .host_str()
                .ok_or_else(|| invalid("云同步服务地址无效。"))?;
            let virtual_host = format!("{}.{}", self.bucket, host);
            url.set_host(Some(&virtual_host))
                .map_err(|_| invalid("云同步服务地址无效。"))?;
        }
        let canonical_uri = if self.path_style {
            if key.is_empty() {
                format!("/{}", uri_encode(&self.bucket, true))
            } else {
                format!(
                    "/{}/{}",
                    uri_encode(&self.bucket, true),
                    uri_encode(key, false)
                )
            }
        } else if key.is_empty() {
            "/".into()
        } else {
            format!("/{}", uri_encode(key, false))
        };
        // A single canonical path is used for both the request target and
        // SigV4, including non-ASCII, spaces and AWS-reserved ASCII bytes.
        url.set_path(&canonical_uri);
        let query = canonical_query(params);
        if !query.is_empty() {
            url.set_query(Some(&query));
        }
        Ok((url, canonical_uri))
    }

    fn signed_s3_request(
        &self,
        method: Method,
        url: &Url,
        canonical_uri: &str,
        payload_hash: &str,
        timeout_seconds: u64,
    ) -> Result<RequestBuilder> {
        let timestamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let host = authority(url)?;
        let authorization = sigv4_authorization(
            &self.access_key_id,
            &self.secret,
            &self.region,
            &timestamp,
            method.as_str(),
            canonical_uri,
            url.query().unwrap_or(""),
            &host,
            payload_hash,
        );
        Ok(self
            .client
            .request(method, url.clone())
            .timeout(Duration::from_secs(timeout_seconds))
            .header(HOST, host)
            .header("x-amz-content-sha256", payload_hash)
            .header("x-amz-date", timestamp)
            .header(AUTHORIZATION, authorization))
    }

    fn list_webdav(&self) -> Result<Vec<String>> {
        self.ensure_webdav_collection()?;
        let collection = self
            .webdav_collection
            .as_ref()
            .ok_or_else(|| invalid("WebDAV 服务地址无效。"))?;
        let body = concat!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>",
            "<d:propfind xmlns:d=\"DAV:\"><d:prop><d:resourcetype/></d:prop></d:propfind>"
        );
        let response = send_with_transient_retry(|| {
            Ok(self
                .webdav_request(
                    Method::from_bytes(b"PROPFIND").expect("static method"),
                    collection.clone(),
                    30,
                )?
                .header("Depth", "1")
                .header("Content-Type", "application/xml; charset=utf-8")
                .body(body))
        })?;
        require_status(response.status(), "WebDAV 列表请求失败。")?;
        let body = bounded(response, LIST_LIMIT)?;
        parse_webdav_list(&body, collection)
    }

    fn get_webdav(&self, name: &str) -> Result<Vec<u8>> {
        self.ensure_webdav_collection()?;
        let url = self.webdav_object_url(name)?;
        let response = self
            .webdav_request(Method::GET, url, 75)?
            .send()
            .map_err(|_| network_error())?;
        require_object_status(response.status())?;
        bounded(response, SNAPSHOT_LIMIT)
    }

    fn put_webdav(&self, name: &str, bytes: Vec<u8>) -> Result<()> {
        self.ensure_webdav_collection()?;
        let destination = self.webdav_object_url(name)?;
        let temporary_name = format!(".upload-{}", uuid::Uuid::new_v4());
        let temporary = self
            .webdav_collection
            .as_ref()
            .ok_or_else(|| invalid("WebDAV 服务地址无效。"))?
            .join(&temporary_name)
            .map_err(|_| invalid("WebDAV 临时对象地址无效。"))?;
        let result = (|| {
            let response = send_with_transient_retry(|| {
                Ok(self
                    .webdav_request(Method::PUT, temporary.clone(), 120)?
                    .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
                    .body(bytes.clone()))
            })?;
            require_status(response.status(), "WebDAV 临时对象上传失败。")?;

            let moved = send_with_rate_limit_retry(|| {
                Ok(self
                    .webdav_request(
                        Method::from_bytes(b"MOVE").expect("static method"),
                        temporary.clone(),
                        60,
                    )?
                    .header("Destination", destination.as_str())
                    .header("Overwrite", "T"))
            })?;
            if moved.status().is_success() {
                Ok(())
            } else {
                Err(webdav_move_error(moved.status()))
            }
        })();
        if result.is_err() {
            let _ = self.delete_webdav_url(&temporary, 30);
        }
        result
    }

    fn delete_webdav(&self, name: &str) -> Result<()> {
        self.ensure_webdav_collection()?;
        let url = self.webdav_object_url(name)?;
        self.delete_webdav_url(&url, 30)
    }

    fn delete_webdav_url(&self, url: &Url, timeout_seconds: u64) -> Result<()> {
        let response = self
            .webdav_request(Method::DELETE, url.clone(), timeout_seconds)?
            .send()
            .map_err(|_| network_error())?;
        if response.status() == StatusCode::NOT_FOUND || response.status().is_success() {
            Ok(())
        } else {
            Err(status_error(response.status()))
        }
    }

    fn ensure_webdav_collection(&self) -> Result<()> {
        let mut current = self.endpoint.clone();
        for segment in &self.prefix_segments {
            current
                .path_segments_mut()
                .map_err(|_| invalid("WebDAV 服务地址无效。"))?
                .pop_if_empty()
                .push(segment)
                .push("");
            let response = send_with_transient_retry(|| {
                self.webdav_request(
                    Method::from_bytes(b"MKCOL").expect("static method"),
                    current.clone(),
                    30,
                )
            })?;
            if !response.status().is_success()
                && response.status() != StatusCode::METHOD_NOT_ALLOWED
            {
                return Err(status_error(response.status()));
            }
        }
        Ok(())
    }

    fn webdav_object_url(&self, name: &str) -> Result<Url> {
        self.webdav_collection
            .as_ref()
            .ok_or_else(|| invalid("WebDAV 服务地址无效。"))?
            .join(name)
            .map_err(|_| invalid("WebDAV 对象地址无效。"))
    }

    fn webdav_request(
        &self,
        method: Method,
        url: Url,
        timeout_seconds: u64,
    ) -> Result<RequestBuilder> {
        let request = self
            .client
            .request(method, url)
            .timeout(Duration::from_secs(timeout_seconds));
        if self.username.is_empty() {
            Ok(request)
        } else {
            Ok(request.basic_auth(&self.username, Some(&self.secret)))
        }
    }
}

fn parse_endpoint(value: &str, allow_path: bool) -> Result<Url> {
    let url = Url::parse(value).map_err(|_| invalid("云同步服务地址无效。"))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || (!allow_path && url.path() != "/")
    {
        return Err(invalid("云同步服务地址无效。"));
    }
    super::super::network::require_secure_storage(&url)?;
    Ok(url)
}

fn ensure_trailing_slash(url: &mut Url) -> Result<()> {
    if !url.path().ends_with('/') {
        url.path_segments_mut()
            .map_err(|_| invalid("WebDAV 服务地址无效。"))?
            .push("");
    }
    Ok(())
}

fn parse_prefix(value: &str) -> Result<Vec<String>> {
    let value = value.trim();
    let trimmed = value.trim_matches('/');
    if trimmed.is_empty() {
        return Ok(default_prefix()
            .split('/')
            .map(str::to_owned)
            .collect::<Vec<_>>());
    }
    if value.len() > 1024
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch == '\\' || ch == '\0')
    {
        return Err(invalid("云同步目录前缀无效。"));
    }
    let segments = trimmed.split('/').map(str::to_owned).collect::<Vec<_>>();
    if segments
        .iter()
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(invalid("云同步目录前缀无效。"));
    }
    Ok(segments)
}

fn valid_bucket(value: &str) -> bool {
    (3..=63).contains(&value.len())
        && !value.starts_with('.')
        && !value.ends_with('.')
        && !value.contains("..")
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
}

fn is_ip_host(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_ok()
        || host
            .strip_prefix('[')
            .and_then(|value| value.strip_suffix(']'))
            .is_some_and(|value| value.parse::<std::net::IpAddr>().is_ok())
}

fn validate_object_name(name: &str) -> Result<()> {
    if is_snapshot_name(name)
        || is_cover_name(name)
        || is_supplemental_asset_name(name)
        || is_probe_name(name)
    {
        Ok(())
    } else {
        Err(invalid("云同步对象名称无效。"))
    }
}

fn is_snapshot_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".json") else {
        return false;
    };
    canonical_uuid(stem)
        || stem.strip_suffix(".v3").is_some_and(canonical_uuid)
        || stem
            .strip_suffix(&format!(
                ".{}",
                crate::database::supplemental_sync::EXTENSION_SUFFIX
            ))
            .is_some_and(canonical_uuid)
}

fn is_probe_name(name: &str) -> bool {
    name.strip_prefix(".probe-").is_some_and(canonical_uuid)
}

fn is_cover_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("cover-") else {
        return false;
    };
    let Some((hash, extension)) = rest.rsplit_once('.') else {
        return false;
    };
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && matches!(extension, "jpg" | "png" | "webp" | "gif")
}

fn is_supplemental_asset_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("supplemental-") else {
        return false;
    };
    let Some((hash, extension)) = rest.rsplit_once('.') else {
        return false;
    };
    hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && matches!(extension, "jpg" | "png" | "webp" | "gif")
}

fn canonical_uuid(value: &str) -> bool {
    value.len() == 36 && value == value.to_ascii_lowercase() && uuid::Uuid::parse_str(value).is_ok()
}

fn parse_s3_list_page(body: &[u8]) -> Result<S3ListPage> {
    let mut reader = Reader::from_reader(body);
    let mut keys = Vec::new();
    let mut in_contents = false;
    let mut truncated = false;
    let mut next_token = None;
    loop {
        match reader
            .read_event()
            .map_err(|_| response_error("云同步列表响应无效。"))?
        {
            Event::Start(element) => match element.local_name().as_ref() {
                "Contents" => in_contents = true,
                "Key" if in_contents => {
                    let value = xml_text(&mut reader, &element)?;
                    keys.push(value);
                }
                "IsTruncated" => {
                    truncated = xml_text(&mut reader, &element)?.eq_ignore_ascii_case("true");
                }
                "NextContinuationToken" => {
                    next_token = Some(xml_text(&mut reader, &element)?);
                }
                _ => {}
            },
            Event::Empty(element) if element.local_name().as_ref() == "Contents" => {
                in_contents = false;
            }
            Event::End(element) if element.local_name().as_ref() == "Contents" => {
                in_contents = false;
            }
            Event::DocType(_) => {
                return Err(response_error("云同步列表响应无效。"));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(S3ListPage {
        keys,
        truncated,
        next_token,
    })
}

fn parse_webdav_list(body: &[u8], collection: &Url) -> Result<Vec<String>> {
    let mut reader = Reader::from_reader(body);
    let mut names = BTreeSet::new();
    loop {
        match reader
            .read_event()
            .map_err(|_| response_error("WebDAV 列表响应无效。"))?
        {
            Event::Start(element) if element.local_name().as_ref() == "href" => {
                let href = xml_text(&mut reader, &element)?;
                if href.len() > 8192 {
                    return Err(response_error("WebDAV 列表响应无效。"));
                }
                let remote = collection
                    .join(href.trim())
                    .map_err(|_| response_error("WebDAV 列表响应无效。"))?;
                if remote.origin() != collection.origin()
                    || !remote.username().is_empty()
                    || remote.password().is_some()
                    || remote.query().is_some()
                    || remote.fragment().is_some()
                {
                    continue;
                }
                let Some(base_segments) = collection.path_segments() else {
                    return Err(response_error("WebDAV 列表响应无效。"));
                };
                let base_segments = base_segments.collect::<Vec<_>>();
                let mut base = base_segments;
                if base.last() == Some(&"") {
                    base.pop();
                }
                let Some(remote_segments) = remote.path_segments() else {
                    continue;
                };
                let remote_segments = remote_segments.collect::<Vec<_>>();
                if remote_segments.len() != base.len() + 1 || remote_segments[..base.len()] != base
                {
                    continue;
                }
                let Some(name) = percent_decode(remote_segments[base.len()]) else {
                    continue;
                };
                if !name.contains('/') && is_snapshot_name(&name) {
                    names.insert(name);
                    if names.len() > MAX_LIST_ITEMS {
                        return Err(response_error("WebDAV 列表超过大小限制。"));
                    }
                }
            }
            Event::DocType(_) => {
                return Err(response_error("WebDAV 列表响应无效。"));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(names.into_iter().collect())
}

fn xml_text(
    reader: &mut Reader<&[u8]>,
    element: &quick_xml::events::BytesStart<'_>,
) -> Result<String> {
    let text = reader
        .read_text(element.name())
        .map_err(|_| response_error("云同步 XML 响应无效。"))?;
    quick_xml::escape::unescape(&text)
        .map(|value| value.into_owned())
        .map_err(|_| response_error("云同步 XML 响应无效。"))
}

fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return None;
            }
            let high = hex_value(bytes[index + 1])?;
            let low = hex_value(bytes[index + 2])?;
            output.push((high << 4) | low);
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).ok()
}

fn hex_value(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

fn bounded(response: Response, limit: u64) -> Result<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|content_length| content_length > limit)
    {
        return Err(response_error("云同步响应超过大小限制。"));
    }
    let mut bytes = Vec::new();
    response
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| response_error("云同步响应读取失败。"))?;
    if bytes.len() as u64 > limit {
        return Err(response_error("云同步响应超过大小限制。"));
    }
    Ok(bytes)
}

fn require_status(status: StatusCode, message: &'static str) -> Result<()> {
    if status.is_success() {
        Ok(())
    } else if matches!(
        status,
        StatusCode::UNAUTHORIZED
            | StatusCode::FORBIDDEN
            | StatusCode::NOT_FOUND
            | StatusCode::TOO_MANY_REQUESTS
    ) {
        Err(status_error(status))
    } else {
        Err(ServiceError(ErrorCode::NetworkUnavailable, message))
    }
}

fn require_object_status(status: StatusCode) -> Result<()> {
    if status == StatusCode::OK {
        Ok(())
    } else if status == StatusCode::NOT_FOUND {
        Err(ServiceError(ErrorCode::NotFound, "云端同步文件不存在。"))
    } else {
        Err(status_error(status))
    }
}

fn status_error(status: StatusCode) -> ServiceError {
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        ServiceError(
            ErrorCode::PermissionDenied,
            "云同步服务认证失败，请检查账号和权限。",
        )
    } else if status == StatusCode::NOT_FOUND {
        ServiceError(ErrorCode::NotFound, "云端同步文件不存在。")
    } else if status == StatusCode::TOO_MANY_REQUESTS {
        ServiceError(
            ErrorCode::RateLimited,
            "云同步服务请求过于频繁，请稍后重试。",
        )
    } else {
        ServiceError(
            ErrorCode::NetworkUnavailable,
            "云同步服务返回错误，请检查配置和网络。",
        )
    }
}

fn webdav_move_error(status: StatusCode) -> ServiceError {
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        ServiceError(
            ErrorCode::PermissionDenied,
            "WebDAV 拒绝原子发布，请检查账号是否允许 MOVE 和覆盖目标对象。",
        )
    } else if status == StatusCode::TOO_MANY_REQUESTS {
        ServiceError(
            ErrorCode::RateLimited,
            "WebDAV 原子发布请求过于频繁，请稍后重试。",
        )
    } else if status.is_server_error() && status != StatusCode::NOT_IMPLEMENTED {
        ServiceError(
            ErrorCode::NetworkUnavailable,
            "WebDAV 原子发布暂时失败，请重试该文件。",
        )
    } else {
        ServiceError(
            ErrorCode::InvalidResponse,
            "WebDAV 临时对象无法原子发布，服务可能不支持 MOVE 或覆盖目标对象。",
        )
    }
}

fn send_with_rate_limit_retry(build: impl FnMut() -> Result<RequestBuilder>) -> Result<Response> {
    send_with_retry(build, false)
}

fn send_with_transient_retry(build: impl FnMut() -> Result<RequestBuilder>) -> Result<Response> {
    send_with_retry(build, true)
}

fn send_with_retry(
    mut build: impl FnMut() -> Result<RequestBuilder>,
    retry_transient: bool,
) -> Result<Response> {
    let deadline = Instant::now() + MAX_RATE_LIMIT_WAIT;
    for attempt in 0..=MAX_RATE_LIMIT_RETRIES {
        let result = build()?.send();
        let transient = match &result {
            Ok(response) => {
                response.status() == StatusCode::TOO_MANY_REQUESTS
                    || retry_transient
                        && (response.status() == StatusCode::REQUEST_TIMEOUT
                            || response.status().is_server_error())
            }
            Err(_) => retry_transient,
        };
        if !transient || attempt == MAX_RATE_LIMIT_RETRIES {
            return result.map_err(|_| network_error());
        }
        let delay = result
            .as_ref()
            .ok()
            .and_then(super::super::http_retry::retry_after)
            .unwrap_or_else(|| Duration::from_secs(1u64 << attempt));
        if delay > deadline.saturating_duration_since(Instant::now()) {
            return result.map_err(|_| network_error());
        }
        drop(result);
        std::thread::sleep(delay);
    }
    unreachable!("bounded rate-limit retries always return")
}

fn network_error() -> ServiceError {
    ServiceError(
        ErrorCode::NetworkUnavailable,
        "云同步网络请求失败，请检查地址、代理和网络。",
    )
}

fn response_error(message: &'static str) -> ServiceError {
    ServiceError(ErrorCode::InvalidResponse, message)
}

fn sync_error(message: &'static str) -> ServiceError {
    ServiceError(ErrorCode::NetworkUnavailable, message)
}

fn canonical_query(params: &[(&str, &str)]) -> String {
    let mut encoded = params
        .iter()
        .map(|(key, value)| (uri_encode(key, true), uri_encode(value, true)))
        .collect::<Vec<_>>();
    encoded.sort();
    encoded
        .into_iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("&")
}

fn uri_encode(value: &str, encode_slash: bool) -> String {
    let mut output = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_' | b'.' | b'~')
            || (!encode_slash && byte == b'/')
        {
            output.push(byte as char);
        } else {
            use std::fmt::Write;
            write!(&mut output, "%{byte:02X}").expect("writing to String");
        }
    }
    output
}

fn authority(url: &Url) -> Result<String> {
    let mut host = url
        .host_str()
        .ok_or_else(|| invalid("云同步服务地址无效。"))?
        .to_owned();
    if host.contains(':') && !host.starts_with('[') {
        host = format!("[{host}]");
    }
    if let Some(port) = url.port() {
        host.push(':');
        host.push_str(&port.to_string());
    }
    Ok(host)
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        write!(&mut output, "{byte:02x}").expect("writing to String");
    }
    output
}

fn hmac_sha256(key: &[u8], value: &[u8]) -> Vec<u8> {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key);
    hmac::sign(&key, value).as_ref().to_vec()
}

fn aws_signing_key(secret: &str, date: &str, region: &str, service: &str) -> Vec<u8> {
    let date_key = hmac_sha256(format!("AWS4{secret}").as_bytes(), date.as_bytes());
    let region_key = hmac_sha256(&date_key, region.as_bytes());
    let service_key = hmac_sha256(&region_key, service.as_bytes());
    hmac_sha256(&service_key, b"aws4_request")
}

#[allow(clippy::too_many_arguments)]
fn sigv4_authorization(
    access_key_id: &str,
    secret: &str,
    region: &str,
    timestamp: &str,
    method: &str,
    canonical_uri: &str,
    canonical_query: &str,
    host: &str,
    payload_hash: &str,
) -> String {
    let date = timestamp.get(..8).unwrap_or(timestamp);
    let canonical_headers =
        format!("host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{timestamp}\n");
    let signed_headers = "host;x-amz-content-sha256;x-amz-date";
    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let scope = format!("{date}/{region}/s3/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{timestamp}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let signing_key = aws_signing_key(secret, date, region, "s3");
    let signature = hex(&hmac_sha256(&signing_key, string_to_sign.as_bytes()));
    format!(
        "AWS4-HMAC-SHA256 Credential={access_key_id}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
    )
}

struct S3ListPage {
    keys: Vec<String>,
    truncated: bool,
    next_token: Option<String>,
}

#[cfg(test)]
#[path = "transport_tests.rs"]
mod tests;
