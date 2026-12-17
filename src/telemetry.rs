use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Condvar, Mutex,
};
use std::time::{Duration, Instant};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhExpandWildCardPathW,
    PdhGetFormattedCounterValue, PdhOpenQueryW, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE,
    PDH_MORE_DATA,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{
    GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};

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
}

pub struct TelemetryCollector {
    query: isize,
    cpu_time: Option<isize>,
    cpu_perf: Option<isize>,
    cpu_freq: Option<isize>,
    temp_counters: Vec<isize>,
    last_net: Option<(u64, u64, Instant)>,
    pub cpu_history: VecDeque<f32>,
    pub latest: TelemetrySnapshot,
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

impl TelemetryCollector {
    pub fn new() -> Self {
        let mut query: isize = 0;
        let mut cpu_time = None;
        let mut cpu_perf = None;
        let mut cpu_freq = None;
        let mut temp_counters = Vec::new();

        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) == ERROR_SUCCESS.0 {
                cpu_time =
                    Self::add_counter(query, r"\Processor Information(_Total)\% Processor Time");
                cpu_perf = Self::add_counter(
                    query,
                    r"\Processor Information(_Total)\% Processor Performance",
                );
                cpu_freq =
                    Self::add_counter(query, r"\Processor Information(_Total)\Processor Frequency");

                for path in Self::expand_wildcard(r"\Thermal Zone Information(*)\Temperature") {
                    if let Some(c) = Self::add_counter(query, &path) {
                        temp_counters.push(c);
                    }
                }

                // Initial prime collection (PDH rate counters require 2 samples)
                let _ = PdhCollectQueryData(query);
            }
        }

        let history = VecDeque::with_capacity(60);

        let mut collector = Self {
            query,
            cpu_time,
            cpu_perf,
            cpu_freq,
            temp_counters,
            last_net: Self::read_net_totals().map(|(rx, tx)| (rx, tx, Instant::now())),
            cpu_history: history,
            latest: TelemetrySnapshot::default(),
        };
        collector.sample();
        collector
    }

    unsafe fn add_counter(query: isize, path: &str) -> Option<isize> {
        let wide = to_wide(path);
        let mut counter: isize = 0;
        if PdhAddEnglishCounterW(query, PCWSTR(wide.as_ptr()), 0, &mut counter) == ERROR_SUCCESS.0 {
            Some(counter)
        } else {
            None
        }
    }

    unsafe fn expand_wildcard(pattern: &str) -> Vec<String> {
        let wide = to_wide(pattern);
        let mut len: u32 = 0;
        let status = PdhExpandWildCardPathW(
            PCWSTR::null(),
            PCWSTR(wide.as_ptr()),
            PWSTR::null(),
            &mut len,
            0,
        );
        if status != PDH_MORE_DATA && status != ERROR_SUCCESS.0 || len == 0 {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        let status = PdhExpandWildCardPathW(
            PCWSTR::null(),
            PCWSTR(wide.as_ptr()),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
            0,
        );
        if status != ERROR_SUCCESS.0 {
            return Vec::new();
        }
        // Multi-SZ list separated by NUL, terminated by double NUL
        buf.split(|&c| c == 0)
            .filter(|slice| !slice.is_empty())
            .map(String::from_utf16_lossy)
            .collect()
    }

    unsafe fn read_double(counter: Option<isize>) -> Option<f64> {
        let c = counter?;
        let mut val = PDH_FMT_COUNTERVALUE::default();
        if PdhGetFormattedCounterValue(c, PDH_FMT_DOUBLE, None, &mut val) == ERROR_SUCCESS.0 {
            Some(val.Anonymous.doubleValue)
        } else {
            None
        }
    }

    fn read_net_totals() -> Option<(u64, u64)> {
        unsafe {
            let mut table_ptr: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            if GetIfTable2(&mut table_ptr).is_err() || table_ptr.is_null() {
                return None;
            }
            let table = &*table_ptr;
            let count = table.NumEntries as usize;
            let rows = std::slice::from_raw_parts(table.Table.as_ptr(), count);

            let mut rx: u64 = 0;
            let mut tx: u64 = 0;
            for row in rows {
                // Skip loopback (type 24) and inactive adapters
                if row.Type != 24 && row.OperStatus == IfOperStatusUp {
                    rx = rx.saturating_add(row.InOctets);
                    tx = tx.saturating_add(row.OutOctets);
                }
            }
            FreeMibTable(table_ptr as *const _);
            Some((rx, tx))
        }
    }

    pub fn sample(&mut self) {
        let _ = self.sample_timed();
    }

    pub fn sample_timed(&mut self) -> (u64, u64) {
        let mut snap = TelemetrySnapshot::default();
        let pdh_t0 = Instant::now();

        unsafe {
            if self.query != 0 && PdhCollectQueryData(self.query) == ERROR_SUCCESS.0 {
                if let Some(cpu) = Self::read_double(self.cpu_time) {
                    snap.cpu_percent = (cpu as f32).clamp(0.0, 100.0);
                }
                let base_mhz = Self::read_double(self.cpu_freq).unwrap_or(0.0);
                let perf_pct = Self::read_double(self.cpu_perf).unwrap_or(100.0);
                if base_mhz > 0.0 {
                    snap.cpu_mhz = (base_mhz * (perf_pct / 100.0)) as f32;
                }

                let mut max_temp: Option<f32> = None;
                for &tc in &self.temp_counters {
                    if let Some(kelvin) = Self::read_double(Some(tc)) {
                        let c = (kelvin - 273.15) as f32;
                        if c > 5.0 && c < 130.0 {
                            max_temp = Some(match max_temp {
                                Some(prev) => prev.max(c),
                                None => c,
                            });
                        }
                    }
                }
                snap.temp_c = max_temp;
            }
        }
        let pdh_us = pdh_t0.elapsed().as_micros() as u64;

        unsafe {
            // Memory
            let mut mem = MEMORYSTATUSEX {
                dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
                ..Default::default()
            };
            if GlobalMemoryStatusEx(&mut mem).is_ok() && mem.ullTotalPhys > 0 {
                let total_gb = mem.ullTotalPhys as f64 / (1024.0 * 1024.0 * 1024.0);
                let avail_gb = mem.ullAvailPhys as f64 / (1024.0 * 1024.0 * 1024.0);
                let used_gb = (total_gb - avail_gb).max(0.0);
                snap.ram_total_gb = total_gb as f32;
                snap.ram_used_gb = used_gb as f32;
                snap.ram_percent = ((used_gb / total_gb) * 100.0) as f32;
            }

            // Storage C:\
            let drive = to_wide("C:\\");
            let mut free_avail: u64 = 0;
            let mut total_bytes: u64 = 0;
            let mut total_free: u64 = 0;
            if GetDiskFreeSpaceExW(
                PCWSTR(drive.as_ptr()),
                Some(&mut free_avail),
                Some(&mut total_bytes),
                Some(&mut total_free),
            )
            .is_ok()
                && total_bytes > 0
            {
                let total_gb = total_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                let free_gb = free_avail as f64 / (1024.0 * 1024.0 * 1024.0);
                snap.disk_total_gb = total_gb as f32;
                snap.disk_free_gb = free_gb as f32;
                snap.disk_used_percent = (((total_gb - free_gb) / total_gb) * 100.0) as f32;
            }

            // Battery (auto-hide when absent: BatteryFlag bit 128 = No system battery)
            let mut power = SYSTEM_POWER_STATUS::default();
            if GetSystemPowerStatus(&mut power).is_ok() {
                let no_battery = (power.BatteryFlag & 128) != 0 || power.BatteryFlag == 255;
                if !no_battery && power.BatteryLifePercent <= 100 {
                    snap.battery = Some(BatteryInfo {
                        percent: power.BatteryLifePercent,
                        charging: power.ACLineStatus == 1 || (power.BatteryFlag & 8) != 0,
                    });
                }
            }

            // Uptime
            snap.uptime_secs = GetTickCount64() / 1000;
        }

        // Network rate
        let net_t0 = Instant::now();
        if let Some((rx, tx)) = Self::read_net_totals() {
            let now = Instant::now();
            if let Some((prev_rx, prev_tx, prev_t)) = self.last_net {
                let dt = now.duration_since(prev_t).as_secs_f64();
                if dt > 0.1 {
                    snap.net_rx_bps = rx.saturating_sub(prev_rx) as f64 / dt;
                    snap.net_tx_bps = tx.saturating_sub(prev_tx) as f64 / dt;
                }
            }
            self.last_net = Some((rx, tx, now));
        }
        let net_us = net_t0.elapsed().as_micros() as u64;

        if self.cpu_history.len() >= 60 {
            self.cpu_history.pop_front();
        }
        self.cpu_history.push_back(snap.cpu_percent);
        self.latest = snap;
        (pdh_us, net_us)
    }
}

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

pub fn current_thread_cpu_us() -> u64 {
    unsafe {
        let mut create = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        if GetThreadTimes(
            GetCurrentThread(),
            &mut create,
            &mut exit,
            &mut kernel,
            &mut user,
        )
        .is_ok()
        {
            let k = ((kernel.dwHighDateTime as u64) << 32) | (kernel.dwLowDateTime as u64);
            let u = ((user.dwHighDateTime as u64) << 32) | (user.dwLowDateTime as u64);
            (k + u) / 10 // 100ns ticks -> microseconds
        } else {
            0
        }
    }
}

pub struct TelemetryService {
    state: Arc<Mutex<TelemetryState>>,
    stop: Arc<(Mutex<bool>, Condvar)>,
    pub thread_cpu_us: Arc<AtomicU64>,
    pub last_sample_us: Arc<AtomicU64>,
    pub last_pdh_us: Arc<AtomicU64>,
    pub last_net_us: Arc<AtomicU64>,
    pub version: Arc<AtomicU64>,
}

impl TelemetryService {
    pub fn spawn<F>(on_update: F) -> Self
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
        let thread_cpu_us = Arc::new(AtomicU64::new(0));
        let last_sample_us = Arc::new(AtomicU64::new(0));
        let last_pdh_us = Arc::new(AtomicU64::new(0));
        let last_net_us = Arc::new(AtomicU64::new(0));
        let version = Arc::new(AtomicU64::new(1));

        let state_ref = state.clone();
        let stop_ref = stop.clone();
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
                let (guard, _) = cvar.wait_timeout(stopped, Duration::from_secs(1)).unwrap();
                stopped = guard;
                if *stopped {
                    break;
                }
                drop(stopped);

                let t0 = Instant::now();
                let (pdh_us, net_us) = collector.sample_timed();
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
            thread_cpu_us,
            last_sample_us,
            last_pdh_us,
            last_net_us,
            version,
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

impl Drop for TelemetryCollector {
    fn drop(&mut self) {
        unsafe {
            if self.query != 0 {
                let _ = PdhCloseQuery(self.query);
            }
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
