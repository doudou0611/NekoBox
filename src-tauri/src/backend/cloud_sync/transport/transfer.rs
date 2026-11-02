//! Bounded streaming downloads and durable S3 multipart uploads.
use super::*;
use crate::backend::{permission, scanner, Backend};
use std::{
    fs::{self, File, OpenOptions},
    io::{Seek, SeekFrom, Write},
    path::Path,
};

const PART_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
struct Part {
    number: usize,
    etag: String,
    sha256: String,
}

#[derive(Serialize, Deserialize)]
struct Multipart {
    upload_id: String,
    sha256: String,
    size: u64,
    parts: Vec<Part>,
    #[serde(default)]
    completed: bool,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct DownloadIdentity {
    size: u64,
    etag: Option<String>,
}

pub(crate) fn file_hash(path: &Path) -> Result<(u64, String)> {
    let mut file = File::open(path).map_err(|_| permission("无法读取同步文件。"))?;
    let mut hash = Sha256::new();
    let mut size = 0;
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|_| permission("无法读取同步文件。"))?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
        size += count as u64;
    }
    Ok((size, format!("{:x}", hash.finalize())))
}

fn local_file(path: &Path, append: bool) -> Result<File> {
    if let Ok(metadata) = fs::symlink_metadata(path) {
        if scanner::linked(&metadata) || !metadata.is_file() {
            return Err(permission("同步临时文件不能是链接或特殊文件。"));
        }
    }
    OpenOptions::new()
        .write(true)
        .create(true)
        .append(append)
        .truncate(!append)
        .open(path)
        .map_err(|_| permission("无法写入同步临时文件。"))
}

fn xml_value(bytes: &[u8], element: &str) -> Result<String> {
    let mut reader = Reader::from_reader(bytes);
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) if tag.local_name().as_ref() == element => {
                return xml_text(&mut reader, &tag)
            }
            Ok(Event::Eof) | Err(_) => return Err(response_error("S3 分片响应无效。")),
            _ => {}
        }
    }
}

impl Storage {
    fn file_request(&self, method: Method, name: &str, timeout: u64) -> Result<RequestBuilder> {
        match self.provider {
            Provider::S3 => {
                let (url, uri) = self.s3_url(&self.s3_key(name), &[])?;
                self.signed_s3_request(method, &url, &uri, EMPTY_SHA256, timeout)
            }
            Provider::WebDav => self.webdav_request(method, self.webdav_object_url(name)?, timeout),
        }
    }

    /// Resume a partial immutable object. A server ignoring Range restarts safely.
    pub fn download_file(&self, name: &str, partial: &Path, limit: u64) -> Result<u64> {
        validate_object_name(name)?;
        if self.provider == Provider::WebDav {
            self.ensure_webdav_collection()?;
        }
        let response = send_with_transient_retry(|| self.file_request(Method::HEAD, name, 30))?;
        require_status(response.status(), "无法读取云端原图信息。")?;
        let size = response
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .ok_or_else(|| response_error("云端原图缺少有效的大小信息。"))?;
        if size > limit {
            return Err(response_error(if is_snapshot_name(name) {
                "设备快照超过 64 MiB 同步上限。"
            } else {
                "原图超过 512 MiB 同步上限，请减小图片后重试。"
            }));
        }
        let identity = DownloadIdentity {
            size,
            etag: response
                .headers()
                .get(reqwest::header::ETAG)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned),
        };
        let checkpoint = partial.with_extension("resume.json");
        let previous: Option<DownloadIdentity> = fs::read(&checkpoint)
            .ok()
            .and_then(|v| serde_json::from_slice(&v).ok());
        let mut offset = fs::symlink_metadata(partial)
            .ok()
            .filter(|m| m.is_file() && !scanner::linked(m))
            .map_or(0, |m| m.len());
        if previous.as_ref() != Some(&identity)
            || offset > size
            || identity.etag.is_none() && is_snapshot_name(name)
        {
            local_file(partial, false)?;
            offset = 0;
        }
        let mut meta = local_file(&checkpoint, false)?;
        meta.write_all(&serde_json::to_vec(&identity).unwrap())
            .map_err(|_| permission("无法保存下载断点。"))?;
        meta.sync_all()
            .map_err(|_| permission("无法保存下载断点。"))?;
        if offset == size {
            return Ok(size);
        }
        let response = send_with_transient_retry(|| {
            let mut request = self.file_request(Method::GET, name, 600)?;
            if offset > 0 {
                request = request.header(reqwest::header::RANGE, format!("bytes={offset}-"));
                if let Some(etag) = &identity.etag {
                    request = request.header(reqwest::header::IF_RANGE, etag);
                }
            }
            Ok(request)
        })?;
        let append = offset > 0 && response.status() == StatusCode::PARTIAL_CONTENT;
        if append {
            let expected = format!("bytes {offset}-{}/{size}", size - 1);
            if response
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                != Some(expected.as_str())
            {
                return Err(response_error("原图续传范围与断点不一致。"));
            }
        } else {
            require_object_status(response.status())?;
            offset = 0;
        }
        let mut file = local_file(partial, append)?;
        let count = std::io::copy(&mut response.take(size - offset + 1), &mut file)
            .map_err(|_| network_error())?;
        file.sync_all()
            .map_err(|_| permission("无法保存下载的原图。"))?;
        if count != size - offset {
            return Err(response_error("原图下载长度不符，保留断点后重试。"));
        }
        Ok(size)
    }

    fn verify_file(&self, name: &str, size: u64, hash: &str) -> Result<()> {
        let response = send_with_transient_retry(|| self.file_request(Method::GET, name, 600))?;
        require_object_status(response.status())?;
        let mut response = response.take(size + 1);
        let mut digest = Sha256::new();
        let mut length = 0u64;
        let mut buffer = [0; 64 * 1024];
        loop {
            let count = response.read(&mut buffer).map_err(|_| network_error())?;
            if count == 0 {
                break;
            }
            digest.update(&buffer[..count]);
            length += count as u64;
        }
        if length != size || format!("{:x}", digest.finalize()) != hash {
            return Err(response_error(
                "云端原图的 SHA-256 或大小校验失败，请重试该文件。",
            ));
        }
        Ok(())
    }

    pub fn upload_file(
        &self,
        backend: &Backend,
        scope: &str,
        name: &str,
        path: &Path,
        size: u64,
        hash: &str,
    ) -> Result<()> {
        validate_object_name(name)?;
        if self.provider == Provider::S3 && size > PART_BYTES {
            return self.multipart_file(backend, scope, name, path, size, hash);
        }
        if size <= PART_BYTES {
            let bytes = fs::read(path).map_err(|_| permission("无法读取本地原图。"))?;
            if bytes.len() as u64 != size || sha256_hex(&bytes) != hash {
                return Err(response_error("本地原图在上传期间发生变化。"));
            }
            self.put(name, bytes)?;
        } else {
            self.put_webdav_file(name, path, size)?;
        }
        self.verify_file(name, size, hash)
    }

    fn put_webdav_file(&self, name: &str, path: &Path, size: u64) -> Result<()> {
        self.ensure_webdav_collection()?;
        let destination = self.webdav_object_url(name)?;
        let temporary = self
            .webdav_collection
            .as_ref()
            .unwrap()
            .join(&format!(".upload-{}", uuid::Uuid::new_v4()))
            .map_err(|_| invalid("WebDAV 临时地址无效。"))?;
        let result = (|| {
            let response = send_with_transient_retry(|| {
                let file = File::open(path).map_err(|_| permission("无法读取本地原图。"))?;
                Ok(self
                    .webdav_request(Method::PUT, temporary.clone(), 600)?
                    .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
                    .body(reqwest::blocking::Body::sized(file, size)))
            })?;
            require_status(response.status(), "WebDAV 原图上传失败。")?;
            let response = send_with_rate_limit_retry(|| {
                Ok(self
                    .webdav_request(Method::from_bytes(b"MOVE").unwrap(), temporary.clone(), 60)?
                    .header("Destination", destination.as_str())
                    .header("Overwrite", "T"))
            })?;
            if !response.status().is_success() {
                return Err(webdav_move_error(response.status()));
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = self.delete_webdav_url(&temporary, 30);
        }
        result
    }

    fn multipart_file(
        &self,
        backend: &Backend,
        scope: &str,
        name: &str,
        path: &Path,
        size: u64,
        hash: &str,
    ) -> Result<()> {
        let state_key = format!("cloud_sync.multipart.{scope}.{hash}");
        let previous: Option<Multipart> = backend.database()?.setting(&state_key)?;
        let mut state = if let Some(state) = previous.filter(|s| s.sha256 == hash && s.size == size)
        {
            state
        } else {
            let (url, uri) = self.s3_url(&self.s3_key(name), &[("uploads", "")])?;
            let response = send_with_transient_retry(|| {
                self.signed_s3_request(Method::POST, &url, &uri, EMPTY_SHA256, 60)
            })?;
            require_status(response.status(), "无法开始 S3 分片上传。")?;
            let upload_id = xml_value(&bounded(response, LIST_LIMIT)?, "UploadId")?;
            if upload_id.is_empty() || upload_id.len() > MAX_CONTINUATION_TOKEN {
                return Err(response_error("S3 上传标识无效。"));
            }
            let state = Multipart {
                upload_id,
                sha256: hash.into(),
                size,
                parts: Vec::new(),
                completed: false,
            };
            backend.database()?.put_setting(&state_key, &state)?;
            state
        };
        if state.completed {
            let verified = self.verify_file(name, size, hash);
            if verified.as_ref().is_err_and(|error| {
                matches!(error.0, ErrorCode::InvalidResponse | ErrorCode::NotFound)
            }) {
                backend.database()?.delete_setting(&state_key)?;
            }
            return verified;
        }
        let total = size.div_ceil(PART_BYTES) as usize;
        // A response may have been lost after the server completed the object.
        if state.parts.len() == total && self.verify_file(name, size, hash).is_ok() {
            state.completed = true;
            backend.database()?.put_setting(&state_key, &state)?;
            return Ok(());
        }
        let mut file = File::open(path).map_err(|_| permission("无法读取本地原图。"))?;
        for number in 1..=total {
            let offset = (number - 1) as u64 * PART_BYTES;
            file.seek(SeekFrom::Start(offset))
                .map_err(|_| permission("无法定位原图分片。"))?;
            let mut bytes = Vec::with_capacity(PART_BYTES.min(size - offset) as usize);
            (&mut file)
                .take(PART_BYTES)
                .read_to_end(&mut bytes)
                .map_err(|_| permission("无法读取原图分片。"))?;
            let sha256 = sha256_hex(&bytes);
            if state
                .parts
                .iter()
                .any(|part| part.number == number && part.sha256 == sha256)
            {
                continue;
            }
            let number_text = number.to_string();
            let (url, uri) = self.s3_url(
                &self.s3_key(name),
                &[("partNumber", &number_text), ("uploadId", &state.upload_id)],
            )?;
            let response = send_with_transient_retry(|| {
                Ok(self
                    .signed_s3_request(Method::PUT, &url, &uri, &sha256, 180)?
                    .body(bytes.clone()))
            })?;
            if response.status() == StatusCode::NOT_FOUND {
                backend.database()?.delete_setting(&state_key)?;
                return Err(network_error());
            }
            require_status(response.status(), "S3 原图分片上传失败。")?;
            let etag = response
                .headers()
                .get(reqwest::header::ETAG)
                .and_then(|v| v.to_str().ok())
                .filter(|v| !v.is_empty() && v.len() <= 1024)
                .ok_or_else(|| response_error("S3 分片缺少 ETag 校验信息。"))?
                .to_owned();
            state.parts.retain(|part| part.number != number);
            state.parts.push(Part {
                number,
                etag,
                sha256,
            });
            state.parts.sort_by_key(|part| part.number);
            backend.database()?.put_setting(&state_key, &state)?;
        }
        if file_hash(path)? != (size, hash.to_owned()) {
            return Err(response_error("本地原图在上传期间发生变化。"));
        }
        let mut body = String::from("<CompleteMultipartUpload>");
        for part in &state.parts {
            body.push_str(&format!(
                "<Part><PartNumber>{}</PartNumber><ETag>{}</ETag></Part>",
                part.number,
                quick_xml::escape::escape(&part.etag)
            ));
        }
        body.push_str("</CompleteMultipartUpload>");
        let (url, uri) = self.s3_url(&self.s3_key(name), &[("uploadId", &state.upload_id)])?;
        let response = send_with_transient_retry(|| {
            Ok(self
                .signed_s3_request(Method::POST, &url, &uri, &sha256_hex(body.as_bytes()), 600)?
                .header(reqwest::header::CONTENT_TYPE, "application/xml")
                .body(body.clone()))
        })?;
        if response.status() == StatusCode::NOT_FOUND {
            if self.verify_file(name, size, hash).is_ok() {
                return Ok(());
            }
            backend.database()?.delete_setting(&state_key)?;
            return Err(network_error());
        }
        require_status(response.status(), "S3 原图分片合并失败。")?;
        let bytes = bounded(response, LIST_LIMIT)?;
        // CompleteMultipartUpload can return HTTP 200 containing an Error XML body.
        let mut reader = Reader::from_reader(bytes.as_slice());
        loop {
            match reader.read_event() {
                Ok(Event::Start(tag))
                    if tag.local_name().as_ref() == "CompleteMultipartUploadResult" =>
                {
                    break
                }
                Ok(Event::Start(tag)) if tag.local_name().as_ref() == "Error" => {
                    let code = xml_value(&bytes, "Code")?;
                    let kind = match code.as_str() {
                        "InternalError" | "ServiceUnavailable" => ErrorCode::NetworkUnavailable,
                        "SlowDown" => ErrorCode::RateLimited,
                        "AccessDenied" => ErrorCode::PermissionDenied,
                        _ => ErrorCode::InvalidResponse,
                    };
                    return Err(ServiceError(kind, "S3 分片合并未成功，请重试该原图。"));
                }
                Ok(Event::Decl(_) | Event::Text(_) | Event::Comment(_)) => {}
                _ => return Err(response_error("S3 分片合并未成功，请重试该原图。")),
            }
        }
        xml_value(&bytes, "ETag")?;
        state.completed = true;
        backend.database()?.put_setting(&state_key, &state)?;
        self.verify_file(name, size, hash)
    }
}
