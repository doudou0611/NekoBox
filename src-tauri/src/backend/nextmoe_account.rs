//! Public-client OAuth with PKCE, system-browser consent and an ephemeral loopback.
//! Only the rotating refresh token is persisted in the OS vault.
use super::{
    credential::{NativeVault, Vault},
    *,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::TcpListener,
    time::{Duration, Instant},
};

const PROFILE: &str = "nextmoe.profile";
pub(super) const USER_API_BASE: &str = "https://account.nextmoe.com/api/v1/oauth/userinfo";
const SCOPES: &str = "openid profile catalog:read";
const TOKEN_URL: &str = "https://account.nextmoe.com/api/v1/oauth/token";
const CLIENT_ID: &str = super::nextmoe_access::APPLICATION_ID;
#[derive(Clone, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub username: String,
    pub nickname: String,
    pub avatar_url: Option<String>,
}
#[derive(Clone, Serialize)]
pub struct Account {
    pub status: &'static str,
    pub profile: Option<Profile>,
    pub message: &'static str,
}
#[derive(Deserialize)]
pub struct FlowRequest {
    pub flow_id: String,
}
#[derive(Serialize)]
pub struct Begin {
    pub flow_id: String,
    pub authorization_url: String,
    pub expires_in_seconds: u32,
}
#[derive(Clone, Default, Serialize)]
pub struct LoginFlow {
    pub flow_id: String,
    pub status: String,
    pub message: String,
    pub account: Option<Account>,
}
// Kept only in memory; never serialized into settings, IPC or logs.
#[derive(Clone)]
pub struct Credential {
    access_token: String,
    refresh_token: Option<String>,
    expires_at: i64,
}
fn vault(backend: &Backend) -> Result<NativeVault> {
    NativeVault::new(backend, "dev.galgame.manager.nextmoe.account")
}
pub(super) fn client() -> Result<reqwest::blocking::Client> {
    super::network::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("GalgameManager/0.1 (account and play data)")
        .build()
        .map_err(|_| ServiceError(ErrorCode::NetworkUnavailable, "无法创建账户网络请求。"))
}
pub(super) fn response_json(response: reqwest::blocking::Response) -> Result<Value> {
    if !response.status().is_success() {
        return Err(response_error(response.status().as_u16()));
    }
    let value: Value = response
        .json()
        .map_err(|_| ServiceError(ErrorCode::InvalidResponse, "NextMoe 账户响应无效。"))?;
    if value.get("success").and_then(Value::as_bool) == Some(false) {
        return Err(ServiceError(
            ErrorCode::InvalidResponse,
            "NextMoe 未能处理账户请求。",
        ));
    }
    Ok(value.get("data").cloned().unwrap_or(value))
}
fn response_error(status: u16) -> ServiceError {
    match status {
        401 => ServiceError(
            ErrorCode::PermissionDenied,
            "NextMoe 账户授权无效，请重新登录。",
        ),
        403 => ServiceError(
            ErrorCode::PermissionDenied,
            "NextMoe 账户或应用缺少所需权限。",
        ),
        404 => ServiceError(
            ErrorCode::InvalidResponse,
            "NextMoe 账户接口不存在，请更新软件后重试。",
        ),
        429 => ServiceError(ErrorCode::RateLimited, "NextMoe 请求过于频繁，请稍后重试。"),
        500..=599 => ServiceError(
            ErrorCode::NetworkUnavailable,
            "NextMoe 服务暂时不可用，请稍后重试。",
        ),
        _ => ServiceError(
            ErrorCode::InvalidResponse,
            "NextMoe 未接受此账户请求，请稍后重试。",
        ),
    }
}
fn parse_profile(value: &Value) -> Result<Profile> {
    let subject = value
        .get("sub")
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty() && v.len() <= 256)
        .ok_or_else(|| invalid("NextMoe 账户标识无效。"))?;
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
        .unwrap_or(subject);
    Ok(Profile {
        id: subject.into(),
        username: name.into(),
        nickname: name.into(),
        avatar_url: value
            .get("picture")
            .and_then(Value::as_str)
            .filter(|url| trusted_avatar(url))
            .map(str::to_owned),
    })
}
pub(crate) fn trusted_avatar(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && matches!(
                u.host_str(),
                Some("image.kungal.iloveren.link" | "account.nextmoe.com")
            )
            && u.username().is_empty()
            && u.password().is_none()
            && u.port_or_known_default() == Some(443)
    })
}
fn fetch_profile(token: &str) -> Result<Profile> {
    fetch_profile_at(USER_API_BASE, token)
}
fn fetch_profile_at(url: &str, token: &str) -> Result<Profile> {
    let response = client()?
        .get(url)
        .bearer_auth(token)
        .send()
        .map_err(|_| ServiceError(ErrorCode::NetworkUnavailable, "暂时无法连接 NextMoe。"))?;
    parse_profile(&response_json(response)?)
}
fn parse_credential(value: &Value) -> Result<Credential> {
    let access = value
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("账户授权没有返回访问令牌。"))?;
    let access = super::credential::validate(access)?;
    let expires = value
        .get("expires_in")
        .and_then(Value::as_i64)
        .filter(|v| *v > 0 && *v <= 31_536_000)
        .ok_or_else(|| invalid("账户授权的有效期无效。"))?;
    let refresh = value
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(super::credential::validate)
        .transpose()?
        .map(str::to_owned);
    if refresh.is_none() {
        return Err(invalid("NextMoe 未返回轮换凭证，请重新授权。"));
    }
    let scope = value
        .get("scope")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("NextMoe 未返回授权范围。"))?;
    if !scope.split_whitespace().any(|s| s == "catalog:read") {
        return Err(ServiceError(
            ErrorCode::PermissionDenied,
            "NextMoe 未授予资料读取权限，请重新授权。",
        ));
    }
    Ok(Credential {
        access_token: access.into(),
        refresh_token: refresh,
        expires_at: chrono::Utc::now().timestamp() + expires,
    })
}
fn exchange(form: &[(&str, &str)]) -> Result<Credential> {
    exchange_at(&client()?, TOKEN_URL, form)
}
fn exchange_at(
    client: &reqwest::blocking::Client,
    url: &str,
    form: &[(&str, &str)],
) -> Result<Credential> {
    let mut encoded = reqwest::Url::parse(url).map_err(|_| invalid("授权地址无效。"))?;
    encoded
        .query_pairs_mut()
        .extend_pairs(form.iter().copied())
        .append_pair("client_id", CLIENT_ID);
    let body = encoded.query().unwrap_or("");
    let send = || {
        client
            .post(url)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(body.to_owned())
            .send()
    };
    let response = match send() {
        // A connect/TLS failure occurs before the grant is sent. Never replay a
        // timed-out response: authorization codes and refresh tokens are one-use.
        Err(error) if error.is_connect() => send(),
        result => result,
    }
    .map_err(|error| {
        ServiceError(
            ErrorCode::NetworkUnavailable,
            if error.is_timeout() {
                "NextMoe 令牌交换超时，请检查网络或软件代理设置后重新登录。"
            } else if error.is_connect() {
                "无法建立 NextMoe 授权安全连接，请检查网络或软件代理设置后重新登录。"
            } else {
                "NextMoe 令牌交换连接中断，请重新登录。"
            },
        )
    })?;
    if response.status().as_u16() == 429 || response.status().is_server_error() {
        return Err(response_error(response.status().as_u16()));
    }
    if !response.status().is_success() {
        let value = response.json::<Value>().unwrap_or(Value::Null);
        return Err(ServiceError(ErrorCode::PermissionDenied,match value.get("error").and_then(Value::as_str) {
            Some("invalid_scope")=>"请在 NextMoe 开发者控制台开启用户登录，允许 openid、profile、catalog:read，并登记 http://127.0.0.1/callback。",
            Some("invalid_grant")=>"NextMoe 授权已失效，请重新登录。",
            _=>"NextMoe 账户授权失败，请检查应用回调地址与账户权限。",
        }));
    }
    parse_credential(&response.json().map_err(|_| invalid("账户授权响应无效。"))?)
}
fn save_with(
    backend: &Backend,
    vault: &impl Vault,
    credential: &Credential,
    profile: &Profile,
) -> Result<()> {
    let previous = vault.read()?;
    vault.write(
        credential
            .refresh_token
            .as_deref()
            .ok_or_else(|| invalid("缺少刷新凭证。"))?,
    )?;
    if let Err(e) = backend
        .database()
        .and_then(|db| db.put_setting(PROFILE, profile))
    {
        if let Some(old) = previous {
            vault.write(&old)?;
        } else {
            vault.delete()?;
        }
        return Err(e);
    }
    *backend
        .nextmoe_token
        .lock()
        .map_err(|_| invalid("账户服务需要重启。"))? = Some(credential.clone());
    Ok(())
}
fn read_token(backend: &Backend) -> Result<Option<String>> {
    let mut cached = backend
        .nextmoe_token
        .lock()
        .map_err(|_| invalid("账户服务需要重启。"))?;
    if let Some(token) = cached
        .as_ref()
        .filter(|t| t.expires_at > chrono::Utc::now().timestamp() + 30)
    {
        return Ok(Some(token.access_token.clone()));
    }
    let store = vault(backend)?;
    let Some(refresh) = store.read()? else {
        return Ok(None);
    };
    let credential = exchange(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", super::credential::validate(&refresh)?),
    ])?;
    // OAuth refresh tokens rotate: persist before exposing the new access token.
    store.write(
        credential
            .refresh_token
            .as_deref()
            .ok_or_else(|| invalid("缺少轮换凭证。"))?,
    )?;
    let token = credential.access_token.clone();
    *cached = Some(credential);
    Ok(Some(token))
}
pub fn token(backend: &Backend) -> Result<Option<String>> {
    if cfg!(test) {
        return Ok(None);
    }
    let _guard = backend
        .nextmoe_account_lock
        .lock()
        .map_err(|_| invalid("账户服务需要重启。"))?;
    read_token(backend)
}
fn signed_out() -> Account {
    Account {
        status: "signed_out",
        profile: None,
        message: "连接 NextMoe 账户，使用个人授权读取鲲 Galgame 资料。",
    }
}
pub fn account(backend: &Backend) -> Result<Account> {
    let _guard = backend
        .nextmoe_account_lock
        .lock()
        .map_err(|_| invalid("账户服务需要重启。"))?;
    let result =
        read_token(backend).and_then(|token| token.map(|token| fetch_profile(&token)).transpose());
    match result {
        Ok(Some(profile)) => {
            backend.database()?.put_setting(PROFILE, &profile)?;
            Ok(Account {
                status: "authenticated",
                profile: Some(profile),
                message: "已连接 NextMoe，鲲 Galgame 资料请求使用此账户授权。",
            })
        }
        Ok(None) => Ok(signed_out()),
        Err(e)
            if matches!(
                e.0,
                ErrorCode::NetworkUnavailable
                    | ErrorCode::RateLimited
                    | ErrorCode::PermissionDenied
            ) =>
        {
            Ok(Account {
                status: if e.0 == ErrorCode::PermissionDenied {
                    "expired"
                } else {
                    "offline"
                },
                profile: backend.database()?.setting(PROFILE)?,
                message: if e.0 == ErrorCode::PermissionDenied {
                    "账户授权已过期或缺少权限，请重新登录。"
                } else {
                    "网络暂不可用，显示上次账户信息。"
                },
            })
        }
        Err(e) => Err(e),
    }
}
pub fn logout(backend: &Backend) -> Result<Account> {
    let _guard = backend
        .nextmoe_account_lock
        .lock()
        .map_err(|_| invalid("账户服务需要重启。"))?;
    let mut flow = backend
        .nextmoe_login
        .lock()
        .map_err(|_| invalid("登录服务需要重启。"))?;
    flow.status = "cancelled".into();
    vault(backend)?.delete()?;
    *backend
        .nextmoe_token
        .lock()
        .map_err(|_| invalid("账户服务需要重启。"))? = None;
    backend.database()?.delete_setting(PROFILE)?;
    Ok(signed_out())
}
fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut result = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for index in 0..chunk.len() + 1 {
            result.push(ALPHABET[((n >> (18 - index * 6)) & 63) as usize] as char);
        }
    }
    result
}
fn authorization_url(state: &str, verifier: &str, redirect: &str) -> Result<String> {
    let mut url = reqwest::Url::parse("https://account.nextmoe.com/api/v1/oauth/authorize")
        .map_err(|_| invalid("授权地址无效。"))?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", CLIENT_ID),
        ("response_type", "code"),
        ("redirect_uri", redirect),
        ("scope", SCOPES),
        ("state", state),
        ("code_challenge_method", "S256"),
        (
            "code_challenge",
            &base64url(&Sha256::digest(verifier.as_bytes())),
        ),
    ]);
    Ok(url.into())
}
fn callback_target(target: &str, state: &str, port: u16) -> Result<Option<String>> {
    if !target.starts_with("/callback?") {
        return Err(invalid("登录回调路径无效。"));
    }
    let url = reqwest::Url::parse(&format!("http://127.0.0.1:{port}{target}"))
        .map_err(|_| invalid("登录回调无效。"))?;
    let pairs: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
    if url.host_str() != Some("127.0.0.1")
        || url.port() != Some(port)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/callback"
        || url.fragment().is_some()
        || pairs.get("state").map(String::as_str) != Some(state)
    {
        return Err(invalid("登录回调不匹配。"));
    }
    if url.query_pairs().count() != pairs.len() {
        return Err(invalid("登录回调参数重复。"));
    }
    if pairs.contains_key("error") {
        return Ok(None);
    }
    let code = pairs
        .get("code")
        .filter(|v| !v.is_empty() && v.len() <= 4096)
        .ok_or_else(|| invalid("登录回调缺少授权码。"))?;
    Ok(Some(code.clone()))
}
pub fn begin(backend: &Backend) -> Result<Begin> {
    let mut flow = backend
        .nextmoe_login
        .lock()
        .map_err(|_| invalid("登录服务需要重启。"))?;
    if flow.status == "pending" {
        return Err(ServiceError(
            ErrorCode::Conflict,
            "已有 NextMoe 授权正在进行，请完成或取消后再试。",
        ));
    }
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|_| ServiceError(ErrorCode::Conflict, "无法启动本机登录回调，请稍后重试。"))?;
    listener
        .set_nonblocking(true)
        .map_err(|_| invalid("无法启动登录回调。"))?;
    use ring::rand::{SecureRandom, SystemRandom};
    let mut random = [0u8; 64];
    SystemRandom::new()
        .fill(&mut random)
        .map_err(|_| invalid("无法生成安全授权参数。"))?;
    let flow_id = base64url(&random[..32]);
    let verifier = base64url(&random[32..]);
    let port = listener
        .local_addr()
        .map_err(|_| invalid("无法读取登录端口。"))?
        .port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let url = authorization_url(&flow_id, &verifier, &redirect)?;
    open_browser(&url)?;
    *flow = LoginFlow {
        flow_id: flow_id.clone(),
        status: "pending".into(),
        message: "请在系统浏览器完成 NextMoe 授权，完成后自动返回登录状态。".into(),
        account: None,
    };
    let state = flow_id.clone();
    let backend = backend.clone();
    std::thread::spawn(move || {
        listen_callback(&backend, listener, &state, &verifier, &redirect, port)
    });
    Ok(Begin {
        flow_id,
        authorization_url: url,
        expires_in_seconds: 180,
    })
}
fn finish(backend: &Backend, state: &str, status: &str, message: &str, account: Option<Account>) {
    if let Ok(mut flow) = backend.nextmoe_login.lock() {
        if flow.flow_id == state && flow.status == "pending" {
            flow.status = status.into();
            flow.message = message.into();
            flow.account = account;
        }
    }
}
fn listen_callback(
    backend: &Backend,
    listener: TcpListener,
    state: &str,
    verifier: &str,
    redirect: &str,
    port: u16,
) {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(180) {
        if !backend
            .nextmoe_login
            .lock()
            .is_ok_and(|flow| flow.flow_id == state && flow.status == "pending")
        {
            return;
        }
        let (mut stream, _) = match listener.accept() {
            Ok(v) => v,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(_) => {
                finish(
                    backend,
                    state,
                    "failed",
                    "登录服务连接异常，请重新发起授权。",
                    None,
                );
                return;
            }
        };
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let request_started = Instant::now();
        let mut bytes = Vec::new();
        let mut buffer = [0; 1024];
        while bytes.len() < 8192 && !bytes.windows(4).any(|v| v == b"\r\n\r\n") {
            let remaining = Duration::from_secs(2).saturating_sub(request_started.elapsed());
            if remaining.is_zero() {
                break;
            }
            let _ = stream.set_read_timeout(Some(remaining));
            match stream.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => bytes.extend_from_slice(&buffer[..n]),
            }
        }
        let request = String::from_utf8_lossy(&bytes);
        let first = request.lines().next().unwrap_or("");
        let parts: Vec<_> = first.split_whitespace().collect();
        let host_valid = request
            .lines()
            .any(|line| line.eq_ignore_ascii_case(&format!("Host: 127.0.0.1:{port}")));
        let parsed = if parts.first() == Some(&"GET") && host_valid && bytes.len() < 8192 {
            parts
                .get(1)
                .and_then(|target| callback_target(target, state, port).ok())
        } else {
            None
        };
        let (status, body) = if parsed.is_some() {
            (
                "200 OK",
                "Authorization received. You can return to NekoBox.",
            )
        } else {
            (
                "400 Bad Request",
                "This callback is not for the current sign-in.",
            )
        };
        let _=write!(stream,"HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",body.len());
        let Some(code) = parsed else {
            continue;
        };
        let Some(code) = code else {
            finish(backend, state, "cancelled", "已取消官方授权。", None);
            return;
        };
        let result = (|| {
            let credential = exchange(&[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", redirect),
                ("code_verifier", verifier),
            ])?;
            let profile = fetch_profile(&credential.access_token)?;
            let _account_guard = backend
                .nextmoe_account_lock
                .lock()
                .map_err(|_| invalid("账户服务需要重启。"))?;
            let mut flow = backend
                .nextmoe_login
                .lock()
                .map_err(|_| invalid("登录服务需要重启。"))?;
            if flow.flow_id != state || flow.status != "pending" {
                return Err(ServiceError(ErrorCode::Cancelled, "登录已取消。"));
            }
            save_with(backend, &vault(backend)?, &credential, &profile)?;
            flow.status = "completed".into();
            flow.message = "登录成功。".into();
            flow.account = Some(Account {
                status: "authenticated",
                profile: Some(profile),
                message: "已连接 NextMoe，鲲 Galgame 资料请求使用此账户授权。",
            });
            Ok(())
        })();
        if let Err(e) = result {
            finish(backend, state, "failed", e.1, None);
        }
        return;
    }
    finish(
        backend,
        state,
        "failed",
        "登录超时，请重新打开官方授权。",
        None,
    );
}
pub fn poll(backend: &Backend, request: FlowRequest) -> Result<LoginFlow> {
    let flow = backend
        .nextmoe_login
        .lock()
        .map_err(|_| invalid("登录服务需要重启。"))?;
    if flow.flow_id != request.flow_id {
        return Err(invalid("登录会话已失效。"));
    }
    Ok(flow.clone())
}
pub fn cancel(backend: &Backend, request: FlowRequest) -> Result<bool> {
    let mut flow = backend
        .nextmoe_login
        .lock()
        .map_err(|_| invalid("登录服务需要重启。"))?;
    if flow.flow_id != request.flow_id {
        return Err(invalid("登录会话已失效。"));
    }
    if flow.status == "pending" {
        flow.status = "cancelled".into();
        flow.message = "已取消登录。".into();
    }
    Ok(true)
}

fn open_browser(url: &str) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        let url: Vec<u16> = std::ffi::OsStr::new(url)
            .encode_wide()
            .chain(Some(0))
            .collect();
        let verb: Vec<u16> = "open".encode_utf16().chain(Some(0)).collect();
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                url.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        if result as isize <= 32 {
            return Err(super::invalid("系统浏览器无法打开链接。"));
        }
    }
    #[cfg(target_os = "macos")]
    if !std::process::Command::new("/usr/bin/open")
        .arg(url)
        .status()
        .map_err(|_| super::invalid("无法打开系统浏览器。"))?
        .success()
    {
        return Err(super::invalid("无法打开系统浏览器。"));
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    return Err(super::invalid("当前平台尚未接入外部浏览器。"));
    #[allow(unreachable_code)]
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn token_server(delay: Duration) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/token", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            loop {
                let mut buffer = [0; 1024];
                let n = stream.read(&mut buffer).unwrap();
                assert_ne!(n, 0);
                request.extend_from_slice(&buffer[..n]);
                if let Some(end) = request.windows(4).position(|v| v == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..end]);
                    let length: usize = headers
                        .lines()
                        .find_map(|line| {
                            let (key, value) = line.split_once(':')?;
                            key.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse().unwrap())
                        })
                        .unwrap();
                    if request.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            std::thread::sleep(delay);
            let body = serde_json::json!({"access_token":"access-fixture", "refresh_token":"refresh-fixture", "expires_in":900, "scope":SCOPES}).to_string();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            drop(stream);
            listener.set_nonblocking(true).unwrap();
            assert!(
                matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock),
                "a one-use grant must not be replayed after a response timeout"
            );
            String::from_utf8(request).unwrap()
        });
        (url, worker)
    }
    #[test]
    fn token_exchange_accepts_responses_slower_than_the_old_eight_second_limit() {
        let (url, worker) = token_server(Duration::from_secs(9));
        let token = exchange_at(
            &client().unwrap(),
            &url,
            &[
                ("grant_type", "authorization_code"),
                ("code", "fixture+code&value"),
                ("redirect_uri", "http://127.0.0.1:54321/callback"),
                ("code_verifier", "fixture-verifier"),
            ],
        )
        .unwrap();
        assert_eq!(token.access_token, "access-fixture");
        let request = worker.join().unwrap();
        let (_, body) = request.split_once("\r\n\r\n").unwrap();
        let url = reqwest::Url::parse(&format!("http://localhost/?{body}")).unwrap();
        let pairs: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(pairs["client_id"], CLIENT_ID);
        assert_eq!(pairs["code"], "fixture+code&value");
        assert_eq!(pairs["redirect_uri"], "http://127.0.0.1:54321/callback");
        assert_eq!(pairs["code_verifier"], "fixture-verifier");
        assert!(!pairs.contains_key("client_secret"));
    }
    #[test]
    fn token_exchange_does_not_replay_one_use_grants_after_response_timeout() {
        for grant in ["authorization_code", "refresh_token"] {
            let (url, worker) = token_server(Duration::from_millis(250));
            let client = reqwest::blocking::Client::builder()
                .no_proxy()
                .timeout(Duration::from_millis(100))
                .build()
                .unwrap();
            let error = exchange_at(&client, &url, &[("grant_type", grant)])
                .err()
                .unwrap();
            assert_eq!(error.0, ErrorCode::NetworkUnavailable);
            assert!(error.1.contains("超时"));
            worker.join().unwrap();
        }
    }
    #[test]
    fn listener_rejects_unrelated_requests_and_handles_consent_denial() {
        let root = std::env::temp_dir().join(format!("nekobox-nextmoe-callback-{}", id()));
        let backend = Backend::open(root.clone()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        *backend.nextmoe_login.lock().unwrap() = LoginFlow {
            flow_id: "expected".into(),
            status: "pending".into(),
            message: String::new(),
            account: None,
        };
        let worker_backend = backend.clone();
        let worker = std::thread::spawn(move || {
            listen_callback(
                &worker_backend,
                listener,
                "expected",
                "unused",
                &format!("http://127.0.0.1:{port}/callback"),
                port,
            )
        });
        for (target, status) in [
            ("/callback?state=wrong&code=fixture", "400"),
            ("/callback?state=expected&error=access_denied", "200"),
        ] {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            write!(
                stream,
                "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
            )
            .unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            assert!(response.starts_with(&format!("HTTP/1.1 {status}")));
            assert!(response.contains("Cache-Control: no-store"));
        }
        worker.join().unwrap();
        assert_eq!(backend.nextmoe_login.lock().unwrap().status, "cancelled");
        assert!(backend.nextmoe_token.lock().unwrap().is_none());
        drop(backend);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn pkce_matches_rfc7636_and_preserves_ephemeral_redirect() {
        let url = authorization_url(
            "state",
            "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk",
            "http://127.0.0.1:54321/callback",
        )
        .unwrap();
        let url = reqwest::Url::parse(&url).unwrap();
        let q: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(
            q["code_challenge"],
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:54321/callback");
        assert_eq!(q["scope"], SCOPES);
        assert_eq!(q["client_id"], CLIENT_ID);
        assert!(!q.contains_key("client_secret"));
    }
    #[test]
    fn callback_checks_state_path_and_duplicate_parameters() {
        assert_eq!(
            callback_target("/callback?state=expected&code=fixture", "expected", 54321)
                .unwrap()
                .as_deref(),
            Some("fixture")
        );
        assert!(callback_target(
            "/callback?state=expected&error=access_denied",
            "expected",
            54321
        )
        .unwrap()
        .is_none());
        for target in [
            "/callback?state=wrong&code=fixture",
            "/other?state=expected&code=fixture",
            "/callback?state=expected&state=wrong&code=fixture",
            "//evil.test/callback?state=expected&code=fixture",
            "/callback?state=expected",
        ] {
            assert!(
                callback_target(target, "expected", 54321).is_err(),
                "{target}"
            );
        }
    }
    #[test]
    fn requires_rotating_refresh_token_and_catalog_permission() {
        let value = serde_json::json!({"access_token":"access-fixture", "refresh_token":"refresh-fixture", "expires_in":900, "scope":"openid profile catalog:read"});
        let credential = parse_credential(&value).unwrap();
        assert_eq!(credential.refresh_token.as_deref(), Some("refresh-fixture"));
        for key in ["refresh_token", "scope", "expires_in"] {
            let mut invalid = value.clone();
            invalid.as_object_mut().unwrap().remove(key);
            assert!(parse_credential(&invalid).is_err());
        }
        let mut denied = value;
        denied["scope"] = "openid profile".into();
        assert!(parse_credential(&denied).is_err());
    }
    #[test]
    fn stores_only_refresh_token_and_does_not_expose_tokens_over_ipc() {
        let root = std::env::temp_dir().join(format!("nekobox-nextmoe-{}", id()));
        let backend = Backend::open(root.clone()).unwrap();
        let vault = credential::MemoryVault::default();
        let credential = parse_credential(&serde_json::json!({"access_token":"access-fixture", "refresh_token":"refresh-fixture", "expires_in":900, "scope":SCOPES})).unwrap();
        let profile = parse_profile(&serde_json::json!({"sub":"123", "name":"测试用户", "picture":"https://untrusted.test/avatar.png"})).unwrap();
        assert!(profile.avatar_url.is_none());
        save_with(&backend, &vault, &credential, &profile).unwrap();
        assert_eq!(vault.read().unwrap().as_deref(), Some("refresh-fixture"));
        let response = serde_json::to_string(&Account {
            status: "authenticated",
            profile: Some(profile),
            message: "connected",
        })
        .unwrap();
        assert!(!response.contains("access-fixture") && !response.contains("refresh-fixture"));
        assert_eq!(
            backend
                .nextmoe_token
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .access_token,
            "access-fixture"
        );
        drop(backend);
        std::fs::remove_dir_all(root).unwrap();
    }
}
