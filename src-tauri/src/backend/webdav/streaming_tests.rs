use super::*;
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
enum MockMode {
    Normal,
    FailMove,
    OversizedGet(u64),
}

struct MockServer {
    address: std::net::SocketAddr,
    objects: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl MockServer {
    fn start(mode: MockMode) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let halted = stop.clone();
        let objects = Arc::new(Mutex::new(BTreeMap::new()));
        let stored = objects.clone();
        let thread = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(30);
            while !halted.load(Ordering::Relaxed) && Instant::now() < deadline {
                let (mut socket, _) = match listener.accept() {
                    Ok(value) => value,
                    Err(_) => {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = Vec::new();
                let mut chunk = [0_u8; 4096];
                let boundary = loop {
                    let read = socket.read(&mut chunk).unwrap();
                    if read == 0 {
                        break 0;
                    }
                    request.extend_from_slice(&chunk[..read]);
                    if let Some(index) = request.windows(4).position(|window| window == b"\r\n\r\n")
                    {
                        break index + 4;
                    }
                };
                if boundary == 0 {
                    continue;
                }
                let header = String::from_utf8(request[..boundary].to_vec()).unwrap();
                let mut first = header.lines().next().unwrap().split_whitespace();
                let method = first.next().unwrap();
                let path = first.next().unwrap().to_owned();
                let length = header
                    .lines()
                    .filter_map(|line| line.split_once(':'))
                    .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                    .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                while request.len() < boundary + length {
                    let read = socket.read(&mut chunk).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&chunk[..read]);
                }
                let mut objects = stored.lock().unwrap();
                let (status, body, declared_length) = match method {
                    "PUT" => {
                        objects.insert(path, request[boundary..boundary + length].to_vec());
                        ("201 Created", Vec::new(), None)
                    }
                    "MOVE" => {
                        if matches!(mode, MockMode::FailMove) {
                            ("500 Server Error", Vec::new(), None)
                        } else {
                            let destination = header
                                .lines()
                                .filter_map(|line| line.split_once(':'))
                                .find(|(name, _)| name.eq_ignore_ascii_case("destination"))
                                .map(|(_, value)| {
                                    reqwest::Url::parse(value.trim()).unwrap().path().to_owned()
                                })
                                .unwrap();
                            if objects.contains_key(&destination) {
                                ("412 Precondition Failed", Vec::new(), None)
                            } else {
                                let body = objects.remove(&path).unwrap();
                                objects.insert(destination, body);
                                ("201 Created", Vec::new(), None)
                            }
                        }
                    }
                    "GET" => {
                        if let MockMode::OversizedGet(length) = mode {
                            ("200 OK", Vec::new(), Some(length))
                        } else {
                            objects
                                .get(&path)
                                .cloned()
                                .map(|body| ("200 OK", body, None))
                                .unwrap_or(("404 Not Found", Vec::new(), None))
                        }
                    }
                    "DELETE" => {
                        objects.remove(&path);
                        ("204 No Content", Vec::new(), None)
                    }
                    "MKCOL" => ("201 Created", Vec::new(), None),
                    _ => ("405 Method Not Allowed", Vec::new(), None),
                };
                let length = declared_length.unwrap_or(body.len() as u64);
                socket
                    .write_all(
                        format!(
                            "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
                        )
                        .as_bytes(),
                    )
                    .unwrap();
                socket.write_all(&body).unwrap();
            }
        });
        Self {
            address,
            objects,
            stop,
            thread: Some(thread),
        }
    }

    fn object_path(&self, suffix: &str) -> String {
        self.objects
            .lock()
            .unwrap()
            .keys()
            .find(|path| path.ends_with(suffix))
            .cloned()
            .unwrap()
    }

    fn object_count(&self) -> usize {
        self.objects.lock().unwrap().len()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

fn backend(root: &Path, address: std::net::SocketAddr) -> Backend {
    let backend = Backend::open(root.join("data")).unwrap();
    let config = Config {
        webdav_url: format!("http://{address}/"),
        ..Config::default()
    };
    backend
        .database()
        .unwrap()
        .put_setting(application_backup::KEY, &config)
        .unwrap();
    backend
}

fn create_backup(backend: &Backend, root: &Path, mode: application_backup::BackupMode) -> Backup {
    let directory = root.join("local");
    fs::create_dir_all(&directory).unwrap();
    application_backup::create(
        backend,
        application_backup::CreateRequest {
            categories: Vec::new(),
            directory: directory.to_str().unwrap().into(),
            password: None,
            mode,
        },
    )
    .unwrap()
}

fn formal_downloads(backend: &Backend) -> Vec<PathBuf> {
    let directory = backend.data_directory.join("cloud-downloads");
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("GalgameManager-") && name.ends_with(".gmbak"))
        })
        .collect()
}

#[test]
fn v2_roundtrip_uses_disk_package_and_atomic_download_publish() {
    let server = MockServer::start(MockMode::Normal);
    let root = std::env::temp_dir().join(format!("gm-webdav-v2-{}", id()));
    fs::create_dir_all(&root).unwrap();
    let backend = backend(&root, server.address);
    let created = create_backup(&backend, &root, application_backup::BackupMode::FullBackup);
    assert!(upload(
        &backend,
        LocalRequest {
            backup_id: created.backup_id.clone(),
        }
    )
    .unwrap());
    assert_eq!(server.object_count(), 1);
    let remote = PathBuf::from(created.path.clone())
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let downloaded = download(
        &backend,
        RemoteRequest {
            file_name: remote.clone(),
            password: None,
        },
    )
    .unwrap();
    assert_eq!(downloaded.sha256, created.sha256);
    assert_eq!(downloaded.size_bytes, created.size_bytes);
    assert_eq!(downloaded.mode, application_backup::BackupMode::FullBackup);
    assert_eq!(
        formal_downloads(&backend),
        vec![PathBuf::from(downloaded.path)]
    );
    let repeated = download(
        &backend,
        RemoteRequest {
            file_name: remote,
            password: None,
        },
    )
    .unwrap();
    assert_eq!(repeated.sha256, downloaded.sha256);
    assert_eq!(formal_downloads(&backend).len(), 1);
    drop(backend);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn legacy_v1_roundtrip_and_encrypted_error_remain_compatible() {
    let server = MockServer::start(MockMode::Normal);
    let root = std::env::temp_dir().join(format!("gm-webdav-v1-{}", id()));
    fs::create_dir_all(&root).unwrap();
    let backend = backend(&root, server.address);
    let created = create_backup(
        &backend,
        &root,
        application_backup::BackupMode::LibraryExport,
    );
    assert!(upload(
        &backend,
        LocalRequest {
            backup_id: created.backup_id.clone(),
        }
    )
    .unwrap());
    let remote = PathBuf::from(created.path)
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let downloaded = download(
        &backend,
        RemoteRequest {
            file_name: remote,
            password: None,
        },
    )
    .unwrap();
    assert_eq!(downloaded.sha256, created.sha256);
    assert_eq!(
        downloaded.mode,
        application_backup::BackupMode::LibraryExport
    );

    let encrypted_name = format!("GalgameManager-{}.gmbak", id());
    let encrypted_path = format!("/{encrypted_name}");
    server
        .objects
        .lock()
        .unwrap()
        .insert(encrypted_path, b"GMBKENC1fixture".to_vec());
    let error = match download(
        &backend,
        RemoteRequest {
            file_name: encrypted_name,
            password: Some("retired".into()),
        },
    ) {
        Ok(_) => panic!("encrypted legacy package unexpectedly succeeded"),
        Err(error) => error,
    };
    assert!(error.1.contains("密码加密备份已停止支持"));
    assert_eq!(formal_downloads(&backend).len(), 1);
    drop(backend);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn failed_upload_cleans_temporary_object_and_leaves_no_formal_remote_file() {
    let server = MockServer::start(MockMode::FailMove);
    let root = std::env::temp_dir().join(format!("gm-webdav-upload-fail-{}", id()));
    fs::create_dir_all(&root).unwrap();
    let backend = backend(&root, server.address);
    let created = create_backup(&backend, &root, application_backup::BackupMode::FullBackup);
    assert!(upload(
        &backend,
        LocalRequest {
            backup_id: created.backup_id.clone(),
        }
    )
    .is_err());
    assert_eq!(server.object_count(), 0);
    assert!(Path::new(&created.path).is_file());
    assert!(backend
        .database()
        .unwrap()
        .setting::<String>(&format!("backup.uploaded.{}", created.backup_id))
        .unwrap()
        .is_none());
    drop(backend);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn content_length_and_actual_stream_over_limit_leave_no_partial_or_formal_file() {
    let oversized = application_backup::Config::default().max_archive_gib * 1024 * 1024 * 1024 + 1;
    let server = MockServer::start(MockMode::OversizedGet(oversized));
    let root = std::env::temp_dir().join(format!("gm-webdav-header-limit-{}", id()));
    fs::create_dir_all(&root).unwrap();
    let backend = backend(&root, server.address);
    let remote = format!("GalgameManager-{}.gmbak", id());
    assert!(download(
        &backend,
        RemoteRequest {
            file_name: remote,
            password: None,
        }
    )
    .is_err());
    let directory = backend.data_directory.join("cloud-downloads");
    assert_eq!(fs::read_dir(directory).unwrap().count(), 0);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let fixture = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut request = [0_u8; 1024];
        let _ = socket.read(&mut request);
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n0123456789abcdefghijklmnopqrstuv",
            )
            .unwrap();
    });
    let response = reqwest::blocking::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .get(format!("http://{address}/"))
        .send()
        .unwrap();
    let partial_directory = root.join("partials");
    fs::create_dir_all(&partial_directory).unwrap();
    assert!(download_to_partial(response, &partial_directory, 16).is_err());
    fixture.join().unwrap();
    assert_eq!(fs::read_dir(&partial_directory).unwrap().count(), 0);
    drop(backend);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn corrupt_v2_hash_fails_before_formal_download_publish() {
    let server = MockServer::start(MockMode::Normal);
    let root = std::env::temp_dir().join(format!("gm-webdav-hash-{}", id()));
    fs::create_dir_all(&root).unwrap();
    let backend = backend(&root, server.address);
    let created = create_backup(&backend, &root, application_backup::BackupMode::FullBackup);
    assert!(upload(
        &backend,
        LocalRequest {
            backup_id: created.backup_id.clone(),
        }
    )
    .unwrap());
    let remote_path = server.object_path(".gmbak");
    {
        let mut objects = server.objects.lock().unwrap();
        let body = objects.get_mut(&remote_path).unwrap();
        let index = body.len() / 2;
        body[index] ^= 0xff;
    }
    let remote = PathBuf::from(created.path)
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert!(download(
        &backend,
        RemoteRequest {
            file_name: remote,
            password: None,
        }
    )
    .is_err());
    assert!(formal_downloads(&backend).is_empty());
    let cloud_directory = backend.data_directory.join("cloud-downloads");
    assert_eq!(fs::read_dir(cloud_directory).unwrap().count(), 0);
    drop(backend);
    fs::remove_dir_all(root).unwrap();
}
