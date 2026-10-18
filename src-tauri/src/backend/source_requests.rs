//! Process-wide metadata API scheduling. Image hosts have a separate budget.
use super::*;
use reqwest::blocking::Response;
use std::{
    collections::BTreeMap,
    sync::OnceLock,
    time::{Duration, Instant},
};

#[derive(Default)]
struct State {
    in_flight: usize,
    next: Option<Instant>,
    blocked: Option<Instant>,
    server_gap: Duration,
}
#[derive(Default)]
struct Limit {
    state: Mutex<State>,
}
static LIMITS: OnceLock<Mutex<BTreeMap<String, Arc<Limit>>>> = OnceLock::new();

fn limit(provider: &str) -> Result<Arc<Limit>> {
    let mut limits = LIMITS
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| invalid("来源请求队列不可用。"))?;
    Ok(limits.entry(provider.into()).or_default().clone())
}
fn policy(provider: &str) -> (usize, Duration) {
    match provider {
        // Bangumi has deployment-configurable limits; 2 concurrent / 4 starts per second is our cap.
        "bangumi" => (2, Duration::from_millis(250)),
        "vndb" => (2, Duration::from_millis(1550)), // 200 requests / 5 minutes + margin
        "hikarinagi" => (2, Duration::from_millis(1100)), // application default: 60 / minute
        "ymgal" => (1, Duration::from_millis(500)), // official docs ask clients to avoid concurrency
        "kun" => (2, Duration::ZERO),               // credential-aware pacing is in kun::wait_turn
        _ => (1, Duration::from_secs(1)),
    }
}
pub(crate) struct Permit {
    limit: Arc<Limit>,
}
impl Drop for Permit {
    fn drop(&mut self) {
        if let Ok(mut state) = self.limit.state.lock() {
            state.in_flight -= 1;
        }
    }
}
pub(crate) fn acquire(b: &Backend, provider: &str) -> Result<Permit> {
    acquire_with(b, limit(provider)?, policy(provider).0)
}
fn acquire_with(b: &Backend, limit: Arc<Limit>, max: usize) -> Result<Permit> {
    loop {
        b.ensure_search_active()?;
        {
            let mut state = limit
                .state
                .lock()
                .map_err(|_| invalid("来源请求队列不可用。"))?;
            if state.in_flight < max {
                state.in_flight += 1;
                return Ok(Permit {
                    limit: limit.clone(),
                });
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
pub(crate) fn pace(b: &Backend, provider: &str) -> Result<()> {
    let limit = limit(provider)?;
    pace_with(b, &limit, policy(provider).1)
}
fn pace_with(b: &Backend, limit: &Limit, gap: Duration) -> Result<()> {
    loop {
        b.ensure_search_active()?;
        let wait = {
            let mut state = limit
                .state
                .lock()
                .map_err(|_| invalid("来源请求队列不可用。"))?;
            let now = Instant::now();
            let until = state
                .next
                .into_iter()
                .chain(state.blocked)
                .max()
                .unwrap_or(now);
            if until <= now {
                state.next = Some(now + gap.max(state.server_gap));
                return Ok(());
            }
            until - now
        };
        std::thread::sleep(wait.min(Duration::from_millis(50)));
    }
}
pub(crate) fn observe(provider: &str, response: &Response) {
    let exhausted = response
        .headers()
        .get("x-ratelimit-remaining")
        .is_some_and(|v| v == "0");
    let limited = response.status().as_u16() == 429;
    let reset = response
        .headers()
        .get("x-ratelimit-reset")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    let per_minute = if matches!(provider, "hikarinagi" | "kun") {
        response
            .headers()
            .get("x-ratelimit-limit")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|v| *v > 0)
    } else {
        None
    };
    if let Ok(limit) = limit(provider) {
        if let Ok(mut state) = limit.state.lock() {
            if let Some(per_minute) = per_minute {
                let gap = Duration::from_secs_f64(63.0 / per_minute as f64);
                if gap > state.server_gap {
                    let next = Instant::now() + gap;
                    state.next = Some(state.next.map_or(next, |old| old.max(next)));
                }
                state.server_gap = gap;
            }
            if limited || exhausted {
                let delay = super::http_retry::retry_after(response)
                    .or_else(|| reset.map(Duration::from_secs))
                    .unwrap_or(Duration::from_secs(60));
                let until = Instant::now() + delay.min(Duration::from_secs(86400));
                state.blocked = Some(state.blocked.map_or(until, |old| old.max(until)));
            }
        }
    }
}

pub(crate) fn cooldown(provider: &str, duration: Duration) {
    if let Ok(limit) = limit(provider) {
        if let Ok(mut state) = limit.state.lock() {
            let until = Instant::now() + duration.min(Duration::from_secs(86400));
            state.blocked = Some(state.blocked.map_or(until, |old| old.max(until)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    };
    fn fixture() -> (PathBuf, Backend) {
        let root = std::env::temp_dir().join(format!("neko-rate-{}", id()));
        let b = Backend::open(root.clone()).unwrap();
        (root, b)
    }
    #[test]
    fn permits_cap_concurrency_and_drop_releases_waiters() {
        let (root, b) = fixture();
        let limit = Arc::new(Limit::default());
        let first = acquire_with(&b, limit.clone(), 2).unwrap();
        let second = acquire_with(&b, limit.clone(), 2).unwrap();
        std::thread::scope(|scope| {
            let (sent, received) = mpsc::channel();
            let limit = limit.clone();
            let b = &b;
            let job = scope.spawn(move || {
                let permit = acquire_with(b, limit, 2).unwrap();
                sent.send(()).unwrap();
                permit
            });
            assert!(received.recv_timeout(Duration::from_millis(60)).is_err());
            drop(first);
            received.recv_timeout(Duration::from_secs(2)).unwrap();
            drop(job.join().unwrap());
        });
        drop(second);
        assert_eq!(limit.state.lock().unwrap().in_flight, 0);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn cooldown_and_queue_waits_obey_deadline_and_cancellation() {
        let (root, b) = fixture();
        let limit = Arc::new(Limit::default());
        limit.state.lock().unwrap().blocked = Some(Instant::now() + Duration::from_secs(60));
        let mut worker = b.clone();
        worker.metadata_deadline = Some(Instant::now() + Duration::from_millis(40));
        assert_eq!(
            pace_with(&worker, &limit, Duration::ZERO).unwrap_err().0,
            ErrorCode::NetworkUnavailable
        );
        let flag = Arc::new(AtomicBool::new(true));
        worker.metadata_deadline = None;
        worker.metadata_search_cancelled = Some(flag.clone());
        let permit = acquire_with(&b, limit.clone(), 1).unwrap();
        assert!(acquire_with(&worker, limit, 1).is_err());
        flag.store(false, Ordering::Release);
        drop(permit);
        assert_eq!(policy("ymgal").0, 1);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn starts_are_spaced_across_concurrent_callers() {
        let (root, b) = fixture();
        let limit = Limit::default();
        let gap = Duration::from_millis(20);
        let mut starts = std::thread::scope(|scope| {
            let jobs = (0..3)
                .map(|_| {
                    scope.spawn(|| {
                        pace_with(&b, &limit, gap).unwrap();
                        Instant::now()
                    })
                })
                .collect::<Vec<_>>();
            jobs.into_iter()
                .map(|j| j.join().unwrap())
                .collect::<Vec<_>>()
        });
        starts.sort();
        assert!(starts
            .windows(2)
            .all(|w| w[1] - w[0] >= Duration::from_millis(18)));
        std::fs::remove_dir_all(root).unwrap();
    }
}
