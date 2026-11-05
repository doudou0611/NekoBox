//! End-to-end cloud-sync tests against a stateful local WebDAV server.
use super::transport::{Storage, StorageConfig};
use crate::{
    backend::{
        self,
        playtime::{AddSessionRequest, SessionQuery},
        types::UpdateGameRequest,
        Backend, Result,
    },
    database::cloud_sync::Snapshot,
    domain::protocol::{GameStatus, InstallSource},
};
use image::{ImageFormat, Rgba, RgbaImage};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    io::{Cursor, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    thread,
    time::Duration,
};

const USERNAME: &str = "e2e-dav-user";
const SECRET: &str = "e2e-dav-secret";
const PREFIX: &str = "sync-e2e";
const COLLECTION: &str = "/dav/sync-e2e/";
const EXTENSION_COLLECTION: &str = "/dav/sync-e2e-supplemental-v1/";
const DEVICE_A: &str = "11111111-1111-4111-8111-111111111111";
const DEVICE_B: &str = "22222222-2222-4222-8222-222222222222";
const SESSION_A: &str = "33333333-3333-4333-8333-333333333333";
const SESSION_B: &str = "44444444-4444-4444-8444-444444444444";
static E2E_TEST_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug)]
struct RecordedRequest {
    method: String,
    target: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

struct DavState {
    expected_authorization: String,
    collection_exists: bool,
    objects: BTreeMap<String, Vec<u8>>,
    requests: Vec<RecordedRequest>,
    protocol_errors: Vec<String>,
    fail_cover_put: bool,
    fail_snapshot_put: bool,
}

struct HttpReply {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
}

struct DavServer {
    base: String,
    state: Arc<Mutex<DavState>>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl DavServer {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind WebDAV server");
        listener
            .set_nonblocking(true)
            .expect("nonblocking WebDAV server");
        let address = listener.local_addr().expect("WebDAV address");
        let state = Arc::new(Mutex::new(DavState {
            expected_authorization: format!(
                "Basic {}",
                base64(format!("{USERNAME}:{SECRET}").as_bytes())
            ),
            collection_exists: false,
            objects: BTreeMap::new(),
            requests: Vec::new(),
            protocol_errors: Vec::new(),
            fail_cover_put: false,
            fail_snapshot_put: false,
        }));
        let server_state = Arc::clone(&state);
        let stop = Arc::new(AtomicBool::new(false));
        let server_stop = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            while !server_stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // macOS accepted sockets can inherit the listener's
                        // nonblocking mode. A streamed body arrives in chunks.
                        stream
                            .set_nonblocking(false)
                            .expect("blocking HTTP connection");
                        let request = match read_request(&mut stream) {
                            Ok(request) => request,
                            Err(error) => {
                                if !server_stop.load(Ordering::Acquire) {
                                    server_state
                                        .lock()
                                        .unwrap()
                                        .protocol_errors
                                        .push(format!("request read: {error}"));
                                }
                                continue;
                            }
                        };
                        let reply = handle_request(&server_state, request.clone());
                        let _ = write_response(&mut stream, reply, request.method == "HEAD");
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            base: format!("http://{address}"),
            state,
            stop,
            thread: Some(thread),
        }
    }

    fn storage_config(&self) -> StorageConfig {
        StorageConfig {
            provider: "webdav".into(),
            endpoint: format!("{}/dav", self.base),
            bucket: String::new(),
            region: String::new(),
            prefix: PREFIX.into(),
            access_key_id: String::new(),
            username: USERNAME.into(),
            path_style: true,
        }
    }

    fn state(&self) -> MutexGuard<'_, DavState> {
        self.state.lock().expect("WebDAV state")
    }

    fn set_fail_cover_put(&self, value: bool) {
        self.state().fail_cover_put = value;
    }

    fn object(&self, name: &str) -> Option<Vec<u8>> {
        self.state().objects.get(name).cloned()
    }

    fn object_names(&self) -> BTreeSet<String> {
        self.state()
            .objects
            .keys()
            .filter(|key| !key.starts_with("extension:"))
            .cloned()
            .collect()
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.state().requests.clone()
    }

    fn cover_puts(&self) -> usize {
        self.state()
            .requests
            .iter()
            .filter(|request| {
                request.method == "MOVE"
                    && request
                        .headers
                        .get("destination")
                        .is_some_and(|destination| destination.contains("/cover-"))
            })
            .count()
    }

    fn assert_protocol_clean(&self) {
        let state = self.state();
        assert!(
            state.protocol_errors.is_empty(),
            "WebDAV protocol errors: {:?}",
            state.protocol_errors
        );
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.join().expect("stop WebDAV server");
        }
    }
}

impl Drop for DavServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn handle_request(state: &Arc<Mutex<DavState>>, request: RecordedRequest) -> HttpReply {
    let mut state = state.lock().expect("WebDAV state");
    let expected_authorization = state.expected_authorization.clone();
    let authorization_ok = request
        .headers
        .get("authorization")
        .is_some_and(|value| value == &expected_authorization);
    state.requests.push(request.clone());
    if !authorization_ok {
        state.protocol_errors.push(format!(
            "{} {} missing Basic auth",
            request.method, request.target
        ));
        return reply(401, "text/plain", Vec::new());
    }
    match request.method.as_str() {
        "MKCOL" => {
            if request.target != COLLECTION && request.target != EXTENSION_COLLECTION {
                state
                    .protocol_errors
                    .push(format!("unexpected MKCOL target {}", request.target));
                return reply(400, "text/plain", Vec::new());
            }
            if state.collection_exists {
                reply(405, "text/plain", Vec::new())
            } else {
                state.collection_exists = true;
                reply(201, "text/plain", Vec::new())
            }
        }
        "PROPFIND" => {
            if (request.target != COLLECTION && request.target != EXTENSION_COLLECTION)
                || request.headers.get("depth").map(String::as_str) != Some("1")
            {
                state.protocol_errors.push(format!(
                    "invalid PROPFIND target/depth: {} {:?}",
                    request.target,
                    request.headers.get("depth")
                ));
                return reply(400, "text/plain", Vec::new());
            }
            if !request
                .headers
                .get("content-type")
                .is_some_and(|value| value.starts_with("application/xml"))
            {
                state
                    .protocol_errors
                    .push("PROPFIND did not use application/xml".into());
            }
            let mut body = "<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\">".to_owned();
            let extension = request.target == EXTENSION_COLLECTION;
            for key in state.objects.keys() {
                let name = if extension {
                    key.strip_prefix("extension:")
                } else {
                    (!key.starts_with("extension:")).then_some(key.as_str())
                };
                let Some(name) = name.filter(|name| !temporary_object(name)) else {
                    continue;
                };
                body.push_str("<d:response><d:href>");
                body.push_str(if extension {
                    EXTENSION_COLLECTION
                } else {
                    COLLECTION
                });
                body.push_str(name);
                body.push_str("</d:href></d:response>");
            }
            body.push_str("</d:multistatus>");
            reply(207, "application/xml", body.into_bytes())
        }
        "HEAD" | "GET" => {
            let Some(name) = object_name(&request.target) else {
                state
                    .protocol_errors
                    .push(format!("invalid GET target {}", request.target));
                return reply(400, "text/plain", Vec::new());
            };
            match state.objects.get(&name).cloned() {
                Some(bytes) => reply(200, "application/octet-stream", bytes),
                None => reply(404, "text/plain", Vec::new()),
            }
        }
        "PUT" => {
            let Some(name) = object_name(&request.target) else {
                state
                    .protocol_errors
                    .push(format!("invalid PUT target {}", request.target));
                return reply(400, "text/plain", Vec::new());
            };
            let content_type_ok = request
                .headers
                .get("content-type")
                .is_some_and(|value| value == "application/octet-stream");
            if !content_type_ok {
                state
                    .protocol_errors
                    .push(format!("{name} PUT did not use application/octet-stream"));
            }
            if !temporary_object(&name) {
                state
                    .protocol_errors
                    .push(format!("direct PUT bypassed atomic MOVE for {name}"));
                return reply(400, "text/plain", Vec::new());
            }
            state.objects.insert(name.to_owned(), request.body);
            reply(201, "text/plain", Vec::new())
        }
        "MOVE" => {
            let Some(source) = object_name(&request.target) else {
                state
                    .protocol_errors
                    .push(format!("invalid MOVE source {}", request.target));
                return reply(400, "text/plain", Vec::new());
            };
            if !temporary_object(&source) {
                state
                    .protocol_errors
                    .push(format!("MOVE source is not temporary: {source}"));
                return reply(400, "text/plain", Vec::new());
            }
            if request.headers.get("overwrite").map(String::as_str) != Some("T") {
                state
                    .protocol_errors
                    .push(format!("MOVE missing Overwrite:T for {source}"));
                return reply(400, "text/plain", Vec::new());
            }
            let Some(destination_header) = request.headers.get("destination") else {
                state
                    .protocol_errors
                    .push(format!("MOVE missing Destination for {source}"));
                return reply(400, "text/plain", Vec::new());
            };
            let destination_url = match reqwest::Url::parse(destination_header) {
                Ok(url) => url,
                Err(_) => {
                    state
                        .protocol_errors
                        .push(format!("invalid MOVE Destination {destination_header}"));
                    return reply(400, "text/plain", Vec::new());
                }
            };
            let expected_origin = request
                .headers
                .get("host")
                .and_then(|host| reqwest::Url::parse(&format!("http://{host}")).ok());
            if expected_origin.as_ref().is_none_or(|origin| {
                destination_url.scheme() != origin.scheme()
                    || destination_url.host_str() != origin.host_str()
                    || destination_url.port_or_known_default() != origin.port_or_known_default()
            }) {
                state.protocol_errors.push(format!(
                    "MOVE Destination changed origin: {destination_header}"
                ));
                return reply(400, "text/plain", Vec::new());
            }
            let Some(destination) = object_name(destination_url.path()) else {
                state
                    .protocol_errors
                    .push(format!("invalid MOVE destination {destination_header}"));
                return reply(400, "text/plain", Vec::new());
            };
            if temporary_object(&destination) {
                state
                    .protocol_errors
                    .push("MOVE destination remained temporary".into());
                return reply(400, "text/plain", Vec::new());
            }
            let Some(bytes) = state.objects.get(&source).cloned() else {
                state
                    .protocol_errors
                    .push(format!("MOVE source does not exist: {source}"));
                return reply(404, "text/plain", Vec::new());
            };
            if !validate_public_object(&destination, &bytes, &mut state.protocol_errors) {
                return reply(400, "text/plain", Vec::new());
            }
            if cover_hash(&destination).is_some() && state.fail_cover_put {
                return reply(500, "text/plain", Vec::new());
            }
            if snapshot_device(&destination).is_some() && state.fail_snapshot_put {
                return reply(403, "text/plain", Vec::new());
            }
            let replaced = state.objects.contains_key(&destination);
            state.objects.remove(&source);
            state.objects.insert(destination.to_owned(), bytes);
            reply(if replaced { 204 } else { 201 }, "text/plain", Vec::new())
        }
        "DELETE" => {
            let Some(name) = object_name(&request.target) else {
                state
                    .protocol_errors
                    .push(format!("invalid DELETE target {}", request.target));
                return reply(400, "text/plain", Vec::new());
            };
            if !temporary_object(&name) {
                state
                    .protocol_errors
                    .push(format!("DELETE only temporary uploads: {name}"));
                return reply(400, "text/plain", Vec::new());
            }
            state.objects.remove(&name);
            reply(204, "text/plain", Vec::new())
        }
        method => {
            state
                .protocol_errors
                .push(format!("unsupported HTTP method {method}"));
            reply(405, "text/plain", Vec::new())
        }
    }
}

fn object_name(target: &str) -> Option<String> {
    let (name, extension) = if let Some(name) = target.strip_prefix(COLLECTION) {
        (name, false)
    } else {
        (target.strip_prefix(EXTENSION_COLLECTION)?, true)
    };
    if name.is_empty() || name.contains('/') {
        return None;
    }
    Some(if extension {
        format!("extension:{name}")
    } else {
        name.to_owned()
    })
}

fn snapshot_device(name: &str) -> Option<&str> {
    let stem = name.strip_suffix(".json")?;
    let device = match stem.split_once('.') {
        Some((device, version))
            if version == "v3"
                || version.strip_prefix('v').is_some_and(|digits| {
                    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
                }) =>
        {
            device
        }
        Some(_) => return None,
        None => stem,
    };
    (uuid::Uuid::parse_str(device).is_ok()
        && uuid::Uuid::parse_str(device).ok()?.to_string() == device)
        .then_some(device)
}

fn cover_hash(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("cover-")?;
    let (hash, extension) = rest.rsplit_once('.')?;
    (hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && matches!(extension, "jpg" | "png" | "webp" | "gif"))
    .then_some(hash)
}

fn temporary_object(name: &str) -> bool {
    let name = name.strip_prefix("extension:").unwrap_or(name);
    name.strip_prefix(".upload-")
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
}

fn validate_public_object(name: &str, bytes: &[u8], errors: &mut Vec<String>) -> bool {
    if let Some(name) = name.strip_prefix("extension:") {
        if name.ends_with(".supplemental-v1.json") {
            return serde_json::from_slice::<
                crate::database::supplemental_sync::SupplementalExtensionSnapshot,
            >(bytes)
            .is_ok_and(|snapshot| snapshot.validate().is_ok());
        }
        let expected = name
            .strip_prefix("supplemental-")
            .and_then(|name| name.split_once('.'))
            .map(|(hash, _)| hash);
        return expected.is_some_and(|hash| {
            format!("{:x}", Sha256::digest(bytes)) == hash && image::load_from_memory(bytes).is_ok()
        });
    }

    if let Some(device) = snapshot_device(name) {
        let snapshot: Snapshot = match serde_json::from_slice(bytes) {
            Ok(snapshot) => snapshot,
            Err(_) => {
                errors.push(format!("{name} did not contain a snapshot"));
                return false;
            }
        };
        if snapshot.device_id != device || snapshot.validate().is_err() {
            errors.push(format!("{name} snapshot identity is invalid"));
            return false;
        }
        return true;
    }
    let Some(expected_hash) = cover_hash(name) else {
        errors.push(format!("unsupported published object {name}"));
        return false;
    };
    if format!("{:x}", Sha256::digest(bytes)) != expected_hash
        || bytes.len() > 512 * 1024 * 1024
        || image::load_from_memory(bytes).is_err()
    {
        errors.push(format!("{name} cover body is invalid"));
        return false;
    }
    true
}

fn relative_cover_hash(relative: &str) -> &str {
    relative
        .strip_prefix("covers/")
        .and_then(|name| name.strip_suffix(".png"))
        .expect("PNG cover path")
}

fn reply(status: u16, content_type: &'static str, body: Vec<u8>) -> HttpReply {
    HttpReply {
        status,
        content_type,
        body,
    }
}

fn read_request(stream: &mut TcpStream) -> std::io::Result<RecordedRequest> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut bytes = Vec::new();
    let header_end = loop {
        if let Some(index) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            break index + 4;
        }
        let mut buffer = [0_u8; 4096];
        let count = stream.read(&mut buffer)?;
        if count == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "request ended before headers",
            ));
        }
        bytes.extend_from_slice(&buffer[..count]);
    };
    let header_text = std::str::from_utf8(&bytes[..header_end])
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "non-UTF8 headers"))?;
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let target = parts.next().unwrap_or_default().to_owned();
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
        let count = stream.read(&mut buffer)?;
        if count == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "request ended before body",
            ));
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
    Ok(RecordedRequest {
        method,
        target,
        headers,
        body: bytes[header_end..header_end + content_length].to_vec(),
    })
}

fn write_response(stream: &mut TcpStream, reply: HttpReply, head: bool) -> std::io::Result<()> {
    let reason = match reply.status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        207 => "Multi-Status",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        500 => "Internal Server Error",
        _ => "Response",
    };
    write!(
        stream,
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nETag: \"{:x}\"\r\nConnection: close\r\n\r\n",
        reply.status,
        reason,
        reply.content_type,
        reply.body.len(), Sha256::digest(&reply.body)
    )?;
    if !head {
        stream.write_all(&reply.body)?;
    }
    Ok(())
}

struct Peer {
    root: PathBuf,
    backend: Option<Backend>,
    device_id: &'static str,
    device_name: &'static str,
}

impl Peer {
    fn new(label: &str, device_id: &'static str, device_name: &'static str) -> Self {
        let root =
            std::env::temp_dir().join(format!("nekobox-cloud-e2e-{label}-{}", backend::id()));
        fs::create_dir_all(&root).expect("backend root");
        let root = root.canonicalize().expect("canonical backend root");
        let backend = Backend::open(root.join("data")).expect("open backend");
        Self {
            root,
            backend: Some(backend),
            device_id,
            device_name,
        }
    }

    fn backend(&self) -> &Backend {
        self.backend.as_ref().expect("backend")
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        drop(self.backend.take());
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct SyncOutcome {
    snapshot: Snapshot,
    downloaded: usize,
    uploaded: usize,
}

fn sync_report(peer: &Peer, storage: &Storage) -> Result<super::SyncReport> {
    let config = super::Config {
        enabled: true,
        device_name: peer.device_name.into(),
        storage: StorageConfig {
            provider: "webdav".into(),
            endpoint: storage.endpoint.to_string(),
            prefix: PREFIX.into(),
            bucket: String::new(),
            region: String::new(),
            access_key_id: String::new(),
            username: USERNAME.into(),
            path_style: true,
        },
        ..super::Config::default()
    };
    peer.backend()
        .database()?
        .put_setting(super::CONFIG_KEY, &config)?;
    let operation = peer.backend().cloud_sync.begin("checking")?;
    super::sync_with_storage(
        peer.backend(),
        operation.manager,
        None,
        &config,
        storage,
        peer.device_id,
    )
}

fn scope(storage: &Storage) -> String {
    super::storage_scope(&StorageConfig {
        provider: "webdav".into(),
        endpoint: storage.endpoint.to_string(),
        prefix: PREFIX.into(),
        bucket: String::new(),
        region: String::new(),
        access_key_id: String::new(),
        username: USERNAME.into(),
        path_style: true,
    })
}

fn sync(peer: &Peer, storage: &Storage) -> Result<SyncOutcome> {
    let report = sync_report(peer, storage)?;
    let snapshot = peer.backend().database()?.cloud_sync_snapshot(
        &scope(storage),
        peer.device_id,
        peer.device_name,
    )?;
    Ok(SyncOutcome {
        snapshot,
        downloaded: report.downloaded,
        uploaded: report.uploaded,
    })
}

fn seed_game(peer: &Peer, title: &str) -> String {
    let game_directory = peer.root.join("game-a");
    fs::create_dir_all(&game_directory).expect("game directory");
    let mut database = peer.backend().database().expect("database");
    let game = database
        .import_installation(
            game_directory.to_str().expect("UTF-8 game directory"),
            title,
            None,
            InstallSource::Manual,
            &[],
            "e2e-fingerprint",
        )
        .expect("import installation");
    database
        .update_game(&UpdateGameRequest {
            game_id: game.clone(),
            title: title.into(),
            status: GameStatus::Playing,
            favorite: false,
            hidden: false,
            user_rating: Some(6.5),
        })
        .expect("update game");
    game
}

fn add_session(peer: &Peer, game: &str, entry_id: &str, started_at: &str, minutes: u64) {
    peer.backend()
        .add_manual_play_session(AddSessionRequest {
            entry_id: entry_id.into(),
            game_id: game.into(),
            started_at: started_at.into(),
            duration_minutes: minutes,
        })
        .expect("add play session");
}

fn install_cover(peer: &Peer, game: &str, bytes: &[u8], remote_id: &str) -> String {
    let covers = peer.backend().data_directory.join("covers");
    fs::create_dir_all(&covers).expect("cover directory");
    let hash = format!("{:x}", Sha256::digest(bytes));
    let relative = format!("covers/{hash}.png");
    fs::write(covers.join(format!("{hash}.png")), bytes).expect("write cover");
    peer.backend()
        .database()
        .expect("database")
        .apply_remote_fields(
            game,
            "vndb",
            remote_id,
            &[("cover_path".into(), relative.clone())],
            &[],
            &backend::now(),
            true,
        )
        .expect("apply cover");
    relative
}

fn png(color: [u8; 4]) -> Vec<u8> {
    let image = RgbaImage::from_pixel(3, 2, Rgba(color));
    let mut output = Cursor::new(Vec::new());
    image
        .write_to(&mut output, ImageFormat::Png)
        .expect("encode test PNG");
    output.into_inner()
}

pub(super) fn large_png() -> Vec<u8> {
    use image::ImageEncoder;
    let mut seed = 42u32;
    let bytes = (0..2048 * 1536 * 3)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u8
        })
        .collect::<Vec<_>>();
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new_with_quality(
        &mut png,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::NoFilter,
    )
    .write_image(&bytes, 2048, 1536, image::ExtendedColorType::Rgb8)
    .unwrap();
    png
}

fn assert_peer(
    peer: &Peer,
    game: &str,
    rating: f64,
    total_seconds: u64,
    session_count: u64,
    cover: &str,
    installed: bool,
) {
    let database = peer.backend().database().expect("database");
    let detail = database.get_game(game).expect("merged game");
    assert_eq!(!detail.summary.installations.is_empty(), installed);
    assert_eq!(detail.summary.user_rating, Some(rating));
    assert_eq!(detail.summary.total_playtime_seconds, total_seconds);
    assert_eq!(detail.summary.cover_url.as_deref(), Some(cover));
    let sessions = database
        .list_play_sessions(&SessionQuery {
            game_id: Some(game.into()),
            page: 1,
            page_size: 100,
        })
        .expect("merged sessions");
    assert_eq!(sessions.total, session_count);
}

fn assert_valid_cover(peer: &Peer, relative: &str, expected: &[u8]) {
    let path = peer.backend().data_directory.join(relative);
    let actual = fs::read(&path).expect("downloaded cover");
    assert_eq!(actual, expected);
    let filename = Path::new(relative)
        .file_name()
        .and_then(|name| name.to_str())
        .expect("cover filename");
    let hash = filename.strip_suffix(".png").expect("cover extension");
    assert_eq!(format!("{:x}", Sha256::digest(&actual)), hash);
    image::load_from_memory(&actual).expect("valid downloaded image");
}

#[test]
fn legacy_and_v3_device_objects_are_merged_together_and_old_object_is_retained() {
    let _serial = E2E_TEST_LOCK.lock().unwrap();
    let server = DavServer::new();
    let storage = Storage::new(&server.storage_config(), SECRET).expect("WebDAV storage");
    let a = Peer::new("a", DEVICE_A, "Device A");
    let b = Peer::new("b", DEVICE_B, "Device B");
    let game = seed_game(&a, "Legacy and v3");
    sync(&a, &storage).expect("publish v3 snapshot");

    let v3_name = format!("{DEVICE_A}.v3.json");
    let v3_bytes = server.object(&v3_name).expect("v3 snapshot");
    let mut legacy: Snapshot = serde_json::from_slice(&v3_bytes).expect("snapshot JSON");
    legacy.schema_version = 2;
    for record in legacy
        .records
        .values_mut()
        .filter(|r| r.kind == crate::database::cloud_sync::RecordKind::Game)
    {
        for (field, value) in [
            ("status", serde_json::json!("not_started")),
            ("is_favorite", serde_json::json!(false)),
            ("is_hidden", serde_json::json!(false)),
        ] {
            let mut versioned = record.fields["title"].clone();
            versioned.value = value;
            record.fields.insert(field.into(), versioned);
        }
    }
    legacy.records.retain(|_, r| {
        matches!(
            r.kind,
            crate::database::cloud_sync::RecordKind::Game
                | crate::database::cloud_sync::RecordKind::Metadata
                | crate::database::cloud_sync::RecordKind::Alias
                | crate::database::cloud_sync::RecordKind::Tag
                | crate::database::cloud_sync::RecordKind::GameTag
                | crate::database::cloud_sync::RecordKind::SmartFilter
                | crate::database::cloud_sync::RecordKind::Collection
                | crate::database::cloud_sync::RecordKind::CollectionMember
                | crate::database::cloud_sync::RecordKind::PlaySession
                | crate::database::cloud_sync::RecordKind::Setting
        )
    });
    server.state().objects.insert(
        format!("{DEVICE_A}.json"),
        serde_json::to_vec(&legacy).expect("legacy snapshot JSON"),
    );

    let report = sync_report(&b, &storage).expect("merge old and v3 together");
    assert!(report.complete, "failures: {:?}", report.failures);
    assert_eq!(report.downloaded, 2);
    assert_eq!(
        b.backend()
            .database()
            .expect("database")
            .get_game(&game)
            .expect("merged game")
            .summary
            .title,
        "Legacy and v3"
    );
    let names = server.object_names();
    assert!(names.contains(&format!("{DEVICE_A}.json")));
    assert!(names.contains(&v3_name));
    assert!(names.contains(&format!("{DEVICE_B}.v3.json")));
}

#[test]
fn webdav_two_backends_merge_playtime_rating_cover_and_converge_idempotently() {
    let _serial = E2E_TEST_LOCK
        .lock()
        .expect("serialize cloud sync E2E tests");
    let mut server = DavServer::new();
    let storage = Storage::new(&server.storage_config(), SECRET).expect("WebDAV storage");
    let a = Peer::new("a", DEVICE_A, "Device A");
    let b = Peer::new("b", DEVICE_B, "Device B");
    let game = seed_game(&a, "E2E Shared Game");
    add_session(&a, &game, SESSION_A, "2025-01-01T00:00:00Z", 60);
    let cover_bytes = png([24, 80, 144, 255]);
    let cover = install_cover(&a, &game, &cover_bytes, "e2e-cover-a");
    assert_eq!(
        a.backend()
            .database()
            .expect("database")
            .get_game(&game)
            .expect("source game")
            .summary
            .cover_url
            .as_deref(),
        Some(cover.as_str())
    );

    let first_a = sync(&a, &storage).expect("A publishes initial snapshot");
    assert!(!first_a.snapshot.records.is_empty());
    assert!(server.object(&format!("{DEVICE_A}.v3.json")).is_some());
    let cover_hash = relative_cover_hash(&cover);
    assert!(server.object(&format!("cover-{cover_hash}.png")).is_some());

    let first_b = sync(&b, &storage).expect("B bootstraps from A");
    assert_eq!(first_b.downloaded, 2); // Core snapshot and cover (extension counts attachments).
    assert_eq!(first_b.uploaded, 2); // Core and supplemental snapshots.
    assert_peer(&b, &game, 6.5, 3600, 1, &cover, false);
    assert_valid_cover(&b, &cover, &cover_bytes);

    let b_title = b
        .backend()
        .database()
        .expect("database")
        .get_game(&game)
        .expect("B game")
        .summary
        .title;
    b.backend()
        .database()
        .expect("database")
        .update_game(&UpdateGameRequest {
            game_id: game.clone(),
            title: b_title,
            status: GameStatus::Completed,
            favorite: true,
            hidden: false,
            user_rating: Some(9.0),
        })
        .expect("B rating");
    add_session(&b, &game, SESSION_B, "2025-01-02T00:00:00Z", 30);

    sync(&b, &storage).expect("B publishes rating and second session");
    sync(&a, &storage).expect("A receives B changes");
    assert_peer(&a, &game, 9.0, 5400, 2, &cover, true);
    assert_peer(&b, &game, 9.0, 5400, 2, &cover, false);

    let cover_puts = server.cover_puts();
    assert_eq!(
        cover_puts, 1,
        "downloaded originals are already verified in cloud storage"
    );
    for _ in 0..3 {
        sync(&a, &storage).expect("repeat A sync");
        sync(&b, &storage).expect("repeat B sync");
    }
    assert_eq!(server.cover_puts(), cover_puts);
    assert_peer(&a, &game, 9.0, 5400, 2, &cover, true);
    assert_peer(&b, &game, 9.0, 5400, 2, &cover, false);
    assert_eq!(
        server.object_names(),
        BTreeSet::from([
            format!("{DEVICE_A}.v3.json"),
            format!("{DEVICE_B}.v3.json"),
            format!("cover-{cover_hash}.png"),
        ])
    );

    server.assert_protocol_clean();
    let requests = server.requests();
    let methods = requests
        .iter()
        .map(|request| request.method.as_str())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        methods,
        BTreeSet::from(["GET", "HEAD", "MKCOL", "MOVE", "PROPFIND", "PUT"])
    );
    assert!(requests
        .iter()
        .filter(|request| request.method == "PUT")
        .all(|request| object_name(&request.target)
            .as_deref()
            .is_some_and(temporary_object)));
    assert!(requests
        .iter()
        .filter(|request| request.method == "MOVE")
        .all(|request| {
            request.headers.get("overwrite").map(String::as_str) == Some("T")
                && request
                    .headers
                    .get("destination")
                    .and_then(|value| reqwest::Url::parse(value).ok())
                    .and_then(|url| object_name(url.path()))
                    .is_some_and(|name| !temporary_object(&name))
        }));
    assert!(server
        .object_names()
        .iter()
        .all(|name| !temporary_object(name)));
    let expected_auth = format!(
        "Basic {}",
        base64(format!("{USERNAME}:{SECRET}").as_bytes())
    );
    assert!(requests
        .iter()
        .all(|request| request.headers.get("authorization") == Some(&expected_auth)));
    server.shutdown();
}

#[test]
fn failed_cover_upload_and_offline_sync_never_remove_local_state() {
    let _serial = E2E_TEST_LOCK
        .lock()
        .expect("serialize cloud sync E2E tests");
    let mut server = DavServer::new();
    let storage = Storage::new(&server.storage_config(), SECRET).expect("WebDAV storage");
    let a = Peer::new("resilience", DEVICE_A, "Device A");
    let game = seed_game(&a, "E2E Local Safety");
    add_session(&a, &game, SESSION_A, "2025-02-01T00:00:00Z", 45);
    let first_cover = install_cover(&a, &game, &png([90, 20, 40, 255]), "cover-first");
    sync(&a, &storage).expect("initial sync");

    let pending_cover_bytes = png([10, 150, 70, 255]);
    let pending_cover = install_cover(&a, &game, &pending_cover_bytes, "cover-pending");
    assert_ne!(pending_cover, first_cover);
    server.set_fail_cover_put(true);
    let partial =
        sync_report(&a, &storage).expect("metadata published despite an original failure");
    assert!(partial.published);
    assert!(!partial.complete);
    assert_eq!(partial.failures.len(), 1);
    assert_valid_cover(&a, &pending_cover, &pending_cover_bytes);
    let pending_hash = relative_cover_hash(&pending_cover);
    assert_eq!(
        a.backend()
            .database()
            .expect("database")
            .setting::<bool>(&format!(
                "cloud_sync.asset.{}.{pending_hash}",
                scope(&storage)
            ))
            .expect("asset marker"),
        None
    );
    assert!(server
        .object(&format!("cover-{pending_hash}.png"))
        .is_none());

    server.set_fail_cover_put(false);
    sync(&a, &storage).expect("cover upload retry");
    assert_eq!(
        server.object(&format!("cover-{pending_hash}.png")),
        Some(pending_cover_bytes.clone())
    );
    assert_eq!(
        a.backend()
            .database()
            .expect("database")
            .setting::<bool>(&format!(
                "cloud_sync.asset.{}.{pending_hash}",
                scope(&storage)
            ))
            .expect("asset marker"),
        Some(true)
    );
    server.assert_protocol_clean();

    server.shutdown();
    assert!(sync(&a, &storage).is_err());
    assert_valid_cover(&a, &pending_cover, &pending_cover_bytes);
    assert_peer(&a, &game, 6.5, 2700, 1, &pending_cover, true);
}

#[test]
fn one_production_task_finishes_more_than_128_originals_and_repeats_without_uploads() {
    let _serial = E2E_TEST_LOCK.lock().unwrap();
    let mut server = DavServer::new();
    let storage = Storage::new(&server.storage_config(), SECRET).unwrap();
    let a = Peer::new("batch-a", DEVICE_A, "A");
    let b = Peer::new("batch-b", DEVICE_B, "B");
    let directory = a.backend().data_directory.join("covers");
    fs::create_dir_all(&directory).unwrap();
    let fixture_db =
        rusqlite::Connection::open(a.backend().data_directory.join("galgame-manager.sqlite3"))
            .unwrap();
    for number in 0..130u8 {
        let bytes = png([number, number.wrapping_mul(7), 128, 255]);
        let path = format!("covers/{:x}.png", Sha256::digest(&bytes));
        fs::write(a.backend().data_directory.join(&path), bytes).unwrap();
        fixture_db
            .execute(
                "INSERT INTO collections(id,name,kind,cover_path) VALUES(?1,?2,'normal',?3)",
                rusqlite::params![
                    format!("batch-{number}"),
                    format!("Collection {number}"),
                    path
                ],
            )
            .unwrap();
    }
    let large_bytes = large_png();
    assert!(large_bytes.len() > 8 * 1024 * 1024);
    let large_path = format!("covers/{:x}.png", Sha256::digest(&large_bytes));
    fs::write(a.backend().data_directory.join(&large_path), &large_bytes).unwrap();
    fixture_db.execute("INSERT INTO collections(id,name,kind,cover_path) VALUES('large','Large original','normal',?1)", [&large_path]).unwrap();
    let uploaded = sync_report(&a, &storage).unwrap();
    assert!(
        uploaded.complete,
        "failures: {:?}; server errors: {:?}",
        uploaded.failures,
        server.state().protocol_errors
    );
    assert_eq!(uploaded.uploaded, 134);
    assert_eq!(uploaded.deferred, 0);
    let first_publication = server
        .requests()
        .into_iter()
        .find(|request| request.method == "MOVE")
        .unwrap();
    assert!(
        first_publication.headers["destination"].ends_with(&format!("{DEVICE_A}.v3.json")),
        "settings and text must publish before originals"
    );
    let downloaded = sync_report(&b, &storage).unwrap();
    assert!(downloaded.complete);
    assert_eq!(downloaded.downloaded, 132);
    assert_eq!(downloaded.collections, 131);
    assert_valid_cover(&b, &large_path, &large_bytes);
    let progress = super::status(b.backend()).unwrap().progress.unwrap();
    assert_eq!(progress.completed, 131);
    assert_eq!(progress.remaining, 0);
    assert_eq!(progress.batch, 3);
    let before = server.cover_puts();
    let repeated = sync_report(&b, &storage).unwrap();
    assert!(repeated.complete);
    assert_eq!(repeated.uploaded, 2); // Core and supplemental snapshots; no attachments.
    assert_eq!(server.cover_puts(), before);
    server.assert_protocol_clean();
    server.shutdown();
}

#[test]
fn bad_original_does_not_block_preferences_or_good_original_and_queue_survives_reopen() {
    let _serial = E2E_TEST_LOCK.lock().unwrap();
    let mut server = DavServer::new();
    let storage = Storage::new(&server.storage_config(), SECRET).unwrap();
    let a = Peer::new("partial-a", DEVICE_A, "A");
    let mut b = Peer::new("partial-b", DEVICE_B, "B");
    let game = seed_game(&a, "Partial");
    let bytes = png([1, 2, 3, 255]);
    let good = install_cover(&a, &game, &bytes, "good-original");
    let bad = format!("covers/{}.png", "f".repeat(64));
    rusqlite::Connection::open(a.backend().data_directory.join("galgame-manager.sqlite3")).unwrap().execute(
        "INSERT INTO collections(id,name,kind,cover_path) VALUES('bad','Missing original','normal',?1)", [&bad],
    ).unwrap();
    let mut settings = backend::app_settings::get(a.backend()).unwrap();
    settings.theme = "dark".into();
    settings.palette = "sea".into();
    let fonts = backend::fonts::import(
        a.backend(),
        backend::fonts::ImportFontRequest {
            path: Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src/backend/fonts/tests/fixtures/demo.ttf")
                .to_string_lossy()
                .into_owned(),
        },
    )
    .unwrap();
    settings.typography.body_font_id = Some(fonts[0].id.clone());
    backend::app_settings::save(a.backend(), settings).unwrap();
    let result = sync_report(&a, &storage);
    assert!(
        result.is_ok(),
        "sync: {result:?}; requests: {:?}; protocol errors: {:?}",
        server
            .requests()
            .iter()
            .map(|r| (&r.method, &r.target))
            .collect::<Vec<_>>(),
        server.state().protocol_errors
    );
    let partial = result.unwrap();
    assert!(partial.published);
    assert!(!partial.complete);
    assert_eq!(partial.failures.len(), 1);
    assert_eq!(partial.uploaded, 4); // Good original, core metadata states and the extension snapshot.
    let restored = sync_report(&b, &storage).unwrap();
    assert!(!restored.complete);
    assert_eq!(restored.missing_fonts.len(), 1);
    assert_eq!(restored.missing_fonts[0].name, fonts[0].name);
    assert_eq!(
        backend::app_settings::get(b.backend()).unwrap().theme,
        "dark"
    );
    assert_valid_cover(&b, &good, &bytes);
    let data_directory = b.backend().data_directory.clone();
    drop(b.backend.take());
    let reopened = Backend::open(data_directory).unwrap();
    let status = super::status(&reopened).unwrap();
    assert_eq!(
        backend::app_settings::get(&reopened)
            .unwrap()
            .typography
            .body_font_id,
        Some(fonts[0].id.clone())
    );
    assert!(!status.report.as_ref().unwrap().complete);
    assert_eq!(status.report.unwrap().failures.len(), 1);
    drop(reopened);
    server.assert_protocol_clean();
    server.shutdown();
}

#[test]
fn snapshot_publication_failure_is_queued_and_retry_clears_it() {
    let _serial = E2E_TEST_LOCK.lock().unwrap();
    let mut server = DavServer::new();
    let storage = Storage::new(&server.storage_config(), SECRET).unwrap();
    let a = Peer::new("snapshot-failure", DEVICE_A, "A");
    seed_game(&a, "Snapshot failure");
    server.state().fail_snapshot_put = true;
    assert!(sync_report(&a, &storage).is_err());
    let report = super::status(a.backend()).unwrap().report.unwrap();
    assert!(!report.complete);
    assert!(!report.published);
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.failures[0].object, format!("{DEVICE_A}.v3.json"));
    assert!(report.failures[0].size_bytes.unwrap() > 0);
    server.state().fail_snapshot_put = false;
    let report = sync_report(&a, &storage).unwrap();
    assert!(report.complete);
    assert!(report.failures.is_empty());
    server.assert_protocol_clean();
    server.shutdown();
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

#[test]
fn supplemental_picture_reaches_second_device_through_production_webdav() {
    use crate::database::assets::AssetAvailability;
    use crate::database::supplemental::{
        content_sha256, SupplementalKind, SupplementalMedia, SupplementalSnapshot,
    };
    let _guard = E2E_TEST_LOCK.lock().unwrap();
    let mut server = DavServer::new();
    let storage = Storage::new(&server.storage_config(), SECRET).unwrap();
    let a = Peer::new("supplemental-a", DEVICE_A, "A");
    let b = Peer::new("supplemental-b", DEVICE_B, "B");
    let game = seed_game(&a, "Supplemental fixture");
    a.backend()
        .database()
        .unwrap()
        .apply_remote_fields(
            &game,
            "kun",
            "517",
            &[("title".into(), "Supplemental fixture".into())],
            &[],
            &backend::now(),
            true,
        )
        .unwrap();
    let identity = backend::catalog_identity::Input::read(a.backend(), &game).unwrap();
    let snapshot = SupplementalSnapshot {
        provider: "kun".into(),
        subject_type: "work".into(),
        subject_id: "517".into(),
        kind: SupplementalKind::Story,
        variant: String::new(),
        payload: serde_json::json!({"remote_id":"517","refs":[],"characters":[{"id":"12","display_name":"角色","image":{"url":"https://image.kungal.iloveren.link/offline.png"}}],"credits":[],"relations":[],"series":[],"playtimes":[],"fetched_at":"2026-11-04T00:00:00Z","cached":false,"stale":false,"message":null}),
        result_state: "found".into(),
        fetched_at: "2026-11-04T00:00:00Z".into(),
        next_cursor: None,
    };
    let snapshot_id = a
        .backend()
        .database()
        .unwrap()
        .save_supplemental_snapshot(&snapshot, Some(&game), Some("story"), Some(&identity.key()))
        .unwrap();
    let mut image = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(4, 5)
        .write_to(&mut image, ImageFormat::Png)
        .unwrap();
    let bytes = image.into_inner();
    let original = a.root.join("portrait.png");
    fs::write(&original, &bytes).unwrap();
    let asset = a.backend().assets.import_file(&original).unwrap();
    a.backend()
        .database()
        .unwrap()
        .store_asset(
            &a.backend().assets,
            &asset.sha256,
            &asset.relative_path,
            asset.size_bytes,
            "image/png",
            AssetAvailability::Available,
        )
        .unwrap();
    a.backend()
        .database()
        .unwrap()
        .save_supplemental_media(&[SupplementalMedia {
            snapshot_id,
            content_revision: content_sha256(&snapshot.payload).unwrap(),
            slot_key: "character:12:portrait".into(),
            semantic_role: "portrait".into(),
            source_url: "https://image.kungal.iloveren.link/offline.png".into(),
            asset_sha256: Some(asset.sha256.clone()),
            fetched_at: Some(snapshot.fetched_at.clone()),
        }])
        .unwrap();
    let uploaded = sync_report(&a, &storage).unwrap();
    assert!(uploaded.complete, "{:?}", uploaded.failures);
    let received = sync_report(&b, &storage).unwrap();
    assert!(received.complete, "{:?}", received.failures);
    drop(a);
    server.shutdown();
    let story = backend::catalog_story::get(
        b.backend(),
        backend::catalog_story::Request {
            game_id: game,
            refresh: false,
        },
    )
    .unwrap()
    .snapshot
    .unwrap();
    assert_eq!(story.media_summary.ready, 1);
    assert_eq!(
        story.media[0].asset_id.as_deref(),
        Some(asset.sha256.as_str())
    );
    let state = backend::BackendState(Ok(b.backend().clone()));
    let response = crate::libraryasset_protocol::serve(
        Some(&state),
        &format!("/{}", asset.sha256),
        "tauri://localhost",
    );
    assert_eq!(response.body(), &bytes);
    server.assert_protocol_clean();
}
