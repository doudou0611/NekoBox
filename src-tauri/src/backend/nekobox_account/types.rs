use nekobox_account_sync_core::Record;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub endpoint: String,
    pub automatic: bool,
    pub device_name: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            automatic: true,
            device_name: "这台电脑".into(),
        }
    }
}

impl Config {
    pub(crate) fn normalized(mut self) -> crate::backend::Result<Self> {
        self.endpoint = if self.endpoint.trim().is_empty() {
            String::new()
        } else {
            normalize_endpoint(&self.endpoint)?
        };
        self.device_name = self.device_name.trim().to_owned();
        if self.device_name.is_empty()
            || self.device_name.chars().count() > 128
            || self.device_name.contains(['\r', '\n'])
        {
            return Err(crate::backend::invalid(
                "同步设备名称需要为 1～128 个字符。",
            ));
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserProfile {
    pub id: String,
    pub username: String,
    #[serde(default)]
    pub display_name: String,
    pub avatar_asset_id: Option<String>,
    pub role: String,
    pub status: String,
    pub quota_bytes: u64,
    pub used_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageStatus {
    pub quota_bytes: u64,
    pub used_bytes: u64,
    #[serde(default)]
    pub reserved_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncStatusView {
    pub phase: String,
    pub running: bool,
    pub last_sync_at: Option<String>,
    pub last_applied_at: Option<String>,
    pub error: Option<String>,
    pub pending_uploads: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusView {
    pub config: Config,
    pub user: Option<UserProfile>,
    pub status: SyncStatusView,
    pub storage: Option<StorageStatus>,
    pub requires_reconcile: bool,
    pub avatar_path: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReconcileMode {
    Local,
    Cloud,
    Merge,
}

impl ReconcileMode {
    pub(crate) fn parse(value: &str) -> crate::backend::Result<Self> {
        match value {
            "local" => Ok(Self::Local),
            "cloud" => Ok(Self::Cloud),
            "merge" => Ok(Self::Merge),
            _ => Err(crate::backend::invalid(
                "首次同步方式必须是 local、cloud 或 merge。",
            )),
        }
    }

    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Cloud => "cloud",
            Self::Merge => "merge",
        }
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct AuthRequest {
    pub endpoint: String,
    pub username: String,
    pub password: String,
    pub device_name: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct AuthBody<'a> {
    pub device_id: String,
    pub username: &'a str,
    pub password: &'a str,
    pub device_name: &'a str,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TokenResponse {
    pub access_token: String,
    pub refresh_token: String,
    #[serde(default)]
    pub user: Option<UserProfile>,
}

#[derive(Debug, Serialize)]
pub(crate) struct RefreshBody<'a> {
    pub refresh_token: &'a str,
}

#[derive(Debug, Serialize)]
pub(crate) struct ChangeCredentialsBody<'a> {
    pub old_password: &'a str,
    pub new_password: &'a str,
}

#[derive(Debug, Serialize)]
pub(crate) struct ProfilePatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_asset_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct PushResponse {
    pub generation: u64,
    pub seq: u64,
    #[serde(default)]
    pub acknowledged: Vec<String>,
    #[serde(default)]
    pub records: Vec<Record>,
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ChangesResponse {
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
    pub generation: u64,
    pub until_seq: u64,
    pub next_seq: u64,
    pub has_more: bool,
    #[serde(default)]
    pub changes: Vec<Change>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Change {
    pub seq: u64,
    pub record: Record,
}

#[derive(Debug, Deserialize)]
pub(crate) struct BootstrapResponse {
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
    pub generation: u64,
    pub seq: u64,
    #[serde(default)]
    pub records: Vec<Record>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct AssetUploadReservation {
    #[serde(alias = "reservation_id")]
    pub upload_id: String,
    #[serde(default)]
    pub asset_id: Option<String>,
    #[serde(default)]
    pub upload_url: Option<String>,
    #[serde(default)]
    #[serde(alias = "required_headers")]
    pub headers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct AssetUploadComplete {
    #[serde(alias = "id")]
    pub asset_id: String,
    pub sha256: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct AssetDownload {
    #[serde(alias = "id")]
    pub asset_id: String,
    pub download_url: String,
    pub sha256: String,
    pub size_bytes: u64,
    #[serde(default)]
    #[serde(alias = "content_type")]
    pub media_type: Option<String>,
}

pub(crate) fn preview_body(
    mode: ReconcileMode,
    _generation: Option<u64>,
    _device_id: &str,
    records: &[Record],
) -> Value {
    serde_json::json!({"mode":mode.as_str(),"records":records})
}
pub(crate) fn reconcile_body(_mode: ReconcileMode, preview_id: &str) -> Value {
    serde_json::json!({"preview_id":preview_id,"confirm":true})
}
pub(crate) fn upload_reservation_body(
    _filename: &str,
    media_type: &str,
    sha256: &str,
    size_bytes: u64,
) -> Value {
    serde_json::json!({"content_type":media_type,"sha256":sha256,"size_bytes":size_bytes,"category":"cover"})
}
pub(crate) fn upload_complete_body(sha256: &str, size_bytes: u64, media_type: &str) -> Value {
    serde_json::json!({"sha256":sha256,"size_bytes":size_bytes,"content_type":media_type})
}

fn normalize_endpoint(raw: &str) -> crate::backend::Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err(crate::backend::invalid("NekoBox 账号服务地址无效。"));
    }
    let mut url = reqwest::Url::parse(trimmed)
        .map_err(|_| crate::backend::invalid("NekoBox 账号服务地址无效。"))?;
    let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "::1"));
    if (url.scheme() != "https" && !(url.scheme() == "http" && loopback))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(crate::backend::invalid(
            "NekoBox 账号服务必须使用 HTTPS；本机测试仅允许回环地址使用 HTTP。",
        ));
    }
    let path = url.path().trim_end_matches('/').to_owned();
    let path = if path.ends_with("/api/v1") {
        path
    } else if path.is_empty() {
        "/api/v1".into()
    } else {
        format!("{path}/api/v1")
    };
    url.set_path(&path);
    Ok(url.to_string().trim_end_matches('/').to_owned())
}
