//! A stalled SMB metadata request must never hold the library's SQLite mutex.
//! Network availability is a cached hint; launching still validates the actual files.
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::Path,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct Query {
    directory: String,
    executable: Option<String>,
}
impl Query {
    fn probe(&self) -> bool {
        Path::new(&self.directory).is_dir()
            && self
                .executable
                .as_ref()
                .is_none_or(|exe| Path::new(exe).is_file())
    }
}
struct Entry {
    value: bool,
    checked: Option<Instant>,
    pending: bool,
}
#[derive(Default)]
struct State {
    entries: HashMap<Query, Entry>,
    queue: VecDeque<(String, Query)>,
    active_hosts: HashSet<String>,
}
struct Cache {
    state: Mutex<State>,
    probe: Arc<dyn Fn(&Query) -> bool + Send + Sync>,
    ttl: Duration,
    capacity: usize,
}
impl Cache {
    fn new(probe: impl Fn(&Query) -> bool + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State::default()),
            probe: Arc::new(probe),
            ttl: Duration::from_secs(30),
            capacity: 2048,
        })
    }
    fn lookup(self: &Arc<Self>, host: String, query: Query) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if let Some(entry) = state.entries.get(&query) {
            if entry.pending || entry.checked.is_some_and(|time| time.elapsed() < self.ttl) {
                return entry.value;
            }
        } else if state.entries.len() >= self.capacity {
            let oldest = state
                .entries
                .iter()
                .filter(|(_, entry)| !entry.pending)
                .min_by_key(|(_, entry)| entry.checked)
                .map(|(query, _)| query.clone());
            let Some(oldest) = oldest else { return false };
            state.entries.remove(&oldest);
        }
        let entry = state.entries.entry(query.clone()).or_insert(Entry {
            value: false,
            checked: None,
            pending: false,
        });
        let value = entry.value;
        entry.pending = true;
        state.queue.push_back((host, query));
        drop(state);
        self.schedule();
        value
    }
    fn schedule(self: &Arc<Self>) {
        let mut jobs = Vec::new();
        {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            // At most four blocked OS requests, and at most one per server.
            // An unavailable NAS cannot occupy every worker ahead of Mac/shared drives.
            while state.active_hosts.len() < 4 {
                let Some(index) = state
                    .queue
                    .iter()
                    .position(|(host, _)| !state.active_hosts.contains(host))
                else {
                    break;
                };
                let (host, query) = state.queue.remove(index).unwrap();
                state.active_hosts.insert(host.clone());
                jobs.push((host, query));
            }
        }
        for (host, query) in jobs {
            let cache = self.clone();
            let fallback_host = host.clone();
            let fallback_query = query.clone();
            if std::thread::Builder::new()
                .name("network-path-check".into())
                .spawn(move || {
                    let value = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        (cache.probe)(&query)
                    }))
                    .unwrap_or(false);
                    cache.finish(host, query, value);
                })
                .is_err()
            {
                self.finish(fallback_host, fallback_query, false);
            }
        }
    }
    fn finish(self: &Arc<Self>, host: String, query: Query, value: bool) {
        if let Ok(mut state) = self.state.lock() {
            if let Some(entry) = state.entries.get_mut(&query) {
                entry.value = value;
                entry.checked = Some(Instant::now());
                entry.pending = false;
            }
            state.active_hosts.remove(&host);
        }
        self.schedule();
    }
}

fn network_host(path: &str) -> Option<String> {
    let ordinary = path.replace('\\', "/").to_ascii_lowercase();
    let unc = ordinary.strip_prefix("//?/unc/").or_else(|| {
        if ordinary.starts_with("//?/") || ordinary.starts_with("//./") {
            None
        } else {
            ordinary.strip_prefix("//")
        }
    });
    if let Some(unc) = unc {
        return unc
            .split('/')
            .next()
            .filter(|host| !host.is_empty())
            .map(str::to_owned);
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Storage::FileSystem::GetDriveTypeW, System::WindowsProgramming::DRIVE_REMOTE,
        };
        let drive = ordinary.strip_prefix("//?/").unwrap_or(&ordinary);
        let bytes = drive.as_bytes();
        if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1..3] == *b":/" {
            let root: Vec<u16> = format!("{}:\\\0", bytes[0] as char)
                .encode_utf16()
                .collect();
            // This reads the drive classification, without querying any game directory.
            if unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_REMOTE {
                return Some(format!("drive:{}", bytes[0] as char));
            }
        }
    }
    None
}

pub(super) fn installation_available(directory: &str, executable: Option<&str>) -> bool {
    let query = Query {
        directory: directory.into(),
        executable: executable.map(str::to_owned),
    };
    let host = network_host(directory).or_else(|| executable.and_then(network_host));
    let Some(host) = host else {
        return query.probe();
    };
    static CACHE: OnceLock<Arc<Cache>> = OnceLock::new();
    CACHE
        .get_or_init(|| Cache::new(Query::probe))
        .lookup(host, query)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn query(path: &str) -> Query {
        Query {
            directory: path.into(),
            executable: None,
        }
    }
    #[test]
    fn unc_and_verbatim_paths_share_a_host_but_local_devices_do_not() {
        assert_eq!(network_host(r"\\NAS\games\game"), Some("nas".into()));
        assert_eq!(network_host(r"\\?\UNC\Nas\games\game"), Some("nas".into()));
        assert_eq!(network_host("//Mac/Home/game"), Some("mac".into()));
        assert_eq!(network_host(r"\\.\PhysicalDrive0"), None);
        assert_eq!(network_host("/tmp/game"), None);
    }
    #[test]
    fn a_blocked_nas_does_not_block_reads_or_other_servers_and_duplicates_are_coalesced() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        let cache = Cache::new(move |q| {
            started_tx.send(q.directory.clone()).unwrap();
            if q.directory == "nas-first" {
                release_rx.lock().unwrap().recv().unwrap();
            }
            true
        });
        assert!(!cache.lookup("nas".into(), query("nas-first")));
        assert_eq!(
            started_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            "nas-first"
        );
        for _ in 0..100 {
            assert!(!cache.lookup("nas".into(), query("nas-first")));
        }
        assert!(!cache.lookup("nas".into(), query("nas-second")));
        assert!(!cache.lookup("mac".into(), query("mac")));
        assert_eq!(
            started_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            "mac"
        );
        assert!(started_rx.try_recv().is_err());
        release_tx.send(()).unwrap();
        assert_eq!(
            started_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            "nas-second"
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        while cache
            .state
            .lock()
            .unwrap()
            .entries
            .values()
            .any(|v| v.pending)
        {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(cache.lookup("nas".into(), query("nas-first")));
        assert!(cache.lookup("mac".into(), query("mac")));
        assert!(started_rx.try_recv().is_err());
    }
    #[test]
    fn refreshed_availability_can_recover_after_a_disconnect() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let online = Arc::new(AtomicBool::new(false));
        let probe_online = online.clone();
        let cache = Cache::new(move |_| probe_online.load(Ordering::SeqCst));
        let q = query("nas");
        assert!(!cache.lookup("nas".into(), q.clone()));
        let wait = || {
            let deadline = Instant::now() + Duration::from_secs(2);
            while cache.state.lock().unwrap().entries.get(&q).unwrap().pending {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
        };
        wait();
        online.store(true, Ordering::SeqCst);
        cache
            .state
            .lock()
            .unwrap()
            .entries
            .get_mut(&q)
            .unwrap()
            .checked = None;
        assert!(!cache.lookup("nas".into(), q.clone()));
        wait();
        assert!(cache.lookup("nas".into(), q));
    }
    #[test]
    fn stalled_servers_cannot_create_unbounded_workers_or_pending_entries() {
        let (started, receiver) = mpsc::channel();
        let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let probe_gate = gate.clone();
        let mut cache = Cache::new(move |_| {
            started.send(()).unwrap();
            let ready = probe_gate.0.lock().unwrap();
            drop(probe_gate.1.wait_while(ready, |ready| !*ready).unwrap());
            true
        });
        Arc::get_mut(&mut cache).unwrap().capacity = 6;
        for index in 0..6 {
            cache.lookup(format!("server-{index}"), query(&format!("path-{index}")));
        }
        for _ in 0..4 {
            receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        }
        assert!(receiver.try_recv().is_err());
        assert!(!cache.lookup("overflow".into(), query("overflow")));
        assert_eq!(cache.state.lock().unwrap().entries.len(), 6);
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        for _ in 0..2 {
            receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        }
    }
}
