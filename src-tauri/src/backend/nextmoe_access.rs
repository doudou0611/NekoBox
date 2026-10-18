//! Installation-local NextMoe application access. The key is never bundled or serialized.
use super::{credential::Vault, *};
use reqwest::{
    blocking::RequestBuilder,
    header::{HeaderValue, AUTHORIZATION},
};
use serde::Serialize;

pub const APPLICATION_ID: &str = "4458158a61e601583e39a26aad7c9b8b";
const SERVICE: &str = "dev.galgame.manager.nextmoe";

struct ApplicationVault(keyring::Entry);
fn vault_error() -> ServiceError {
    ServiceError(
        ErrorCode::PermissionDenied,
        "无法访问 NextMoe 的系统凭据库。",
    )
}
impl ApplicationVault {
    fn new() -> Result<Self> {
        keyring::Entry::new(SERVICE, APPLICATION_ID)
            .map(Self)
            .map_err(|_| vault_error())
    }
}
impl Vault for ApplicationVault {
    fn read(&self) -> Result<Option<String>> {
        match self.0.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(vault_error()),
        }
    }
    fn write(&self, value: &str) -> Result<()> {
        self.0.set_password(value).map_err(|_| vault_error())
    }
    fn delete(&self) -> Result<()> {
        match self.0.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(vault_error()),
        }
    }
}

fn validate(key: &str) -> Result<&str> {
    let key = credential::validate(key)?;
    if !(key.starts_with("nmk_live_") || key.starts_with("nmk_test_"))
        || key.len() < 20
        || key.len() > 512
    {
        return Err(invalid("请输入有效的 NextMoe 应用密钥。"));
    }
    Ok(key)
}

pub(crate) fn key() -> Result<Option<String>> {
    if cfg!(test) {
        return Ok(None);
    }
    ApplicationVault::new()?.read()
}

pub(crate) fn authorize(request: RequestBuilder, key: Option<&str>) -> Result<RequestBuilder> {
    let Some(key) = key else {
        return Ok(request);
    };
    let key = validate(key)?;
    let mut value = HeaderValue::from_str(&format!("Bearer {key}"))
        .map_err(|_| invalid("NextMoe 应用密钥格式无效。"))?;
    value.set_sensitive(true);
    Ok(request.header(AUTHORIZATION, value))
}

#[derive(Serialize)]
pub struct AccessStatus {
    pub application_id: &'static str,
    pub configured: bool,
    pub rate_limit_policy: Option<String>,
}

/// Used by the local provisioning utility; verifies catalog:read before saving.
pub fn configure(key: &str) -> Result<AccessStatus> {
    configure_with(&ApplicationVault::new()?, key, |key| {
        let client = network::builder()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("NekoBox/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| {
                ServiceError(ErrorCode::NetworkUnavailable, "无法初始化 NextMoe 连接。")
            })?;
        let response = authorize(
            client
                .get("https://api.nextmoe.dev/v2/catalog/works?limit=1&fields=id&nsfw=true")
                .timeout(std::time::Duration::from_secs(20)),
            Some(key),
        )?
        .send()
        .map_err(|_| {
            ServiceError(
                ErrorCode::NetworkUnavailable,
                "NextMoe 连接失败，密钥未保存。",
            )
        })?;
        let policy = response
            .headers()
            .get("RateLimit-Policy")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        match response.status().as_u16() {
            200 => {
                let value = response
                    .json::<serde_json::Value>()
                    .map_err(|_| invalid("NextMoe 验证响应格式无效，密钥未保存。"))?;
                if value["object"] != "list" || !value["items"].is_array() {
                    return Err(invalid("NextMoe 验证响应格式无效，密钥未保存。"));
                }
                Ok(policy)
            }
            401 => Err(ServiceError(
                ErrorCode::PermissionDenied,
                "NextMoe 应用密钥无效或已被吊销，密钥未保存。",
            )),
            403 => Err(ServiceError(
                ErrorCode::PermissionDenied,
                "NextMoe 应用密钥缺少 catalog:read 权限，密钥未保存。",
            )),
            429 => Err(ServiceError(
                ErrorCode::RateLimited,
                "NextMoe 请求达到限额，请稍后重试，密钥未保存。",
            )),
            _ => Err(ServiceError(
                ErrorCode::NetworkUnavailable,
                "NextMoe 服务暂不可用，密钥未保存。",
            )),
        }
    })
}

fn configure_with(
    vault: &impl Vault,
    key: &str,
    verify: impl FnOnce(&str) -> Result<Option<String>>,
) -> Result<AccessStatus> {
    let key = validate(key)?;
    let policy = verify(key)?;
    vault.write(key)?;
    Ok(AccessStatus {
        application_id: APPLICATION_ID,
        configured: true,
        rate_limit_policy: policy,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const KEY: &str = "nmk_test_fixture_not_a_real_private_key";
    #[test]
    fn requests_are_anonymous_without_key_and_sensitive_with_key() {
        let client = reqwest::blocking::Client::new();
        let anonymous = authorize(client.get("https://api.nextmoe.dev/v2/catalog/works"), None)
            .unwrap()
            .build()
            .unwrap();
        assert!(!anonymous.headers().contains_key(AUTHORIZATION));
        let request = authorize(
            client.get("https://api.nextmoe.dev/v2/catalog/works"),
            Some(KEY),
        )
        .unwrap()
        .build()
        .unwrap();
        assert_eq!(request.headers()[AUTHORIZATION], format!("Bearer {KEY}"));
        assert!(request.headers()[AUTHORIZATION].is_sensitive());
        assert!(!format!("{:?}", request.headers()).contains(KEY));
    }
    #[test]
    fn verifies_before_saving_and_does_not_return_key() {
        let vault = credential::MemoryVault::default();
        let status =
            configure_with(&vault, KEY, |_| Ok(Some("60;w=60, 50000;w=86400".into()))).unwrap();
        assert_eq!(vault.read().unwrap().as_deref(), Some(KEY));
        assert!(!serde_json::to_string(&status).unwrap().contains(KEY));
        assert!(
            configure_with(&vault, "nmk_test_other_private_fixture_key", |_| Err(
                invalid("denied")
            ))
            .is_err()
        );
        assert_eq!(vault.read().unwrap().as_deref(), Some(KEY));
        for invalid in ["", "Bearer fixture", "nmk_live_bad\r\nHeader:value"] {
            assert!(
                configure_with(&vault, invalid, |_| panic!("invalid key must not be sent"))
                    .is_err()
            );
        }
    }
}
