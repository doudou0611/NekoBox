use super::mapping::read_profile;
use super::types::{
    AuthBody, ChangeCredentialsBody, Config, ProfilePatch, RefreshBody, StorageStatus,
    TokenResponse, UserProfile,
};
use crate::backend::{credential::Vault, invalid, permission, Backend, Result, ServiceError};
use crate::database::hosted_sync::{CONFIG_KEY, PROFILE_KEY, STORAGE_KEY};
use crate::domain::protocol::ErrorCode;
use reqwest::{
    blocking::{Client, Response},
    header::{HeaderName, HeaderValue},
    Method, StatusCode, Url,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};

#[cfg(not(test))]
const VAULT_SERVICE: &str = "dev.galgame.manager.nekobox_account.refresh";
const MAX_TOKEN_BYTES: usize = 8192;

static SERVICES: OnceLock<Mutex<HashMap<PathBuf, Arc<Service>>>> = OnceLock::new();

#[derive(Debug, Clone, Default)]
struct LiveSession {
    access_token: Option<String>,
    account_id: Option<String>,
}

pub(crate) struct Service {
    client: Client,
    config: Mutex<Config>,
    vault: AccountVault,
    live: Mutex<LiveSession>,
    operation: Mutex<()>,
    busy: AtomicBool,
}

pub(crate) struct BusyGuard<'a> {
    service: &'a Service,
    _operation: std::sync::MutexGuard<'a, ()>,
}

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.service.busy.store(false, Ordering::Release);
    }
}

impl Service {
    pub(crate) fn for_backend(backend: &Backend) -> Result<Arc<Self>> {
        let directory = backend
            .data_directory
            .canonicalize()
            .map_err(|_| permission("无法访问 NekoBox 账号同步数据目录。"))?;
        let registry = SERVICES.get_or_init(|| Mutex::new(HashMap::new()));
        let mut registry = registry
            .lock()
            .map_err(|_| invalid("NekoBox 账号服务需要重新启动。"))?;
        if let Some(service) = registry.get(&directory).cloned() {
            return Ok(service);
        }
        let config = backend
            .database()?
            .setting::<Config>(CONFIG_KEY)?
            .unwrap_or_default();
        let service = Arc::new(Self {
            client: crate::backend::network::builder()
                .connect_timeout(Duration::from_secs(15))
                .timeout(Duration::from_secs(45))
                .redirect(reqwest::redirect::Policy::none())
                .user_agent("NekoBox/0.6 account-sync")
                .build()
                .map_err(|_| {
                    ServiceError(
                        ErrorCode::NetworkUnavailable,
                        "无法初始化 NekoBox 账号网络请求。",
                    )
                })?,
            config: Mutex::new(config),
            vault: vault(backend)?,
            live: Mutex::new(LiveSession::default()),
            operation: Mutex::new(()),
            busy: AtomicBool::new(false),
        });
        registry.insert(directory, service.clone());
        Ok(service)
    }

    pub(crate) fn begin(&self) -> Result<BusyGuard<'_>> {
        let operation = self
            .operation
            .try_lock()
            .map_err(|_| invalid("NekoBox 账号服务需要重新启动。"))?;
        self.busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| {
                ServiceError(ErrorCode::Conflict, "已有 NekoBox 账号或同步任务正在进行。")
            })?;
        Ok(BusyGuard {
            service: self,
            _operation: operation,
        })
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }

    pub(crate) fn configured(&self) -> Result<Config> {
        self.config
            .lock()
            .map_err(|_| invalid("NekoBox 账号配置需要重新启动。"))
            .map(|config| config.clone())
    }

    pub(crate) fn configure(&self, backend: &Backend, config: Config) -> Result<Config> {
        let config = config.normalized()?;
        let old = self.configured()?;
        if old.endpoint != config.endpoint && self.is_signed_in()? {
            return Err(invalid("更换服务器前请先退出当前账号。"));
        }
        backend.database()?.put_setting(CONFIG_KEY, &config)?;
        *self
            .config
            .lock()
            .map_err(|_| invalid("NekoBox 账号配置需要重新启动。"))? = config.clone();
        Ok(config)
    }

    pub(crate) fn cached_profile(backend: &Backend) -> Result<Option<UserProfile>> {
        backend.database()?.setting(PROFILE_KEY)
    }

    pub(crate) fn cached_storage(backend: &Backend) -> Result<Option<StorageStatus>> {
        backend.database()?.setting(STORAGE_KEY)
    }

    pub(crate) fn save_profile(&self, backend: &Backend, profile: &UserProfile) -> Result<()> {
        read_profile(profile)?;
        backend.database()?.put_setting(PROFILE_KEY, profile)?;
        let mut live = self
            .live
            .lock()
            .map_err(|_| invalid("NekoBox 账号会话需要重新启动。"))?;
        live.account_id = Some(profile.id.clone());
        Ok(())
    }

    pub(crate) fn save_storage(&self, backend: &Backend, storage: &StorageStatus) -> Result<()> {
        backend.database()?.put_setting(STORAGE_KEY, storage)?;
        Ok(())
    }

    pub(crate) fn has_refresh_token(backend: &Backend) -> Result<bool> {
        Ok(vault(backend)?.read()?.is_some())
    }

    pub(crate) fn is_signed_in(&self) -> Result<bool> {
        Ok(self.vault.read()?.is_some())
    }

    pub(crate) fn register(
        &self,
        backend: &Backend,
        endpoint: &str,
        username: &str,
        password: &str,
        device_name: &str,
    ) -> Result<UserProfile> {
        self.sign_in(
            backend,
            endpoint,
            "/auth/register",
            username,
            password,
            device_name,
        )
    }

    pub(crate) fn login(
        &self,
        backend: &Backend,
        endpoint: &str,
        username: &str,
        password: &str,
        device_name: &str,
    ) -> Result<UserProfile> {
        self.sign_in(
            backend,
            endpoint,
            "/auth/login",
            username,
            password,
            device_name,
        )
    }

    fn sign_in(
        &self,
        backend: &Backend,
        endpoint: &str,
        path: &str,
        username: &str,
        password: &str,
        device_name: &str,
    ) -> Result<UserProfile> {
        let endpoint = Config {
            endpoint: endpoint.into(),
            automatic: true,
            device_name: device_name.into(),
        }
        .normalized()?
        .endpoint;
        let username = username.trim();
        if Self::cached_profile(backend)?.is_some_and(|p| p.username != username) {
            return Err(invalid("请先退出当前 NekoBox 账号，再登录另一个账号。"));
        }
        if username.is_empty()
            || username.chars().count() > 32
            || username.contains(char::is_whitespace)
        {
            return Err(invalid(
                "NekoBox 用户名不能为空、包含空白或超过 32 个字符。",
            ));
        }
        if password.is_empty() || password.len() > MAX_TOKEN_BYTES {
            return Err(invalid("NekoBox 密码不能为空或超过 8192 个字节。"));
        }
        let response = self.client.post(url(&endpoint, path)?).json(&AuthBody {
            username,
            password,
            device_name,
            device_id: crate::database::hosted_sync::load_or_create_device_id(
                &*backend.database()?,
            )?,
        });
        let tokens = self.parse_json::<TokenResponse>(
            self.require_success(response.send().map_err(|_| network_error())?)?,
            "NekoBox 账号认证响应无效。",
        )?;
        let profile = tokens
            .user
            .ok_or_else(|| invalid("NekoBox 账号认证没有返回用户资料。"))?;
        read_profile(&profile)?;
        let access = validate_token(&tokens.access_token)?;
        let refresh_token = validate_token(&tokens.refresh_token)?;
        backend.database()?.enable_hosted_journal()?;
        let previous = self.vault.read()?;
        self.vault.write(refresh_token)?;
        if let Err(error) = backend.database()?.put_setting(PROFILE_KEY, &profile) {
            restore_token(&self.vault, previous)?;
            return Err(error);
        }
        let mut live = self
            .live
            .lock()
            .map_err(|_| invalid("NekoBox 账号会话需要重新启动。"))?;
        *live = LiveSession {
            access_token: Some(access.into()),
            account_id: Some(profile.id.clone()),
        };
        drop(live);
        self.refresh_storage(backend).ok();
        Ok(profile)
    }

    pub(crate) fn logout(&self, backend: &Backend) -> Result<bool> {
        let remote_revoked = self
            .authorized_request(Method::POST, "/auth/logout", None)
            .is_ok();
        self.vault.delete()?;
        {
            let mut live = self
                .live
                .lock()
                .map_err(|_| invalid("NekoBox 账号会话需要重新启动。"))?;
            *live = LiveSession::default();
        }
        backend.database()?.delete_setting(PROFILE_KEY)?;
        backend.database()?.delete_setting(STORAGE_KEY)?;
        Ok(remote_revoked)
    }

    pub(crate) fn profile(&self, backend: &Backend) -> Result<UserProfile> {
        let profile: UserProfile = self.authorized_json(Method::GET, "/me", None)?;
        read_profile(&profile)?;
        self.save_profile(backend, &profile)?;
        self.refresh_storage(backend)?;
        Ok(profile)
    }

    pub(crate) fn patch_profile(
        &self,
        backend: &Backend,
        patch: ProfilePatch,
    ) -> Result<UserProfile> {
        if patch.display_name.is_none() && patch.avatar_asset_id.is_none() {
            return Err(invalid("至少需要修改昵称或头像。"));
        }
        if let Some(name) = &patch.display_name {
            let trimmed = name.trim();
            if trimmed.is_empty() || trimmed.chars().count() > 64 || trimmed.contains(['\r', '\n'])
            {
                return Err(invalid("账号昵称需要为 1～64 个字符。"));
            }
        }
        if let Some(asset_id) = &patch.avatar_asset_id {
            validate_identifier(asset_id, "头像资源标识")?;
        }
        let value =
            serde_json::to_value(&patch).map_err(|_| invalid("NekoBox 账号资料请求无法编码。"))?;
        let profile: UserProfile = self.authorized_json(Method::PATCH, "/me", Some(&value))?;
        read_profile(&profile)?;
        self.save_profile(backend, &profile)?;
        Ok(profile)
    }

    pub(crate) fn change_credentials(
        &self,
        backend: &Backend,
        old_password: &str,
        new_password: &str,
    ) -> Result<u64> {
        if old_password.is_empty()
            || new_password.is_empty()
            || old_password.len() > MAX_TOKEN_BYTES
            || new_password.len() > MAX_TOKEN_BYTES
        {
            return Err(invalid("NekoBox 当前密码或新密码无效。"));
        }
        let body = serde_json::to_value(ChangeCredentialsBody {
            old_password,
            new_password,
        })
        .map_err(|_| invalid("NekoBox 改密请求无法编码。"))?;
        self.authorized_request(Method::POST, "/me/credentials", Some(&body))?;
        let _ = backend;
        Ok(0)
    }

    pub(crate) fn sessions(&self) -> Result<Vec<Value>> {
        self.authorized_json(Method::GET, "/me/sessions", None)
    }

    pub(crate) fn revoke_session(&self, session_id: &str) -> Result<Value> {
        validate_identifier(session_id, "会话标识")?;
        self.authorized_request(Method::DELETE, &format!("/me/sessions/{session_id}"), None)?;
        Ok(json!({ "revoked": true, "session_id": session_id }))
    }

    pub(crate) fn refresh_storage(&self, backend: &Backend) -> Result<StorageStatus> {
        let storage: StorageStatus = self.authorized_json(Method::GET, "/me/storage", None)?;
        self.save_storage(backend, &storage)?;
        Ok(storage)
    }

    pub(crate) fn capabilities(&self) -> Result<Value> {
        self.authorized_json(Method::GET, "/capabilities", None)
    }

    pub(crate) fn authorized_json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<T> {
        let response = self.authorized_request(method.clone(), path, body)?;
        self.parse_json(response, "NekoBox 账号服务响应无效。")
    }

    pub(crate) fn authorized_request(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Response> {
        let config = self.configured()?;
        let access = self.access_token()?;
        let response = self.send(&config.endpoint, &method, path, Some(&access), body)?;
        if response.status() != StatusCode::UNAUTHORIZED {
            return self.require_success(response);
        }
        self.live
            .lock()
            .map_err(|_| invalid("NekoBox 账号会话需要重新启动。"))?
            .access_token = None;
        self.refresh_access()?;
        let access = self.access_token()?;
        let response = self.send(&config.endpoint, &method, path, Some(&access), body)?;
        self.require_success(response)
    }

    fn send(
        &self,
        endpoint: &str,
        method: &Method,
        path: &str,
        access_token: Option<&str>,
        body: Option<&Value>,
    ) -> Result<Response> {
        let mut request = self.client.request(method.clone(), url(endpoint, path)?);
        if let Some(token) = access_token {
            request = request.bearer_auth(token);
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        request.send().map_err(|_| network_error())
    }

    pub(crate) fn send_signed_put(
        &self,
        upload_url: &str,
        headers: &std::collections::BTreeMap<String, String>,
        bytes: Vec<u8>,
    ) -> Result<()> {
        let upload_url = validate_signed_url(upload_url)?;
        let mut request = self.client.put(upload_url).body(bytes);
        for (name, value) in headers {
            let name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| invalid("NekoBox 资源上传响应包含无效请求头。"))?;
            if name == reqwest::header::AUTHORIZATION || name == reqwest::header::COOKIE {
                return Err(invalid("NekoBox 资源上传不应要求账户凭据请求头。"));
            }
            let value = HeaderValue::from_str(value)
                .map_err(|_| invalid("NekoBox 资源上传响应包含无效请求头。"))?;
            request = request.header(name, value);
        }
        self.require_success(request.send().map_err(|_| network_error())?)
            .map(|_| ())
    }

    pub(crate) fn send_signed_get(&self, download_url: &str, limit: u64) -> Result<Vec<u8>> {
        let download_url = validate_signed_url(download_url)?;
        let response = self
            .client
            .get(download_url)
            .send()
            .map_err(|_| network_error())?;
        let response = self.require_success(response)?;
        if response
            .content_length()
            .is_some_and(|length| length > limit)
        {
            return Err(invalid("NekoBox 账号媒体超过允许大小。"));
        }
        let bytes = response.bytes().map_err(|_| network_error())?;
        if bytes.len() as u64 > limit {
            return Err(invalid("NekoBox 账号媒体超过允许大小。"));
        }
        Ok(bytes.to_vec())
    }

    pub(crate) fn require_success(&self, response: Response) -> Result<Response> {
        if response.status().is_success() {
            return Ok(response);
        }
        Err(response_error(response))
    }

    pub(crate) fn parse_json<T: DeserializeOwned>(
        &self,
        response: Response,
        invalid_message: &'static str,
    ) -> Result<T> {
        response
            .json()
            .map_err(|_| ServiceError(ErrorCode::InvalidResponse, invalid_message))
    }

    fn access_token(&self) -> Result<String> {
        if let Some(token) = self
            .live
            .lock()
            .map_err(|_| invalid("NekoBox 账号会话需要重新启动。"))?
            .access_token
            .clone()
        {
            return Ok(token);
        }
        self.refresh_access()?;
        self.live
            .lock()
            .map_err(|_| invalid("NekoBox 账号会话需要重新启动。"))?
            .access_token
            .clone()
            .ok_or_else(|| invalid("NekoBox 账号访问会话缺失。"))
    }

    fn refresh_access(&self) -> Result<()> {
        let mut live = self
            .live
            .lock()
            .map_err(|_| invalid("NekoBox 账号会话需要重新启动。"))?;
        if live.access_token.is_some() {
            return Ok(());
        }
        let config = self.configured()?;
        if config.endpoint.is_empty() {
            return Err(invalid("请先配置 NekoBox 账号服务地址。"));
        }
        let refresh = self
            .vault
            .read()?
            .ok_or_else(|| permission("NekoBox 账号未登录或刷新会话已失效。"))?;
        let response = self
            .client
            .post(url(&config.endpoint, "/auth/refresh")?)
            .json(&RefreshBody {
                refresh_token: &refresh,
            })
            .send()
            .map_err(|_| network_error())?;
        let response = self.require_success(response)?;
        let tokens: TokenResponse = self.parse_json(response, "NekoBox 刷新会话响应无效。")?;
        let access = validate_token(&tokens.access_token)?.to_owned();
        let refresh = validate_token(&tokens.refresh_token)?.to_owned();
        self.vault.write(&refresh)?;
        *live = LiveSession {
            access_token: Some(access),
            account_id: tokens.user.as_ref().map(|user| user.id.clone()),
        };
        Ok(())
    }
}

#[cfg(not(test))]
type AccountVault = crate::backend::credential::NativeVault;
#[cfg(not(test))]
fn vault(backend: &Backend) -> Result<AccountVault> {
    AccountVault::new(backend, VAULT_SERVICE)
}
#[cfg(test)]
struct AccountVault(PathBuf);
#[cfg(test)]
static TEST_TOKENS: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
#[cfg(test)]
fn vault(backend: &Backend) -> Result<AccountVault> {
    Ok(AccountVault(backend.data_directory.clone()))
}
#[cfg(test)]
impl Vault for AccountVault {
    fn read(&self) -> Result<Option<String>> {
        Ok(TEST_TOKENS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .get(&self.0)
            .cloned())
    }
    fn write(&self, value: &str) -> Result<()> {
        TEST_TOKENS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert(self.0.clone(), value.into());
        Ok(())
    }
    fn delete(&self) -> Result<()> {
        TEST_TOKENS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .remove(&self.0);
        Ok(())
    }
}

fn restore_token(store: &AccountVault, previous: Option<String>) -> Result<()> {
    match previous {
        Some(value) => store.write(&value),
        None => store.delete(),
    }
}

fn validate_token(value: &str) -> Result<&str> {
    if value.is_empty()
        || value.len() > MAX_TOKEN_BYTES
        || !value.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(ServiceError(
            ErrorCode::InvalidResponse,
            "NekoBox 账号服务返回了无效会话令牌。",
        ));
    }
    Ok(value)
}

fn validate_identifier<'a>(value: &'a str, label: &'static str) -> Result<&'a str> {
    let value = value.trim();
    if value.is_empty() || value.len() > 512 || value.contains(['/', '\\', '\r', '\n']) {
        return Err(ServiceError(
            ErrorCode::InvalidRequest,
            match label {
                "头像资源标识" => "NekoBox 头像资源标识无效。",
                _ => "NekoBox 会话标识无效。",
            },
        ));
    }
    Ok(value)
}

fn url(endpoint: &str, path: &str) -> Result<Url> {
    let endpoint = endpoint.trim_end_matches('/');
    let path = path.trim_start_matches('/');
    Url::parse(&format!("{endpoint}/{path}"))
        .map_err(|_| invalid("NekoBox 账号服务地址或接口路径无效。"))
}

fn validate_signed_url(value: &str) -> Result<Url> {
    let url = Url::parse(value).map_err(|_| invalid("NekoBox 账号媒体签名地址无效。"))?;
    let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "::1"));
    if (url.scheme() != "https" && !(url.scheme() == "http" && loopback))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid("NekoBox 账号媒体签名地址不安全。"));
    }
    Ok(url)
}

fn network_error() -> ServiceError {
    ServiceError(
        ErrorCode::NetworkUnavailable,
        "暂时无法连接 NekoBox 账号服务，请检查网络或代理设置。",
    )
}

fn response_error(response: Response) -> ServiceError {
    let status = response.status();
    let code = response
        .json::<Value>()
        .ok()
        .and_then(|value| {
            value
                .get("error")
                .and_then(|error| error.get("code").or(Some(error)))
                .or_else(|| value.get("code"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_default();
    if code == "generation_changed" || code == "resync_required" {
        return ServiceError(
            ErrorCode::Conflict,
            "NekoBox 账号资料库代次或同步位置已变化，需要重新选择首次同步方式。",
        );
    }
    if code == "time_skew" || code == "clock_out_of_range" {
        return ServiceError(
            ErrorCode::InvalidRequest,
            "本机时间与 NekoBox 账号服务偏差过大，请校准系统时间后重试。",
        );
    }
    if matches!(
        code.as_str(),
        "quota_exceeded" | "storage_full" | "space_insufficient"
    ) {
        return ServiceError(ErrorCode::InvalidRequest, "NekoBox 账号存储空间不足。");
    }
    match status {
        StatusCode::UNAUTHORIZED => ServiceError(
            ErrorCode::PermissionDenied,
            "NekoBox 账号会话已失效，请重新登录。",
        ),
        StatusCode::FORBIDDEN => ServiceError(
            ErrorCode::PermissionDenied,
            "NekoBox 账号已停用或没有执行此操作的权限。",
        ),
        StatusCode::NOT_FOUND => ServiceError(
            ErrorCode::InvalidResponse,
            "NekoBox 账号服务接口不存在，请更新软件后重试。",
        ),
        StatusCode::CONFLICT | StatusCode::PRECONDITION_FAILED => ServiceError(
            ErrorCode::Conflict,
            "NekoBox 账号资料发生冲突，请刷新后重试。",
        ),
        StatusCode::TOO_MANY_REQUESTS => ServiceError(
            ErrorCode::RateLimited,
            "NekoBox 账号请求过于频繁，请稍后重试。",
        ),
        StatusCode::PAYLOAD_TOO_LARGE => {
            ServiceError(ErrorCode::InvalidRequest, "NekoBox 账号请求内容超过限制。")
        }
        value if value.is_server_error() => ServiceError(
            ErrorCode::NetworkUnavailable,
            "NekoBox 账号服务暂时不可用，请稍后重试。",
        ),
        _ => ServiceError(ErrorCode::InvalidResponse, "NekoBox 账号服务未接受此请求。"),
    }
}
