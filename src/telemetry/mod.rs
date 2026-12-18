use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
    Arc, Condvar, Mutex,
};
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "windows")]
pub use windows::{current_thread_cpu_us, TelemetryCollector};

#[cfg(target_os = "linux")]
pub use linux::{current_thread_cpu_us, TelemetryCollector};

#[derive(Clone, Debug, Default)]
pub struct BatteryInfo {
    pub percent: u8,
    pub charging: bool,
}

#[derive(Clone, Debug, Default)]
pub struct TelemetrySnapshot {
    pub cpu_percent: f32,
    pub cpu_mhz: f32,
    pub temp_c: Option<f32>,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
    pub ram_percent: f32,
    pub disk_free_gb: f32,
    pub disk_total_gb: f32,
    pub disk_used_percent: f32,
    pub net_rx_bps: f64,
    pub net_tx_bps: f64,
    pub uptime_secs: u64,
    pub battery: Option<BatteryInfo>,
    pub gpu_percent: Option<f32>,
    pub gpu_vram_used_mb: Option<f32>,
    pub gpu_vram_shared_mb: Option<f32>,
    pub gpu_temp_c: Option<f32>,
}

/// Bitmask selecting which optional telemetry subsystems to poll on each 1 Hz tick.
pub const MASK_GPU: u8 = 1 << 0;
pub const MASK_NET: u8 = 1 << 1;
pub const MASK_DISK: u8 = 1 << 2;
pub const MASK_BATTERY: u8 = 1 << 3;
pub const MASK_ALL: u8 = MASK_GPU | MASK_NET | MASK_DISK | MASK_BATTERY;

#[derive(Clone, Debug)]
pub struct TelemetryState {
    pub latest: TelemetrySnapshot,
    pub cpu_history: VecDeque<f32>,
}

impl Default for TelemetryState {
    fn default() -> Self {
        Self {
            latest: TelemetrySnapshot::default(),
            cpu_history: VecDeque::with_capacity(60),
        }
    }
}

pub struct TelemetryService {
    state: Arc<Mutex<TelemetryState>>,
    stop: Arc<(Mutex<bool>, Condvar)>,
    sample_mask: Arc<AtomicU8>,
    refresh_now: Arc<AtomicBool>,
    pub thread_cpu_us: Arc<AtomicU64>,
    pub last_sample_us: Arc<AtomicU64>,
    pub last_pdh_us: Arc<AtomicU64>,
    pub last_net_us: Arc<AtomicU64>,
    pub version: Arc<AtomicU64>,
}

impl TelemetryService {
    pub fn spawn<F>(initial_mask: u8, on_update: F) -> Self
    where
        F: Fn(&TelemetrySnapshot) + Send + 'static,
    {
        let mut collector = TelemetryCollector::new();
        let initial = TelemetryState {
            latest: collector.latest.clone(),
            cpu_history: collector.cpu_history.clone(),
        };
        let state = Arc::new(Mutex::new(initial));
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let sample_mask = Arc::new(AtomicU8::new(initial_mask));
        let refresh_now = Arc::new(AtomicBool::new(false));
        let thread_cpu_us = Arc::new(AtomicU64::new(0));
        let last_sample_us = Arc::new(AtomicU64::new(0));
        let last_pdh_us = Arc::new(AtomicU64::new(0));
        let last_net_us = Arc::new(AtomicU64::new(0));
        let version = Arc::new(AtomicU64::new(1));

        let state_ref = state.clone();
        let stop_ref = stop.clone();
        let mask_ref = sample_mask.clone();
        let refresh_ref = refresh_now.clone();
        let cpu_ref = thread_cpu_us.clone();
        let sample_ref = last_sample_us.clone();
        let pdh_ref = last_pdh_us.clone();
        let net_ref = last_net_us.clone();
        let ver_ref = version.clone();
        std::thread::spawn(move || {
            let (lock, cvar) = &*stop_ref;
            let mut stopped = lock.lock().unwrap();
            while !*stopped {
                // Block cleanly on Condvar until the exact next 1s tick (zero spin, instant shutdown!)
                if !refresh_ref.swap(false, Ordering::AcqRel) {
                    let (guard, _) = cvar.wait_timeout(stopped, Duration::from_secs(1)).unwrap();
                    stopped = guard;
                    if *stopped {
                        break;
                    }
                    refresh_ref.store(false, Ordering::Release);
                }
                drop(stopped);

                let mask = mask_ref.load(Ordering::Relaxed);
                let t0 = Instant::now();
                let (pdh_us, net_us) = collector.sample_timed(mask);
                sample_ref.store(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
                pdh_ref.store(pdh_us, Ordering::Relaxed);
                net_ref.store(net_us, Ordering::Relaxed);

                let snap_copy = collector.latest.clone();
                if let Ok(mut guard) = state_ref.lock() {
                    guard.latest = snap_copy.clone();
                    guard.cpu_history = collector.cpu_history.clone();
                }
                ver_ref.fetch_add(1, Ordering::Relaxed);
                cpu_ref.store(current_thread_cpu_us(), Ordering::Relaxed);
                on_update(&snap_copy);

                stopped = lock.lock().unwrap();
            }
        });

        Self {
            state,
            stop,
            sample_mask,
            refresh_now,
            thread_cpu_us,
            last_sample_us,
            last_pdh_us,
            last_net_us,
            version,
        }
    }

    pub fn set_sample_mask(&self, mask: u8) {
        let prev = self.sample_mask.swap(mask, Ordering::Relaxed);
        let newly_enabled = mask & !prev;
        if (newly_enabled & (MASK_GPU | MASK_NET | MASK_DISK)) != 0 {
            self.refresh_now.store(true, Ordering::Release);
            self.stop.1.notify_one();
        }
    }

    pub fn snapshot(&self) -> TelemetryState {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn try_snapshot(&self) -> Option<TelemetryState> {
        self.state.try_lock().ok().map(|g| g.clone())
    }
}

impl Drop for TelemetryService {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.stop;
        if let Ok(mut stopped) = lock.lock() {
            *stopped = true;
            cvar.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_history_does_not_prefill_zeros() {
        assert!(TelemetryState::default().cpu_history.is_empty());
        let collector = TelemetryCollector::new();
        assert_eq!(collector.cpu_history.len(), 1);
    }
}
