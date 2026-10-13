//! Recognition of retired encrypted packages for a clear migration error.
use super::{invalid, Result};
pub fn encrypted(bytes: &[u8]) -> bool {
    bytes.starts_with(b"GMBKENC1")
}
pub fn open(bytes: &[u8], _password: &str) -> Result<Vec<u8>> {
    if encrypted(bytes) {
        return Err(invalid(
            "密码加密备份已停止支持，请使用旧版软件恢复后重新导出。",
        ));
    }
    Ok(bytes.to_vec())
}
