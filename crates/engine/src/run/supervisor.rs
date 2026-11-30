use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use agent_runner_process::CancelFlag;
use agent_runner_store::Store;
use chrono::Utc;

pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15);
pub const STALE_AFTER: chrono::Duration = chrono::Duration::seconds(120);

pub struct Supervisor {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    lease: Arc<Mutex<Option<(i64, chrono::Duration)>>>,
}

impl Supervisor {
    pub fn start(database: PathBuf, run_id: String, cancel: CancelFlag) -> Supervisor {
        let stop = Arc::new(AtomicBool::new(false));
        let lease: Arc<Mutex<Option<(i64, chrono::Duration)>>> = Arc::new(Mutex::new(None));
        let handle = {
            let stop = stop.clone();
            let lease = lease.clone();
            std::thread::spawn(move || {
                let Ok(mut store) = Store::open(&database) else {
                    return;
                };
                let mut last_beat = Instant::now() - HEARTBEAT_INTERVAL;
                while !stop.load(Ordering::SeqCst) {
                    if let Ok(run) = store.run(&run_id)
                        && run.stop_requested
                    {
                        cancel.cancel();
                    }
                    if last_beat.elapsed() >= HEARTBEAT_INTERVAL {
                        let _ = store.heartbeat_run(&run_id);
                        let current = lease.lock().ok().and_then(|guard| *guard);
                        if let Some((task_id, ttl)) = current {
                            let _ = store.renew_lease(task_id, &run_id, Utc::now() + ttl);
                        }
                        last_beat = Instant::now();
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
            })
        };
        Supervisor {
            stop,
            handle: Some(handle),
            lease,
        }
    }

    pub fn track_lease(&self, task_id: i64, ttl: chrono::Duration) {
        if let Ok(mut guard) = self.lease.lock() {
            *guard = Some((task_id, ttl));
        }
    }

    pub fn clear_lease(&self) {
        if let Ok(mut guard) = self.lease.lock() {
            *guard = None;
        }
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
