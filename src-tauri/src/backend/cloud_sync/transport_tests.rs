use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

const SNAPSHOT_A: &str = "11111111-1111-4111-8111-111111111111.json";
const SNAPSHOT_B: &str = "22222222-2222-4222-8222-222222222222.json";
const COVER: &str = "cover-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.webp";

#[derive(Clone, Debug)]
struct RecordedRequest {
    method: String,
    target: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

struct MockResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

struct MockServer {
    base: String,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl MockServer {
    fn finish(mut self) -> Vec<RecordedRequest> {
        if let Some(thread) = self.thread.take() {
            thread.join().expect("mock server thread");
        }
        Arc::try_unwrap(self.requests)
            .expect("mock requests have one owner")
            .into_inner()
            .expect("mock requests lock")
    }
}

fn spawn_server<F>(expected: usize, handler: F) -> MockServer
where
    F: Fn(RecordedRequest) -> MockResponse + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
    let address = listener.local_addr().expect("mock server address");
    let requests = Arc::new(Mutex::new(Vec::with_capacity(expected)));
    let recorded = Arc::clone(&requests);
    let thread = thread::spawn(move || {
        for _ in 0..expected {
            let (mut stream, _) = listener.accept().expect("accept mock request");
            let request = read_request(&mut stream);
            let mut response = handler(request.clone());
            if request.method == "HEAD" {
                if !response
                    .headers
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                {
                    response
                        .headers
                        .push(("Content-Length".into(), response.body.len().to_string()));
                }
                response.body.clear();
            }
            recorded.lock().expect("record request").push(request);
            write_response(&mut stream, response);
        }
    });
    MockServer {
        base: format!("http://{address}"),
        requests,
        thread: Some(thread),
    }
}

fn read_request(stream: &mut TcpStream) -> RecordedRequest {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("request timeout");
    let mut bytes = Vec::new();
    let header_end = loop {
        if let Some(index) = find_subslice(&bytes, b"\r\n\r\n") {
            break index + 4;
        }
        let mut buffer = [0_u8; 4096];
        let count = stream.read(&mut buffer).expect("read headers");
        assert!(count > 0, "request ended before headers");
        bytes.extend_from_slice(&buffer[..count]);
    };
    let header_text = std::str::from_utf8(&bytes[..header_end]).expect("UTF-8 HTTP headers");
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next().expect("request line");
    let mut request_parts = request_line.split_whitespace();
    let method = request_parts.next().expect("method").to_owned();
    let target = request_parts.next().expect("target").to_owned();
    let mut headers = HashMap::new();
    for line in lines.filter(|line| !line.is_empty()) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
    }
    let content_length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    while bytes.len() < header_end + content_length {
        let mut buffer = [0_u8; 4096];
        let count = stream.read(&mut buffer).expect("read body");
        assert!(count > 0, "request ended before body");
        bytes.extend_from_slice(&buffer[..count]);
    }
    RecordedRequest {
        method,
        target,
        headers,
        body: bytes[header_end..header_end + content_length].to_vec(),
    }
}

fn write_response(stream: &mut TcpStream, response: MockResponse) {
    let reason = match response.status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        207 => "Multi-Status",
        302 => "Found",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        _ => "Response",
    };
    write!(
        stream,
        "HTTP/1.1 {} {}\r\nConnection: close\r\n",
        response.status, reason
    )
    .expect("write response head");
    if !response
        .headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("content-length"))
    {
        write!(stream, "Content-Length: {}\r\n", response.body.len()).unwrap();
    }
    for (name, value) in response.headers {
        write!(stream, "{name}: {value}\r\n").expect("write response header");
    }
    write!(stream, "\r\n").expect("finish response head");
    stream
        .write_all(&response.body)
        .expect("write response body");
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn response(status: u16, body: impl Into<Vec<u8>>) -> MockResponse {
    MockResponse {
        status,
        headers: vec![("Content-Type".into(), "application/xml".into())],
        body: body.into(),
    }
}

#[test]
fn streaming_download_resumes_after_disconnect_and_storage_recreation() {
    let requests = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&requests);
    let server = spawn_server(4, move |request| {
        let call = count.fetch_add(1, Ordering::SeqCst);
        let mut reply = response(200, b"abcdefghij".to_vec());
        reply.headers.push(("ETag".into(), "\"original\"".into()));
        if request.method == "GET" && call == 1 {
            reply.headers.push(("Content-Length".into(), "10".into()));
            reply.body = b"abcd".to_vec(); // Connection closes mid-body.
        } else if request.method == "GET" {
            assert_eq!(
                request.headers.get("range").map(String::as_str),
                Some("bytes=4-")
            );
            assert_eq!(
                request.headers.get("if-range").map(String::as_str),
                Some("\"original\"")
            );
            reply.status = 206;
            reply
                .headers
                .push(("Content-Range".into(), "bytes 4-9/10".into()));
            reply.body = b"efghij".to_vec();
        }
        reply
    });
    let root = std::env::temp_dir().join(format!("nekobox-resume-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let partial = root.join("original.part");
    let config = s3_config(server.base.clone(), "sync");
    assert!(Storage::new(&config, "secret")
        .unwrap()
        .download_file(COVER, &partial, 1024)
        .is_err());
    assert_eq!(std::fs::read(&partial).unwrap(), b"abcd");
    let size = Storage::new(&config, "secret")
        .unwrap()
        .download_file(COVER, &partial, 1024)
        .unwrap();
    assert_eq!(size, 10);
    assert_eq!(std::fs::read(&partial).unwrap(), b"abcdefghij");
    server.finish();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn download_restarts_when_server_ignores_range() {
    let server = spawn_server(4, move |request| {
        let mut reply = response(200, b"abcdefghij".to_vec());
        reply.headers.push(("ETag".into(), "same".into()));
        if request.method == "GET" && !request.headers.contains_key("range") {
            reply.headers.push(("Content-Length".into(), "10".into()));
            reply.body = b"abc".to_vec();
        }
        reply
    });
    let root = std::env::temp_dir().join(format!("nekobox-range-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let partial = root.join("original.part");
    let storage = Storage::new(&s3_config(server.base.clone(), "sync"), "secret").unwrap();
    assert!(storage.download_file(COVER, &partial, 1024).is_err());
    storage.download_file(COVER, &partial, 1024).unwrap();
    assert_eq!(std::fs::read(&partial).unwrap(), b"abcdefghij");
    server.finish();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn s3_multipart_upload_reuses_committed_parts_after_backend_restart() {
    use crate::backend::Backend;
    let bytes = Arc::new(vec![42u8; 9 * 1024 * 1024]);
    let remote = Arc::clone(&bytes);
    let hash = format!("{:x}", Sha256::digest(bytes.as_slice()));
    let name = format!("cover-{hash}.png");
    let part_two_attempts = Arc::new(AtomicUsize::new(0));
    let part_two = Arc::clone(&part_two_attempts);
    let server = spawn_server(6, move |request| {
        let url = reqwest::Url::parse(&format!("http://fixture{}", request.target)).unwrap();
        let query = url.query_pairs().collect::<HashMap<_, _>>();
        match request.method.as_str() {
            "POST" if query.contains_key("uploads") => response(200, b"<InitiateMultipartUploadResult><UploadId>resume&amp;id</UploadId></InitiateMultipartUploadResult>".to_vec()),
            "PUT" => {
                assert_eq!(query.get("uploadId").map(|value| value.as_ref()), Some("resume&id"));
                assert_eq!(request.headers.get("x-amz-content-sha256").unwrap(), &format!("{:x}", Sha256::digest(&request.body)));
                let number = query.get("partNumber").unwrap().as_ref();
                if number == "2" && part_two.fetch_add(1, Ordering::SeqCst) == 0 { return response(403, Vec::new()); }
                let mut reply = response(200, Vec::new());
                reply.headers.push(("ETag".into(), format!("\"part-{number}\"")));
                reply
            }
            "POST" => {
                let body = String::from_utf8(request.body).unwrap();
                assert!(body.contains("<PartNumber>1</PartNumber>"));
                assert!(body.contains("<PartNumber>2</PartNumber>"));
                assert!(body.contains("part-1"));
                response(200, b"<CompleteMultipartUploadResult><ETag>\"complete-2\"</ETag></CompleteMultipartUploadResult>".to_vec())
            }
            "GET" => response(200, remote.as_ref().clone()),
            method => panic!("unexpected multipart method {method}"),
        }
    });
    let root = std::env::temp_dir().join(format!("nekobox-multipart-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("original.png");
    std::fs::write(&path, bytes.as_slice()).unwrap();
    let storage = Storage::new(&s3_config(server.base.clone(), "sync"), "secret").unwrap();
    let scope = "a".repeat(64);
    let backend = Backend::open(root.join("data")).unwrap();
    let error = storage
        .upload_file(&backend, &scope, &name, &path, bytes.len() as u64, &hash)
        .unwrap_err();
    assert_eq!(error.0, ErrorCode::PermissionDenied);
    let state: serde_json::Value = backend
        .database()
        .unwrap()
        .setting(&format!("cloud_sync.multipart.{scope}.{hash}"))
        .unwrap()
        .unwrap();
    assert_eq!(state["parts"].as_array().unwrap().len(), 1);
    drop(backend);
    let reopened = Backend::open(root.join("data")).unwrap();
    storage
        .upload_file(&reopened, &scope, &name, &path, bytes.len() as u64, &hash)
        .unwrap();
    let requests = server.finish();
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.target.contains("partNumber=1"))
            .count(),
        1
    );
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.target.contains("uploads="))
            .count(),
        1
    );
    drop(reopened);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn s3_http_200_embedded_multipart_error_is_not_success() {
    use crate::backend::Backend;
    let bytes = vec![7u8; 9 * 1024 * 1024];
    let hash = format!("{:x}", Sha256::digest(&bytes));
    let server = spawn_server(4, |request| {
        if request.target.contains("uploads=") {
            response(200, b"<InitiateMultipartUploadResult><UploadId>failed-complete</UploadId></InitiateMultipartUploadResult>".to_vec())
        } else if request.method == "PUT" {
            let mut reply = response(200, Vec::new());
            reply.headers.push(("ETag".into(), "part".into()));
            reply
        } else {
            response(200, b"<Error><Code>InternalError</Code></Error>".to_vec())
        }
    });
    let root =
        std::env::temp_dir().join(format!("nekobox-multipart-error-{}", uuid::Uuid::new_v4()));
    let backend = Backend::open(root.join("data")).unwrap();
    let path = root.join("original.png");
    std::fs::write(&path, &bytes).unwrap();
    let storage = Storage::new(&s3_config(server.base.clone(), "sync"), "secret").unwrap();
    let error = storage
        .upload_file(
            &backend,
            &"a".repeat(64),
            &format!("cover-{hash}.png"),
            &path,
            bytes.len() as u64,
            &hash,
        )
        .unwrap_err();
    assert_eq!(error.0, ErrorCode::NetworkUnavailable);
    assert!(error.1.contains("分片合并"));
    server.finish();
    drop(backend);
    std::fs::remove_dir_all(root).unwrap();
}

fn verify_sigv4(request: &RecordedRequest, access_key: &str, secret: &str, region: &str) {
    let authorization = request
        .headers
        .get("authorization")
        .expect("SigV4 authorization header");
    let payload_hash = request
        .headers
        .get("x-amz-content-sha256")
        .expect("payload hash");
    let timestamp = request
        .headers
        .get("x-amz-date")
        .expect("request timestamp");
    let host = request.headers.get("host").expect("host header");
    let (path, query) = request
        .target
        .split_once('?')
        .unwrap_or((request.target.as_str(), ""));
    let mut query_parts = query
        .split('&')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    query_parts.sort_unstable();
    let canonical_query = query_parts.join("&");
    let canonical_headers =
        format!("host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{timestamp}\n");
    let signed_headers = "host;x-amz-content-sha256;x-amz-date";
    let canonical_request = format!(
        "{}\n{path}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}",
        request.method
    );
    let canonical_hash = independent_hex(&Sha256::digest(canonical_request.as_bytes()));
    let date = timestamp.get(..8).expect("timestamp date");
    let scope = format!("{date}/{region}/s3/aws4_request");
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{timestamp}\n{scope}\n{canonical_hash}");
    let date_key = independent_hmac(format!("AWS4{secret}").as_bytes(), date.as_bytes());
    let region_key = independent_hmac(&date_key, region.as_bytes());
    let service_key = independent_hmac(&region_key, b"s3");
    let signing_key = independent_hmac(&service_key, b"aws4_request");
    let expected = independent_hex(&independent_hmac(&signing_key, string_to_sign.as_bytes()));
    assert_eq!(
        authorization,
        &format!(
            "AWS4-HMAC-SHA256 Credential={access_key}/{scope}, SignedHeaders={signed_headers}, Signature={expected}"
        )
    );
}

fn independent_hmac(key: &[u8], value: &[u8]) -> Vec<u8> {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key);
    ring::hmac::sign(&key, value).as_ref().to_vec()
}

fn independent_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn upload_temporary_path(target: &str) -> bool {
    target
        .rsplit('/')
        .next()
        .and_then(|name| name.strip_prefix(".upload-"))
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
}

fn s3_config(endpoint: String, prefix: &str) -> StorageConfig {
    StorageConfig {
        provider: "r2".into(),
        endpoint,
        bucket: "syncbucket".into(),
        region: "auto".into(),
        prefix: prefix.into(),
        access_key_id: "AKIDEXAMPLE".into(),
        username: String::new(),
        path_style: true,
    }
}

fn webdav_config(endpoint: String, prefix: &str) -> StorageConfig {
    StorageConfig {
        provider: "webdav".into(),
        endpoint,
        bucket: String::new(),
        region: String::new(),
        prefix: prefix.into(),
        access_key_id: String::new(),
        username: "dav-user".into(),
        path_style: true,
    }
}

#[test]
fn sigv4_signing_key_matches_aws_reference_vector() {
    let key = aws_signing_key(
        "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
        "20120215",
        "us-east-1",
        "iam",
    );
    assert_eq!(
        hex(&key),
        "f4780e2d9f65fa895f9c67b32ce1baf0b0d8a43505a000a1a9e090d414db404d"
    );
}

#[test]
fn sigv4_authorization_matches_fixed_s3_reference() {
    assert_eq!(
        sigv4_authorization(
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
            "us-east-1",
            "20130524T000000Z",
            "GET",
            "/bucket/nekobox-sync/11111111-1111-4111-8111-111111111111.json",
            "",
            "s3.amazonaws.com",
            EMPTY_SHA256,
        ),
        "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, \
         SignedHeaders=host;x-amz-content-sha256;x-amz-date, \
         Signature=dfa8978bbb9e3e452f0abbb7c3ae7d7a5d5f3e615837a7c664d38b46d3ce2016"
    );
}

#[test]
fn sigv4_encoding_sorts_query_and_escapes_non_ascii() {
    assert_eq!(
        uri_encode("team/测试 +.json", false),
        "team/%E6%B5%8B%E8%AF%95%20%2B.json"
    );
    assert_eq!(
        canonical_query(&[
            ("prefix", "team/测试/"),
            ("continuation-token", "page+two="),
            ("delimiter", "/"),
        ]),
        "continuation-token=page%2Btwo%3D&delimiter=%2F&prefix=team%2F%E6%B5%8B%E8%AF%95%2F"
    );
}

#[test]
fn s3_request_path_is_the_signed_canonical_path() {
    let mut config = s3_config("https://s3.amazonaws.com".into(), "team/测试");
    config.path_style = true;
    let storage = Storage::new(&config, "secret").unwrap();
    let (url, canonical_uri) = storage
        .s3_url(
            "team/测试 space!/11111111-1111-4111-8111-111111111111.json",
            &[("prefix", "team/测试 space!/")],
        )
        .unwrap();
    assert_eq!(url.path(), canonical_uri);
    assert_eq!(
        url.path(),
        "/syncbucket/team/%E6%B5%8B%E8%AF%95%20space%21/11111111-1111-4111-8111-111111111111.json"
    );
    assert_eq!(
        url.query(),
        Some("prefix=team%2F%E6%B5%8B%E8%AF%95%20space%21%2F")
    );

    config.path_style = false;
    let storage = Storage::new(&config, "secret").unwrap();
    let (url, canonical_uri) = storage
        .s3_url(
            "team/测试 space!/11111111-1111-4111-8111-111111111111.json",
            &[],
        )
        .unwrap();
    assert_eq!(url.host_str(), Some("syncbucket.s3.amazonaws.com"));
    assert_eq!(url.path(), canonical_uri);

    let (url, canonical_uri) = storage
        .s3_url("", &[("list-type", "2"), ("prefix", "team/测试/")])
        .unwrap();
    assert_eq!(url.path(), "/");
    assert_eq!(canonical_uri, "/");
}

#[test]
fn object_names_accept_snapshots_probe_and_covers_only() {
    for name in [
        SNAPSHOT_A,
        "11111111-1111-4111-8111-111111111111.v3.json",
        ".probe-11111111-1111-4111-8111-111111111111",
        COVER,
        "cover-0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.jpg",
        "cover-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.gif",
    ] {
        assert!(validate_object_name(name).is_ok(), "{name}");
    }
    for name in [
        "11111111-1111-4111-8111-111111111111.JSON",
        "11111111111141118111111111111111.json",
        "11111111-1111-4111-8111-111111111111.v4.json",
        "11111111-1111-4111-8111-111111111111.v3.JSON",
        ".probe-11111111-1111-4111-8111-111111111111.json",
        "cover-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.bmp",
        "cover-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA.png",
        "cover-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png",
        "../11111111-1111-4111-8111-111111111111.json",
        ".upload-11111111-1111-4111-8111-111111111111",
    ] {
        assert!(validate_object_name(name).is_err(), "{name}");
    }
}

#[test]
fn storage_config_defaults_prefix_and_path_style() {
    let config: StorageConfig = serde_json::from_value(serde_json::json!({
        "provider": "webdav",
        "endpoint": "https://dav.example/",
        "bucket": "",
        "region": "",
        "access_key_id": "",
        "username": "user"
    }))
    .expect("deserialize storage config");
    assert_eq!(config.prefix, "nekobox-sync");
    assert!(!config.path_style);
}

#[test]
fn cloud_status_errors_preserve_permission_and_rate_limit_categories() {
    let denied = status_error(StatusCode::FORBIDDEN);
    assert_eq!(denied.0, ErrorCode::PermissionDenied);
    assert!(denied.1.contains("账号和权限"));

    let limited = status_error(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.0, ErrorCode::RateLimited);
    assert!(limited.1.contains("稍后重试"));
}

#[test]
fn webdav_move_errors_explain_atomic_publish_compatibility() {
    let denied = webdav_move_error(StatusCode::FORBIDDEN);
    assert_eq!(denied.0, ErrorCode::PermissionDenied);
    assert!(denied.1.contains("MOVE"));

    let limited = webdav_move_error(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.0, ErrorCode::RateLimited);

    let unsupported = webdav_move_error(StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(unsupported.0, ErrorCode::InvalidResponse);
    assert!(unsupported.1.contains("MOVE"));
}

#[test]
fn s3_list_xml_namespaces_and_entities_are_decoded() {
    let body = format!(
        "<?xml version=\"1.0\"?><s3:ListBucketResult xmlns:s3=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
         <s3:Contents><s3:Key>team/测&amp;试/{SNAPSHOT_A}</s3:Key></s3:Contents>\
         <s3:IsTruncated>false</s3:IsTruncated></s3:ListBucketResult>"
    );
    let page = parse_s3_list_page(body.as_bytes()).expect("parse S3 list XML");
    assert_eq!(page.keys, vec![format!("team/测&试/{SNAPSHOT_A}")]);
    assert!(!page.truncated);
    assert!(page.next_token.is_none());
}

#[test]
fn s3_list_paginates_namespaced_xml_and_ignores_attachments() {
    let first = format!(
        "<?xml version=\"1.0\"?><ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
         <Contents><Key>team/测试/{SNAPSHOT_A}</Key></Contents>\
         <Contents><Key>team/测试/{COVER}</Key></Contents>\
         <CommonPrefixes><Prefix>team/测试/nested/</Prefix></CommonPrefixes>\
         <IsTruncated>true</IsTruncated>\
         <NextContinuationToken>page+two=</NextContinuationToken></ListBucketResult>"
    );
    let second = format!(
        "<?xml version=\"1.0\"?><s3:ListBucketResult xmlns:s3=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
         <s3:Contents><s3:Key>team/测试/{SNAPSHOT_B}</s3:Key></s3:Contents>\
         <s3:IsTruncated>false</s3:IsTruncated></s3:ListBucketResult>"
    );
    let server = spawn_server(2, move |request| {
        assert_eq!(request.method, "GET");
        verify_sigv4(&request, "AKIDEXAMPLE", "secret", "auto");
        let (path, query) = request.target.split_once('?').expect("list query");
        assert_eq!(path, "/syncbucket");
        if query.starts_with("continuation-token=") {
            assert_eq!(
                query,
                "continuation-token=page%2Btwo%3D&delimiter=%2F&list-type=2&prefix=team%2F%E6%B5%8B%E8%AF%95%2F"
            );
            response(200, second.clone())
        } else {
            assert_eq!(
                query,
                "delimiter=%2F&list-type=2&prefix=team%2F%E6%B5%8B%E8%AF%95%2F"
            );
            response(200, first.clone())
        }
    });
    let storage = Storage::new(&s3_config(server.base.clone(), "team/测试"), "secret").unwrap();
    assert_eq!(
        storage.list().expect("list S3 objects"),
        vec![SNAPSHOT_A.to_owned(), SNAPSHOT_B.to_owned()]
    );
    let requests = server.finish();
    assert!(requests
        .iter()
        .all(|request| request.headers.contains_key("x-amz-date")));
}

#[test]
fn s3_round_trip_accepts_cover_and_probe_and_cleans_up() {
    let objects = Arc::new(Mutex::new(HashMap::<String, Vec<u8>>::new()));
    let state = Arc::clone(&objects);
    let server = spawn_server(9, move |request| {
        verify_sigv4(&request, "AKIDEXAMPLE", "secret", "auto");
        let path = request.target.split('?').next().expect("path");
        let key = path.strip_prefix("/syncbucket/").expect("bucket path");
        match request.method.as_str() {
            "PUT" => {
                state
                    .lock()
                    .expect("object state")
                    .insert(key.to_owned(), request.body.clone());
                response(200, Vec::new())
            }
            "GET" => state
                .lock()
                .expect("object state")
                .get(key)
                .cloned()
                .map(|body| response(200, body))
                .unwrap_or_else(|| response(404, Vec::new())),
            "DELETE" => {
                state.lock().expect("object state").remove(key);
                response(204, Vec::new())
            }
            method => panic!("unexpected method {method}"),
        }
    });
    let storage =
        Storage::new(&s3_config(server.base.clone(), "team/snapshots"), "secret").unwrap();
    let cover = b"\x89PNG\r\n".to_vec();
    storage.put(COVER, cover.clone()).expect("put cover");
    assert_eq!(storage.get(COVER).expect("get cover"), cover);
    storage.delete(COVER).expect("delete cover");
    storage.test().expect("probe test");
    assert!(storage
        .put(
            "cover-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA.png",
            vec![]
        )
        .is_err());
    let requests = server.finish();
    assert_eq!(
        requests
            .iter()
            .map(|request| request.method.as_str())
            .collect::<Vec<_>>(),
        ["PUT", "GET", "DELETE", "PUT", "GET", "DELETE", "PUT", "GET", "DELETE"]
    );
    assert!(requests
        .iter()
        .filter(|request| request.method != "GET")
        .all(|request| request.headers["authorization"].starts_with("AWS4-HMAC-SHA256 ")));
    assert!(objects.lock().expect("object state").is_empty());
}

#[test]
fn s3_put_retries_rate_limit_with_retry_after() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&attempts);
    let server = spawn_server(2, move |request| {
        verify_sigv4(&request, "AKIDEXAMPLE", "secret", "auto");
        assert_eq!(request.method, "PUT");
        assert_eq!(request.body, b"cover");
        if count.fetch_add(1, Ordering::SeqCst) == 0 {
            MockResponse {
                status: 429,
                headers: vec![("Retry-After".into(), "0".into())],
                body: Vec::new(),
            }
        } else {
            response(200, Vec::new())
        }
    });
    let storage =
        Storage::new(&s3_config(server.base.clone(), "team/snapshots"), "secret").unwrap();
    storage
        .put(COVER, b"cover".to_vec())
        .expect("rate-limited put retries");
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    server.finish();
}

#[test]
fn webdav_list_creates_prefix_levels_and_accepts_only_direct_snapshot_children() {
    let body = format!(
        "<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\">\
         <d:response><d:href>/dav/root/team/sync/{SNAPSHOT_A}</d:href></d:response>\
         <d:response><d:href>/dav/root/team/sync/{SNAPSHOT_B}?download=1</d:href></d:response>\
         <d:response><d:href>/dav/root/team/sync/{COVER}</d:href></d:response>\
         <d:response><d:href>/dav/root/team/sync/.upload-11111111-1111-4111-8111-111111111111</d:href></d:response>\
         <d:response><d:href>/dav/root/team/sync/nested/{SNAPSHOT_B}</d:href></d:response>\
         <d:response><d:href>https://evil.example/dav/root/team/sync/{SNAPSHOT_B}</d:href></d:response>\
         <d:response><d:href>not-a-snapshot.json</d:href></d:response>\
         </d:multistatus>"
    );
    let expected_auth = format!("Basic {}", base64("dav-user:webdav-secret".as_bytes()));
    let server = spawn_server(3, move |request| {
        assert_eq!(request.headers["authorization"], expected_auth);
        match request.method.as_str() {
            "MKCOL" => response(201, Vec::new()),
            "PROPFIND" => {
                assert_eq!(request.headers["depth"], "1");
                response(207, body.clone())
            }
            method => panic!("unexpected method {method}"),
        }
    });
    let storage = Storage::new(
        &webdav_config(format!("{}/dav/root", server.base), "team/sync"),
        "webdav-secret",
    )
    .unwrap();
    assert_eq!(
        storage.list().expect("list WebDAV"),
        vec![SNAPSHOT_A.to_owned()]
    );
    let requests = server.finish();
    assert_eq!(requests[0].method, "MKCOL");
    assert_eq!(requests[0].target, "/dav/root/team/");
    assert_eq!(requests[1].method, "MKCOL");
    assert_eq!(requests[1].target, "/dav/root/team/sync/");
    assert_eq!(requests[2].method, "PROPFIND");
}

#[test]
fn webdav_put_publishes_with_atomic_move_overwrite() {
    let temporary = Arc::new(Mutex::new(String::new()));
    let seen = Arc::clone(&temporary);
    let server = spawn_server(3, move |request| match request.method.as_str() {
        "MKCOL" => response(201, Vec::new()),
        "PUT" => {
            assert!(upload_temporary_path(&request.target));
            assert_eq!(request.body, b"snapshot");
            *seen.lock().expect("temporary path") = request.target.clone();
            response(201, Vec::new())
        }
        "MOVE" => {
            assert_eq!(
                request.target,
                *seen.lock().expect("temporary path"),
                "MOVE source"
            );
            assert_eq!(
                request.headers["destination"],
                format!("http://{}/dav/sync/{SNAPSHOT_A}", request.headers["host"])
            );
            assert_eq!(request.headers["overwrite"], "T");
            response(201, Vec::new())
        }
        method => panic!("unexpected method {method}"),
    });
    let storage = Storage::new(
        &webdav_config(format!("{}/dav", server.base), "sync"),
        "webdav-secret",
    )
    .unwrap();
    storage
        .put(SNAPSHOT_A, b"snapshot".to_vec())
        .expect("atomic WebDAV put");
    let requests = server.finish();
    assert_eq!(
        requests
            .iter()
            .map(|request| request.method.as_str())
            .collect::<Vec<_>>(),
        ["MKCOL", "PUT", "MOVE"]
    );
}

#[test]
fn webdav_failed_move_cleans_temporary_object() {
    let temporary = Arc::new(Mutex::new(String::new()));
    let seen = Arc::clone(&temporary);
    let server = spawn_server(4, move |request| match request.method.as_str() {
        "MKCOL" => response(201, Vec::new()),
        "PUT" => {
            assert!(upload_temporary_path(&request.target));
            *seen.lock().expect("temporary path") = request.target.clone();
            response(201, Vec::new())
        }
        "MOVE" => response(501, Vec::new()),
        "DELETE" => {
            assert_eq!(
                request.target,
                *seen.lock().expect("temporary path"),
                "cleanup source"
            );
            response(204, Vec::new())
        }
        method => panic!("unexpected method {method}"),
    });
    let storage = Storage::new(
        &webdav_config(format!("{}/dav", server.base), "sync"),
        "webdav-secret",
    )
    .unwrap();
    let error = storage.put(SNAPSHOT_A, b"snapshot".to_vec()).unwrap_err();
    assert_eq!(error.0, ErrorCode::InvalidResponse);
    assert!(error.1.contains("MOVE"));
    let requests = server.finish();
    assert_eq!(
        requests
            .iter()
            .map(|request| request.method.as_str())
            .collect::<Vec<_>>(),
        ["MKCOL", "PUT", "MOVE", "DELETE"]
    );
}

#[test]
fn webdav_does_not_follow_redirects_or_forward_basic_auth() {
    let target = TcpListener::bind("127.0.0.1:0").expect("bind redirect target");
    target
        .set_nonblocking(true)
        .expect("nonblocking redirect target");
    let redirect_url = format!(
        "http://{}/stolen/{SNAPSHOT_A}",
        target.local_addr().expect("redirect target address")
    );
    let connections = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&connections);
    let target_thread = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_millis(350);
        while Instant::now() < deadline {
            match target.accept() {
                Ok((mut stream, _)) => {
                    count.fetch_add(1, Ordering::SeqCst);
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("redirect target accept: {error}"),
            }
        }
    });
    let server = spawn_server(2, move |request| match request.method.as_str() {
        "MKCOL" => response(201, Vec::new()),
        "GET" => MockResponse {
            status: 302,
            headers: vec![("Location".into(), redirect_url.clone())],
            body: Vec::new(),
        },
        method => panic!("unexpected method {method}"),
    });
    let storage = Storage::new(
        &webdav_config(format!("{}/dav", server.base), "sync"),
        "webdav-secret",
    )
    .unwrap();
    assert!(storage.get(SNAPSHOT_A).is_err());
    server.finish();
    target_thread.join().expect("redirect target thread");
    assert_eq!(connections.load(Ordering::SeqCst), 0);
}

#[test]
fn webdav_allows_anonymous_access_without_authorization_header() {
    let server = spawn_server(2, move |request| {
        assert!(!request.headers.contains_key("authorization"));
        match request.method.as_str() {
            "MKCOL" => response(201, Vec::new()),
            "PROPFIND" => response(
                207,
                "<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\"></d:multistatus>",
            ),
            method => panic!("unexpected method {method}"),
        }
    });
    let mut config = webdav_config(format!("{}/anonymous", server.base), "sync");
    config.username.clear();
    let storage = Storage::new(&config, "").expect("anonymous WebDAV");
    assert!(storage.list().expect("anonymous list").is_empty());
    server.finish();
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::new();
    for chunk in bytes.chunks(3) {
        let first = chunk[0] as u32;
        let second = chunk.get(1).copied().unwrap_or(0) as u32;
        let third = chunk.get(2).copied().unwrap_or(0) as u32;
        let value = (first << 16) | (second << 8) | third;
        output.push(TABLE[((value >> 18) & 63) as usize] as char);
        output.push(TABLE[((value >> 12) & 63) as usize] as char);
        output.push(if chunk.len() > 1 {
            TABLE[((value >> 6) & 63) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            TABLE[(value & 63) as usize] as char
        } else {
            '='
        });
    }
    output
}
