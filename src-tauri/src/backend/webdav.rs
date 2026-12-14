//! WebDAV snapshots: unique objects, temporary upload + non-overwriting MOVE.
use super::*;
use super::{
    application_backup::{self, Backup, Config},
    credential::{NativeVault, Vault},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    time::Duration,
};
#[derive(Deserialize)]
pub struct LocalRequest {
    pub backup_id: String,
}
#[derive(Deserialize)]
pub struct RemoteRequest {
    pub file_name: String,
    pub password: Option<String>,
}
#[derive(Serialize)]
pub struct RemoteBackup {
    pub file_name: String,
}
pub fn base(c: &Config) -> Result<reqwest::Url> {
    let mut url =
        reqwest::Url::parse(&c.webdav_url).map_err(|_| invalid("请输入有效的 WebDAV 地址。"))?;
    if !["http", "https"].contains(&url.scheme())
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid("WebDAV 地址只接受不含账号的 HTTP/HTTPS 地址。"));
    }
    super::network::require_secure_storage(&url)?;
    let prefix = url.path().trim_end_matches('/').to_owned();
    url.set_path(&format!("{prefix}/"));
    let parts = c.webdav_directory.trim_matches('/');
    if !parts.is_empty() {
        if !super::saves::files::valid_name(parts) {
            return Err(invalid("WebDAV 目录应为相对目录，不包含上级路径。"));
        }
        {
            let mut segments = url
                .path_segments_mut()
                .map_err(|_| invalid("WebDAV 目录无效。"))?;
            segments.pop_if_empty();
            for p in parts.split('/') {
                segments.push(p);
            }
            segments.push("");
        }
    }
    Ok(url)
}
fn file_name(name: &str) -> Result<()> {
    let Some(id) = name
        .strip_prefix("GalgameManager-")
        .and_then(|s| s.strip_suffix(".gmbak"))
    else {
        return Err(invalid("云备份文件名无效。"));
    };
    uuid::Uuid::parse_str(id).map_err(|_| invalid("云备份标识无效。"))?;
    Ok(())
}
fn config(b: &Backend) -> Result<Config> {
    b.database()?
        .setting(application_backup::KEY)?
        .ok_or_else(|| invalid("请先保存 WebDAV 配置。"))
}
fn client() -> Result<reqwest::blocking::Client> {
    super::network::builder()
        .connect_timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| invalid("云连接初始化失败。"))
}
fn request(
    b: &Backend,
    c: &Config,
    method: reqwest::Method,
    url: reqwest::Url,
) -> Result<reqwest::blocking::RequestBuilder> {
    let password = if c.webdav_username.is_empty() {
        None
    } else {
        let raw = NativeVault::new(b, "dev.galgame.manager.webdav")?.read()?;
        if let Some(raw) = raw {
            let value: serde_json::Value = serde_json::from_str(&raw)
                .map_err(|_| invalid("WebDAV 凭据格式无效，请重新保存密码。"))?;
            if value["url"].as_str() != Some(c.webdav_url.as_str())
                || value["username"].as_str() != Some(c.webdav_username.as_str())
            {
                return Err(invalid("WebDAV 密码不属于当前地址或账户，请重新输入。"));
            }
            Some(
                value["password"]
                    .as_str()
                    .ok_or_else(|| invalid("WebDAV 密码无效。"))?
                    .to_owned(),
            )
        } else {
            None
        }
    };
    let r = client()?.request(method, url);
    Ok(if !c.webdav_username.is_empty() || password.is_some() {
        r.basic_auth(&c.webdav_username, password)
    } else {
        r
    })
}
fn send(r: reqwest::blocking::RequestBuilder) -> Result<reqwest::blocking::Response> {
    let response = r.send().map_err(|_| {
        ServiceError(
            ErrorCode::NetworkUnavailable,
            "WebDAV 请求失败，请检查地址、代理和网络。",
        )
    })?;
    if !response.status().is_success() {
        return Err(ServiceError(
            ErrorCode::NetworkUnavailable,
            "WebDAV 返回错误，请检查权限、目录和账号。",
        ));
    }
    Ok(response)
}
fn bounded(response: reqwest::blocking::Response, limit: u64) -> Result<Vec<u8>> {
    if response.content_length().is_some_and(|n| n > limit) {
        return Err(invalid("云端响应超过大小限制。"));
    }
    let mut bytes = Vec::new();
    response
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid("云端下载中断。"))?;
    if bytes.len() as u64 > limit {
        return Err(invalid("云端响应超过大小限制。"));
    }
    Ok(bytes)
}

struct PartialDownload {
    path: PathBuf,
}

impl PartialDownload {
    fn new(path: PathBuf) -> Self {
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for PartialDownload {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn response_stamp(response: reqwest::blocking::Response, limit: u64) -> Result<(u64, String)> {
    let expected = response.content_length();
    if expected.is_some_and(|value| value > limit) {
        return Err(invalid("云端文件超过当前备份大小上限。"));
    }
    let mut response = response.take(limit.saturating_add(1));
    let mut hash = Sha256::new();
    let mut size = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = response
            .read(&mut buffer)
            .map_err(|_| invalid("云端下载中断。"))?;
        if read == 0 {
            break;
        }
        size = size
            .checked_add(read as u64)
            .ok_or_else(|| invalid("云端文件大小溢出。"))?;
        if size > limit {
            return Err(invalid("云端文件超过当前备份大小上限。"));
        }
        hash.update(&buffer[..read]);
    }
    if expected.is_some_and(|value| value != size) {
        return Err(invalid("云端响应长度与实际内容不一致。"));
    }
    Ok((size, format!("{:x}", hash.finalize())))
}

fn download_to_partial(
    response: reqwest::blocking::Response,
    directory: &Path,
    limit: u64,
) -> Result<(PartialDownload, u64, String)> {
    let expected = response.content_length();
    if expected.is_some_and(|value| value > limit) {
        return Err(invalid("云端文件超过当前备份大小上限。"));
    }
    let partial = PartialDownload::new(directory.join(format!(".{}.partial", id())));
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(partial.path())
        .map_err(|_| invalid("下载临时文件无法创建。"))?;
    let mut response = response.take(limit.saturating_add(1));
    let mut hash = Sha256::new();
    let mut size = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = response
            .read(&mut buffer)
            .map_err(|_| invalid("云端下载中断。"))?;
        if read == 0 {
            break;
        }
        size = size
            .checked_add(read as u64)
            .ok_or_else(|| invalid("云端文件大小溢出。"))?;
        if size > limit {
            return Err(invalid("云端文件超过当前备份大小上限。"));
        }
        output
            .write_all(&buffer[..read])
            .map_err(|_| invalid("下载临时文件无法写入。"))?;
        hash.update(&buffer[..read]);
    }
    if expected.is_some_and(|value| value != size) {
        return Err(invalid("云端响应长度与实际内容不一致。"));
    }
    output
        .sync_all()
        .map_err(|_| invalid("下载临时文件无法完成写入。"))?;
    Ok((partial, size, format!("{:x}", hash.finalize())))
}

fn cleanup_remote(b: &Backend, c: &Config, temporary: &reqwest::Url) -> Result<()> {
    let response = request(b, c, reqwest::Method::DELETE, temporary.clone())?
        .send()
        .map_err(|_| invalid("云端临时对象清理失败。"))?;
    if response.status().is_success() || response.status().as_u16() == 404 {
        Ok(())
    } else {
        Err(invalid("云端临时对象清理失败，请检查目录权限。"))
    }
}

fn cleanup_failure(
    b: &Backend,
    c: &Config,
    temporary: &reqwest::Url,
    failure: ServiceError,
) -> ServiceError {
    cleanup_remote(b, c, temporary).err().unwrap_or(failure)
}

fn publish_partial(
    partial: &PartialDownload,
    destination: &Path,
    expected_size: u64,
    expected_sha256: &str,
    limit: u64,
) -> Result<bool> {
    if super::backup_archive::publish_verified_archive(partial.path(), destination).is_ok() {
        return Ok(true);
    }
    let stamp = super::saves::files::digest(destination, limit)
        .map_err(|_| invalid("下载文件无法完成正式发布。"))?;
    if stamp.size_bytes != expected_size || stamp.sha256 != expected_sha256 {
        return Err(invalid("已有同名下载不同，未覆盖。"));
    }
    Ok(false)
}

fn collection(b: &Backend, c: &Config) -> Result<reqwest::Url> {
    let url = base(c)?;
    // Create only the configured directory, including intermediate user-specified segments.
    let mut parent = c.clone();
    parent.webdav_directory.clear();
    let mut current = base(&parent)?;
    for part in c
        .webdav_directory
        .trim_matches('/')
        .split('/')
        .filter(|p| !p.is_empty())
    {
        {
            let mut segments = current
                .path_segments_mut()
                .map_err(|_| invalid("目录地址无效。"))?;
            segments.pop_if_empty().push(part).push("");
        }
        let response = request(
            b,
            c,
            reqwest::Method::from_bytes(b"MKCOL").unwrap(),
            current.clone(),
        )?
        .send()
        .map_err(|_| invalid("云端目录创建失败。"))?;
        if !response.status().is_success() && response.status().as_u16() != 405 {
            return Err(invalid("WebDAV 目录无法创建，请检查权限。"));
        }
    }
    Ok(url)
}
pub fn list(b: &Backend) -> Result<Vec<RemoteBackup>> {
    let c = config(b)?;
    let url = base(&c)?;
    let response=send(request(b,&c,reqwest::Method::from_bytes(b"PROPFIND").unwrap(),url.clone())?.header("Depth","1").header("Content-Type","application/xml; charset=utf-8").body("<?xml version=\"1.0\"?><d:propfind xmlns:d=\"DAV:\"><d:prop><d:resourcetype/></d:prop></d:propfind>"))?;
    let body = bounded(response, 4 * 1024 * 1024)?;
    let mut reader = quick_xml::Reader::from_reader(body.as_slice());
    let mut names = std::collections::BTreeSet::new();
    loop {
        match reader
            .read_event()
            .map_err(|_| invalid("WebDAV 列表 XML 无效。"))?
        {
            quick_xml::events::Event::Start(e) if e.local_name().as_ref() == "href" => {
                let text = reader
                    .read_text(e.name())
                    .map_err(|_| invalid("WebDAV 条目无效。"))?;
                let href = quick_xml::escape::unescape(&text)
                    .map_err(|_| invalid("云端路径编码无效。"))?;
                let remote = url.join(&href).map_err(|_| invalid("云端条目路径无效。"))?;
                if remote.origin() != url.origin()
                    || remote.query().is_some()
                    || remote.fragment().is_some()
                {
                    continue;
                }
                let Some(name) = remote.path().strip_prefix(url.path()) else {
                    continue;
                };
                if !name.contains('/') && file_name(name).is_ok() {
                    names.insert(name.to_owned());
                }
            }
            quick_xml::events::Event::DocType(_) => {
                return Err(invalid("WebDAV 响应不得包含外部实体。"))
            }
            quick_xml::events::Event::Eof => break,
            _ => {}
        }
    }
    Ok(names
        .into_iter()
        .rev()
        .map(|file_name| RemoteBackup { file_name })
        .collect())
}
pub fn test(b: &Backend) -> Result<bool> {
    let c = config(b)?;
    collection(b, &c)?;
    list(b)?;
    Ok(true)
}
fn begin(b: &Backend, phase: &str) -> Result<()> {
    let mut m = b.backups.lock().map_err(|_| invalid("备份服务不可用。"))?;
    if m.state.running {
        return Err(invalid("已有备份或云任务正在进行。"));
    }
    m.state.running = true;
    m.state.phase = phase.into();
    m.state.cloud_status = phase.into();
    Ok(())
}
fn finish(b: &Backend, result: &Result<impl Sized>, success: &str) {
    if let Ok(mut m) = b.backups.lock() {
        m.state.running = false;
        m.state.phase = "idle".into();
        match result {
            Ok(_) => {
                m.state.cloud_status = success.into();
                m.state.message = "云备份操作已完成".into();
                if success == "uploaded" {
                    m.state.last_upload_at = Some(now());
                }
            }
            Err(e) => {
                m.state.cloud_status = "failed".into();
                m.state.message = e.1.into();
            }
        }
    }
}
pub fn upload(b: &Backend, q: LocalRequest) -> Result<bool> {
    begin(b, "uploading")?;
    let result = (|| {
        let backup = application_backup::list(b)?
            .into_iter()
            .find(|v| v.backup_id == q.backup_id)
            .ok_or_else(missing)?;
        let path = Path::new(&backup.path);
        super::saves::files::ancestors(path)?;
        let limit = application_backup::webdav_max_archive_bytes(b)?;
        let metadata = fs::metadata(path).map_err(|_| invalid("本地备份无法读取。"))?;
        if !metadata.is_file() || metadata.len() > limit {
            return Err(invalid("备份超过当前允许的上传大小限制。"));
        }
        let mut file = File::open(path).map_err(|_| invalid("本地备份无法读取。"))?;
        let stamp = super::saves::files::digest_reader(&mut file, limit)
            .map_err(|_| invalid("本地备份超过当前允许的上传大小限制。"))?;
        if stamp.size_bytes != backup.size_bytes || stamp.sha256 != backup.sha256 {
            return Err(invalid("本地备份已改变，未上传。"));
        }
        file.rewind().map_err(|_| invalid("本地备份无法读取。"))?;
        let c = config(b)?;
        let root = collection(b, &c)?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| invalid("备份名称无效。"))?;
        file_name(name)?;
        let destination = root.join(name).map_err(|_| invalid("云端目标无效。"))?;
        let temp = root
            .join(&format!(".{}.uploading", id()))
            .map_err(|_| invalid("云端临时路径无效。"))?;
        send(
            request(b, &c, reqwest::Method::PUT, temp.clone())?
                .header("Content-Type", "application/octet-stream")
                .header(
                    reqwest::header::CONTENT_LENGTH,
                    stamp.size_bytes.to_string(),
                )
                .body(file),
        )
        .map_err(|failure| cleanup_failure(b, &c, &temp, failure))?;
        let move_request = match request(
            b,
            &c,
            reqwest::Method::from_bytes(b"MOVE").unwrap(),
            temp.clone(),
        ) {
            Ok(request) => request,
            Err(failure) => return Err(cleanup_failure(b, &c, &temp, failure)),
        };
        let moved = match move_request
            .header("Destination", destination.as_str())
            .header("Overwrite", "F")
            .send()
        {
            Ok(response) => response,
            Err(_) => {
                let failure = invalid("云端上传完成，但重命名未成功，可重试本地包。");
                return Err(cleanup_failure(b, &c, &temp, failure));
            }
        };
        if !moved.status().is_success() {
            if moved.status().as_u16() != 412 {
                let failure = invalid("云端上传暂未完成，本地包已保留。");
                return Err(cleanup_failure(b, &c, &temp, failure));
            }
            let get_request = match request(b, &c, reqwest::Method::GET, destination.clone()) {
                Ok(request) => request,
                Err(failure) => return Err(cleanup_failure(b, &c, &temp, failure)),
            };
            let existing = match send(get_request) {
                Ok(response) => response,
                Err(failure) => return Err(cleanup_failure(b, &c, &temp, failure)),
            };
            let existing = match response_stamp(existing, limit) {
                Ok(existing) => existing,
                Err(failure) => return Err(cleanup_failure(b, &c, &temp, failure)),
            };
            if existing != (stamp.size_bytes, stamp.sha256.clone()) {
                let failure = invalid("云端已有同名不同内容，未覆盖。");
                return Err(cleanup_failure(b, &c, &temp, failure));
            }
            cleanup_remote(b, &c, &temp)?;
        }
        // The application never deletes completed cloud objects.
        b.database()?
            .put_setting(&format!("backup.uploaded.{}", backup.backup_id), &now())?;
        Ok(true)
    })();
    finish(b, &result, "uploaded");
    result
}
pub fn download(b: &Backend, q: RemoteRequest) -> Result<Backup> {
    file_name(&q.file_name)?;
    begin(b, "downloading")?;
    let result = (|| {
        let limit = application_backup::webdav_max_archive_bytes(b)?;
        let c = config(b)?;
        let url = base(&c)?
            .join(&q.file_name)
            .map_err(|_| invalid("下载地址无效。"))?;
        let dir = b.data_directory.join("cloud-downloads");
        fs::create_dir_all(&dir).map_err(|_| invalid("下载目录无法创建。"))?;
        super::saves::files::ancestors(&dir)?;
        let response = send(request(b, &c, reqwest::Method::GET, url)?)?;
        let (partial, size_bytes, sha256) = download_to_partial(response, &dir, limit)?;
        let mut info = application_backup::webdav_preflight_downloaded(
            b,
            partial.path(),
            q.password.as_deref(),
        )?;
        if info.size_bytes != size_bytes || info.sha256 != sha256 {
            return Err(invalid("下载文件的校验信息不一致。"));
        }
        let path = dir.join(format!("GalgameManager-{}.gmbak", info.backup_id));
        info.path = path_text(&path)?;
        info.reason = "cloud_download".into();
        let mut history: Vec<Backup> = b.database()?.setting("backup.history")?.unwrap_or_default();
        let published_new = publish_partial(&partial, &path, size_bytes, &sha256, limit)?;
        if !history.iter().any(|v| v.path == info.path) {
            history.insert(0, info.clone());
            history.truncate(10000);
            if let Err(error) = b.database()?.put_setting("backup.history", &history) {
                if published_new {
                    let _ = fs::remove_file(&path);
                }
                return Err(error);
            }
        }
        Ok(info)
    })();
    finish(b, &result, "downloaded");
    result
}
#[cfg(test)]
#[path = "webdav/streaming_tests.rs"]
mod streaming_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{Arc, Mutex},
        time::Instant,
    };
    #[test]
    fn webdav_upload_list_and_download_use_real_local_http_and_never_overwrite() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let halted = stop.clone();
        let objects = Arc::new(Mutex::new(
            std::collections::BTreeMap::<String, Vec<u8>>::new(),
        ));
        let store = objects.clone();
        let server = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(30);
            while !halted.load(std::sync::atomic::Ordering::Relaxed) && Instant::now() < deadline {
                let (mut socket, _) = match listener.accept() {
                    Ok(v) => v,
                    Err(_) => {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut data = Vec::new();
                let mut chunk = [0u8; 4096];
                let boundary = loop {
                    let n = match socket.read(&mut chunk) {
                        Ok(n) => n,
                        Err(error)
                            if data.is_empty()
                                && matches!(
                                    error.kind(),
                                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                                ) =>
                        {
                            break 0
                        }
                        Err(error) => panic!("HTTP fixture header: {error}"),
                    };
                    if n == 0 {
                        break 0;
                    }
                    data.extend_from_slice(&chunk[..n]);
                    if let Some(i) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                };
                if boundary == 0 {
                    continue;
                }
                let header = String::from_utf8(data[..boundary].to_vec()).unwrap();
                let mut line = header.lines().next().unwrap().split_whitespace();
                let method = line.next().unwrap();
                let path = line.next().unwrap().to_owned();
                let length = header
                    .lines()
                    .filter_map(|l| l.split_once(':'))
                    .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                    .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                while data.len() < boundary + length {
                    let n = socket.read(&mut chunk).unwrap();
                    if n == 0 {
                        break;
                    }
                    data.extend_from_slice(&chunk[..n]);
                }
                let mut objects = store.lock().unwrap();
                let (status, body) = match method {
                    "PUT" => {
                        objects.insert(path, data[boundary..boundary + length].to_vec());
                        ("201 Created", Vec::new())
                    }
                    "MOVE" => {
                        assert!(header
                            .lines()
                            .any(|l| l.eq_ignore_ascii_case("overwrite: F")));
                        let destination = header
                            .lines()
                            .filter_map(|l| l.split_once(':'))
                            .find(|(k, _)| k.eq_ignore_ascii_case("destination"))
                            .map(|(_, v)| reqwest::Url::parse(v.trim()).unwrap().path().to_owned())
                            .unwrap();
                        if objects.contains_key(&destination) {
                            ("412 Precondition Failed", Vec::new())
                        } else {
                            let value = objects.remove(&path).unwrap();
                            objects.insert(destination, value);
                            ("201 Created", Vec::new())
                        }
                    }
                    "PROPFIND" => {
                        assert!(header.lines().any(|l| l.eq_ignore_ascii_case("depth: 1")));
                        let entries = objects
                            .keys()
                            .map(|n| format!("<x:response><x:href>{n}</x:href></x:response>"))
                            .collect::<String>();
                        (
                            "207 Multi-Status",
                            format!("<x:multistatus xmlns:x=\"DAV:\">{entries}</x:multistatus>")
                                .into_bytes(),
                        )
                    }
                    "GET" => objects
                        .get(&path)
                        .cloned()
                        .map(|v| ("200 OK", v))
                        .unwrap_or(("404 Not Found", Vec::new())),
                    "DELETE" => {
                        objects.remove(&path);
                        ("204 No Content", Vec::new())
                    }
                    "MKCOL" => ("201 Created", Vec::new()),
                    _ => ("405 Method Not Allowed", Vec::new()),
                };
                socket
                    .write_all(
                        format!(
                            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .unwrap();
                socket.write_all(&body).unwrap();
            }
        });
        let root = std::env::temp_dir().join(format!("gm-webdav-{}", id()));
        fs::create_dir_all(&root).unwrap();
        let b = Backend::open(root.join("data")).unwrap();
        let c = Config {
            webdav_url: format!("http://{address}/"),
            ..Config::default()
        };
        b.database()
            .unwrap()
            .put_setting(application_backup::KEY, &c)
            .unwrap();
        assert!(test(&b).unwrap());
        let original = application_backup::create(
            &b,
            application_backup::CreateRequest {
                categories: vec!["metadata".into()],
                directory: root.to_str().unwrap().into(),
                password: None,
                mode: application_backup::BackupMode::LibraryExport,
            },
        )
        .unwrap();
        assert!(upload(
            &b,
            LocalRequest {
                backup_id: original.backup_id.clone()
            }
        )
        .unwrap());
        let files = list(&b).unwrap();
        assert_eq!(files.len(), 1);
        let restored = download(
            &b,
            RemoteRequest {
                file_name: files[0].file_name.clone(),
                password: None,
            },
        )
        .unwrap();
        assert_eq!(restored.sha256, original.sha256);
        assert!(upload(
            &b,
            LocalRequest {
                backup_id: original.backup_id
            }
        )
        .unwrap());
        // Automatic WebDAV selection uses the same uploader, retaining a local package.
        let c = Config {
            automatic: true,
            on_startup: true,
            automatic_destination: application_backup::AutomaticDestination::Webdav,
            webdav_url: format!("http://{address}/"),
            ..Config::default()
        };
        b.database()
            .unwrap()
            .put_setting(application_backup::KEY, &c)
            .unwrap();
        application_backup::trigger(&b, "startup");
        let deadline = Instant::now() + Duration::from_secs(5);
        while b
            .database()
            .unwrap()
            .setting::<String>("backup.last_auto")
            .unwrap()
            .is_none()
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(b
            .database()
            .unwrap()
            .setting::<String>("backup.last_auto")
            .unwrap()
            .is_some());
        assert_eq!(
            objects
                .lock()
                .unwrap()
                .keys()
                .filter(|name| name.ends_with(".gmbak"))
                .count(),
            2
        );
        assert!(application_backup::list(&b)
            .unwrap()
            .iter()
            .any(|v| v.reason == "startup" && Path::new(&v.path).is_file()));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        server.join().unwrap();
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn cloud_paths_reject_cross_origin_queries_credentials_and_parent_directories() {
        let mut c = Config {
            webdav_url: "https://user:secret@example.test/dav".into(),
            ..Config::default()
        };
        assert!(base(&c).is_err());
        c.webdav_url = "https://example.test/dav?secret=value".into();
        assert!(base(&c).is_err());
        c.webdav_url = "https://example.test/dav".into();
        c.webdav_directory = "../other".into();
        assert!(base(&c).is_err());
        c.webdav_directory = "备份/游戏".into();
        assert!(base(&c).unwrap().as_str().contains("%"));
        assert!(file_name("../private.gmbak").is_err());
    }
}
