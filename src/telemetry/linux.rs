use super::{
    BatteryInfo, TelemetrySnapshot, MASK_ALL, MASK_BATTERY, MASK_DISK, MASK_GPU, MASK_NET,
};
use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

#[derive(Clone, Copy, Debug)]
struct CpuTimes {
    idle: u64,
    total: u64,
}

#[derive(Clone, Copy, Debug, Default)]
struct GpuSample {
    percent: Option<f32>,
    vram_used_mb: Option<f32>,
    vram_shared_mb: Option<f32>,
    temp_c: Option<f32>,
}

pub struct TelemetryCollector {
    prev_cpu: Option<CpuTimes>,
    disk_refresh_tick: u32,
    last_net: Option<(u64, u64, Instant)>,
    has_nvidia_smi: Option<bool>,
    pub cpu_history: VecDeque<f32>,
    pub latest: TelemetrySnapshot,
}

pub fn current_thread_cpu_us() -> u64 {
    unsafe {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        if libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) == 0 {
            (ts.tv_sec.max(0) as u64)
                .saturating_mul(1_000_000)
                .saturating_add((ts.tv_nsec.max(0) as u64) / 1_000)
        } else {
            0
        }
    }
}

fn parse_proc_stat_cpu(content: &str) -> Option<CpuTimes> {
    let line = content.lines().find(|l| l.starts_with("cpu "))?;
    let nums: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|s| s.parse::<u64>().ok())
        .collect();
    if nums.len() < 4 {
        return None;
    }
    let user = nums[0];
    let nice = nums[1];
    let system = nums[2];
    let idle = nums[3];
    let iowait = nums.get(4).copied().unwrap_or(0);
    let irq = nums.get(5).copied().unwrap_or(0);
    let softirq = nums.get(6).copied().unwrap_or(0);
    let steal = nums.get(7).copied().unwrap_or(0);
    let idle_all = idle.saturating_add(iowait);
    let non_idle = user
        .saturating_add(nice)
        .saturating_add(system)
        .saturating_add(irq)
        .saturating_add(softirq)
        .saturating_add(steal);
    Some(CpuTimes {
        idle: idle_all,
        total: idle_all.saturating_add(non_idle),
    })
}

fn read_cpu_mhz() -> Option<f32> {
    // 1. Prefer sysfs cpufreq scaling_cur_freq (kHz) averaged across online cores
    let mut sum_khz = 0.0_f64;
    let mut count = 0u32;
    if let Ok(entries) = fs::read_dir("/sys/devices/system/cpu") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(s) = name.to_str() else {
                continue;
            };
            if !s.starts_with("cpu") || !s[3..].bytes().all(|b| b.is_ascii_digit()) || s.len() == 3
            {
                continue;
            }
            let cpufreq = entry.path().join("cpufreq");
            let raw = fs::read_to_string(cpufreq.join("scaling_cur_freq"))
                .or_else(|_| fs::read_to_string(cpufreq.join("cpuinfo_cur_freq")));
            if let Ok(text) = raw {
                if let Ok(khz) = text.trim().parse::<f64>() {
                    if khz > 0.0 {
                        sum_khz += khz;
                        count += 1;
                    }
                }
            }
        }
    }
    if count > 0 {
        return Some((sum_khz / count as f64 / 1000.0) as f32);
    }

    // 2. Fallback: parse `cpu MHz` from /proc/cpuinfo
    let content = fs::read_to_string("/proc/cpuinfo").ok()?;
    parse_cpuinfo_mhz(&content)
}

fn parse_cpuinfo_mhz(content: &str) -> Option<f32> {
    let mut sum = 0.0_f64;
    let mut count = 0u32;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("cpu MHz") {
            if let Some((_, val)) = rest.split_once(':') {
                if let Ok(mhz) = val.trim().parse::<f64>() {
                    if mhz > 0.0 {
                        sum += mhz;
                        count += 1;
                    }
                }
            }
        }
    }
    if count > 0 {
        Some((sum / count as f64) as f32)
    } else {
        None
    }
}

/// Returns `(used_gb, total_gb, percent)` from `/proc/meminfo`.
fn parse_meminfo(content: &str) -> Option<(f32, f32, f32)> {
    let mut total_kb: Option<u64> = None;
    let mut avail_kb: Option<u64> = None;
    let mut free_kb: u64 = 0;
    let mut buffers_kb: u64 = 0;
    let mut cached_kb: u64 = 0;

    for line in content.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let Some(num) = rest
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<u64>().ok())
        else {
            continue;
        };
        match key {
            "MemTotal" => total_kb = Some(num),
            "MemAvailable" => avail_kb = Some(num),
            "MemFree" => free_kb = num,
            "Buffers" => buffers_kb = num,
            "Cached" => cached_kb = num,
            _ => {}
        }
    }

    let total = total_kb?;
    if total == 0 {
        return None;
    }
    let avail = avail_kb
        .unwrap_or_else(|| free_kb.saturating_add(buffers_kb).saturating_add(cached_kb))
        .min(total);
    let used = total.saturating_sub(avail);
    let total_gb = total as f64 / (1024.0 * 1024.0);
    let used_gb = used as f64 / (1024.0 * 1024.0);
    let pct = (used as f64 / total as f64) * 100.0;
    Some((used_gb as f32, total_gb as f32, pct as f32))
}

fn read_root_disk() -> Option<(f32, f32, f32)> {
    let path = b"/\0";
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(path.as_ptr() as *const libc::c_char, &mut stat) };
    if rc != 0 {
        return None;
    }
    let frsize = if stat.f_frsize > 0 {
        stat.f_frsize as u128
    } else {
        stat.f_bsize as u128
    };
    let total_bytes = (stat.f_blocks as u128).saturating_mul(frsize);
    if total_bytes == 0 {
        return None;
    }
    let avail_bytes = (stat.f_bavail as u128).saturating_mul(frsize);
    let total_gb = total_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    let free_gb = avail_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    let used_pct = (((total_gb - free_gb).max(0.0)) / total_gb) * 100.0;
    Some((free_gb as f32, total_gb as f32, used_pct as f32))
}

fn parse_net_dev(content: &str) -> (u64, u64) {
    let mut rx_total: u64 = 0;
    let mut tx_total: u64 = 0;
    for line in content.lines().skip(2) {
        let Some((iface_raw, rest)) = line.split_once(':') else {
            continue;
        };
        let iface = iface_raw.trim();
        if iface == "lo" || iface.is_empty() {
            continue;
        }
        let oper = fs::read_to_string(format!("/sys/class/net/{}/operstate", iface))
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        if oper == "down" {
            continue;
        }
        let mut cols = rest.split_whitespace();
        let rx = cols.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        // Columns: rx_bytes(0), packets(1), errs(2), drop(3), fifo(4), frame(5), compressed(6), multicast(7), tx_bytes(8)
        let tx = cols.nth(7).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        rx_total = rx_total.saturating_add(rx);
        tx_total = tx_total.saturating_add(tx);
    }
    (rx_total, tx_total)
}

fn read_battery() -> Option<BatteryInfo> {
    let entries = fs::read_dir("/sys/class/power_supply").ok()?;
    let mut total_now: f64 = 0.0;
    let mut total_full: f64 = 0.0;
    let mut cap_sum: f64 = 0.0;
    let mut cap_count: u32 = 0;
    let mut any_battery = false;
    let mut any_charging = false;

    for entry in entries.flatten() {
        let dir = entry.path();
        let kind = fs::read_to_string(dir.join("type")).unwrap_or_default();
        if kind.trim() != "Battery" {
            continue;
        }
        // Skip peripheral batteries (mice/keyboards) when scope is reported as "Device"
        if let Ok(scope) = fs::read_to_string(dir.join("scope")) {
            if scope.trim().eq_ignore_ascii_case("Device") {
                continue;
            }
        }
        any_battery = true;
        let status = fs::read_to_string(dir.join("status")).unwrap_or_default();
        if status.trim().eq_ignore_ascii_case("Charging") {
            any_charging = true;
        }

        let energy_pair = read_u64(&dir.join("energy_now"))
            .zip(read_u64(&dir.join("energy_full")))
            .or_else(|| read_u64(&dir.join("charge_now")).zip(read_u64(&dir.join("charge_full"))));
        if let Some((now, full)) = energy_pair {
            if full > 0 {
                total_now += now as f64;
                total_full += full as f64;
                continue;
            }
        }
        if let Some(cap) = read_u64(&dir.join("capacity")) {
            cap_sum += (cap as f64).clamp(0.0, 100.0);
            cap_count += 1;
        }
    }

    if !any_battery {
        return None;
    }

    let pct = if total_full > 0.0 {
        ((total_now / total_full) * 100.0).round().clamp(0.0, 100.0) as u8
    } else if cap_count > 0 {
        (cap_sum / cap_count as f64).round().clamp(0.0, 100.0) as u8
    } else {
        return None;
    };

    Some(BatteryInfo {
        percent: pct,
        charging: any_charging,
    })
}

fn read_u64(path: &Path) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse::<u64>().ok()
}

fn is_gpu_hwmon_name(name: &str) -> bool {
    matches!(
        name,
        "amdgpu" | "radeon" | "nouveau" | "i915" | "xe" | "nvidia"
    )
}

fn read_temperatures() -> (Option<f32>, Option<f32>) {
    let mut cpu_max: Option<f32> = None;
    let mut gpu_max: Option<f32> = None;

    if let Ok(entries) = fs::read_dir("/sys/class/hwmon") {
        for entry in entries.flatten() {
            let dir = entry.path();
            let driver = fs::read_to_string(dir.join("name"))
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let is_gpu = is_gpu_hwmon_name(&driver);
            let Ok(files) = fs::read_dir(&dir) else {
                continue;
            };
            for f in files.flatten() {
                let fname = f.file_name();
                let Some(s) = fname.to_str() else {
                    continue;
                };
                if !s.starts_with("temp") || !s.ends_with("_input") {
                    continue;
                }
                if let Ok(raw) = fs::read_to_string(f.path()) {
                    if let Ok(milli_c) = raw.trim().parse::<f32>() {
                        let c = milli_c / 1000.0;
                        if c > 5.0 && c < 130.0 {
                            if is_gpu {
                                gpu_max = Some(gpu_max.map_or(c, |p| p.max(c)));
                            } else {
                                cpu_max = Some(cpu_max.map_or(c, |p| p.max(c)));
                            }
                        }
                    }
                }
            }
        }
    }

    if cpu_max.is_none() {
        if let Ok(entries) = fs::read_dir("/sys/class/thermal") {
            for entry in entries.flatten() {
                let fname = entry.file_name();
                let Some(s) = fname.to_str() else {
                    continue;
                };
                if !s.starts_with("thermal_zone") {
                    continue;
                }
                if let Ok(raw) = fs::read_to_string(entry.path().join("temp")) {
                    if let Ok(milli_c) = raw.trim().parse::<f32>() {
                        let c = milli_c / 1000.0;
                        if c > 5.0 && c < 130.0 {
                            cpu_max = Some(cpu_max.map_or(c, |p| p.max(c)));
                        }
                    }
                }
            }
        }
    }

    (cpu_max, gpu_max)
}

fn read_drm_gpu() -> GpuSample {
    let mut out = GpuSample::default();
    let Ok(entries) = fs::read_dir("/sys/class/drm") else {
        return out;
    };
    let mut vram_sum_mb = 0.0_f64;
    let mut shared_sum_mb = 0.0_f64;
    let mut any_vram = false;
    let mut any_shared = false;

    for entry in entries.flatten() {
        let fname = entry.file_name();
        let Some(s) = fname.to_str() else {
            continue;
        };
        if !s.starts_with("card") || s.contains('-') || !s[4..].bytes().all(|b| b.is_ascii_digit())
        {
            continue;
        }
        let dev = entry.path().join("device");
        if let Some(busy) = read_u64(&dev.join("gpu_busy_percent")) {
            let pct = (busy as f32).clamp(0.0, 100.0);
            out.percent = Some(out.percent.map_or(pct, |p| p.max(pct)));
        }
        if let Some(vram) = read_u64(&dev.join("mem_info_vram_used")) {
            if vram > 0 {
                vram_sum_mb += vram as f64 / (1024.0 * 1024.0);
                any_vram = true;
            }
        }
        if let Some(gtt) = read_u64(&dev.join("mem_info_gtt_used")) {
            if gtt > 0 {
                shared_sum_mb += gtt as f64 / (1024.0 * 1024.0);
                any_shared = true;
            }
        }
    }

    if any_vram {
        out.vram_used_mb = Some(vram_sum_mb as f32);
    }
    if any_shared {
        out.vram_shared_mb = Some(shared_sum_mb as f32);
    }
    out
}

fn parse_nvidia_smi_csv(stdout: &str) -> GpuSample {
    let mut out = GpuSample::default();
    let mut vram_sum = 0.0_f32;
    let mut any_vram = false;

    for line in stdout.lines() {
        let parts: Vec<&str> = line.split(',').map(str::trim).collect();
        if parts.len() < 3 {
            continue;
        }
        if let Ok(util) = parts[0].parse::<f32>() {
            if util.is_finite() && (0.0..=100.0).contains(&util) {
                out.percent = Some(out.percent.map_or(util, |p| p.max(util)));
            }
        }
        if let Ok(mem_mb) = parts[1].parse::<f32>() {
            if mem_mb.is_finite() && mem_mb > 0.0 {
                vram_sum += mem_mb;
                any_vram = true;
            }
        }
        if let Ok(temp) = parts[2].parse::<f32>() {
            if temp.is_finite() && temp > 5.0 && temp < 130.0 {
                out.temp_c = Some(out.temp_c.map_or(temp, |p| p.max(temp)));
            }
        }
    }
    if any_vram {
        out.vram_used_mb = Some(vram_sum);
    }
    out
}

fn read_uptime_secs() -> Option<u64> {
    let raw = fs::read_to_string("/proc/uptime").ok()?;
    parse_uptime(&raw)
}

fn parse_uptime(content: &str) -> Option<u64> {
    let secs = content.split_whitespace().next()?.parse::<f64>().ok()?;
    if secs.is_finite() && secs >= 0.0 {
        Some(secs as u64)
    } else {
        None
    }
}

impl TelemetryCollector {
    pub fn new() -> Self {
        let prev_cpu = fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|s| parse_proc_stat_cpu(&s));
        let mut collector = Self {
            prev_cpu,
            disk_refresh_tick: 0,
            last_net: None,
            has_nvidia_smi: None,
            cpu_history: VecDeque::with_capacity(60),
            latest: TelemetrySnapshot::default(),
        };
        let _ = collector.sample_timed(MASK_DISK | MASK_BATTERY);
        collector
    }

    fn read_nvidia_gpu(&mut self) -> Option<GpuSample> {
        let available = match self.has_nvidia_smi {
            Some(v) => v,
            None => {
                let ok = Path::new("/dev/nvidiactl").exists()
                    && Command::new("nvidia-smi")
                        .arg("--version")
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status()
                        .map(|s| s.success())
                        .unwrap_or(false);
                self.has_nvidia_smi = Some(ok);
                ok
            }
        };
        if !available {
            return None;
        }
        let output = Command::new("nvidia-smi")
            .args([
                "--query-gpu=utilization.gpu,memory.used,temperature.gpu",
                "--format=csv,noheader,nounits",
            ])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        Some(parse_nvidia_smi_csv(&text))
    }

    #[allow(dead_code)]
    pub fn sample(&mut self) {
        let _ = self.sample_timed(MASK_ALL);
    }

    pub fn sample_timed(&mut self, mask: u8) -> (u64, u64) {
        let prev = self.latest.clone();
        let mut snap = TelemetrySnapshot {
            disk_free_gb: prev.disk_free_gb,
            disk_total_gb: prev.disk_total_gb,
            disk_used_percent: prev.disk_used_percent,
            battery: prev.battery,
            gpu_percent: prev.gpu_percent,
            gpu_vram_used_mb: prev.gpu_vram_used_mb,
            gpu_vram_shared_mb: prev.gpu_vram_shared_mb,
            gpu_temp_c: prev.gpu_temp_c,
            ..Default::default()
        };

        let sys_t0 = Instant::now();

        if let Ok(stat) = fs::read_to_string("/proc/stat") {
            if let Some(cur) = parse_proc_stat_cpu(&stat) {
                if let Some(prev_t) = self.prev_cpu {
                    let dt_total = cur.total.saturating_sub(prev_t.total);
                    let dt_idle = cur.idle.saturating_sub(prev_t.idle);
                    if dt_total > 0 {
                        let active = dt_total.saturating_sub(dt_idle) as f64;
                        snap.cpu_percent =
                            ((active / dt_total as f64) * 100.0).clamp(0.0, 100.0) as f32;
                    }
                }
                self.prev_cpu = Some(cur);
            }
        }

        if let Some(mhz) = read_cpu_mhz() {
            snap.cpu_mhz = mhz;
        }

        let (cpu_temp, hwmon_gpu_temp) = read_temperatures();
        snap.temp_c = cpu_temp;
        if hwmon_gpu_temp.is_some() {
            snap.gpu_temp_c = hwmon_gpu_temp;
        }

        if (mask & MASK_GPU) != 0 {
            let drm = read_drm_gpu();
            snap.gpu_percent = drm.percent;
            snap.gpu_vram_used_mb = drm.vram_used_mb;
            snap.gpu_vram_shared_mb = drm.vram_shared_mb;

            if let Some(nv) = self.read_nvidia_gpu() {
                if let Some(p) = nv.percent {
                    snap.gpu_percent = Some(snap.gpu_percent.map_or(p, |cur| cur.max(p)));
                }
                if let Some(v) = nv.vram_used_mb {
                    snap.gpu_vram_used_mb = Some(snap.gpu_vram_used_mb.map_or(v, |cur| cur + v));
                }
                if let Some(t) = nv.temp_c {
                    snap.gpu_temp_c = Some(snap.gpu_temp_c.map_or(t, |cur| cur.max(t)));
                }
            }
        }

        let sys_us = sys_t0.elapsed().as_micros() as u64;

        if let Ok(meminfo) = fs::read_to_string("/proc/meminfo") {
            if let Some((used_gb, total_gb, pct)) = parse_meminfo(&meminfo) {
                snap.ram_used_gb = used_gb;
                snap.ram_total_gb = total_gb;
                snap.ram_percent = pct;
            }
        }

        if (mask & MASK_DISK) != 0 {
            if self.disk_refresh_tick.is_multiple_of(10) || snap.disk_total_gb <= 0.0 {
                if let Some((free_gb, total_gb, used_pct)) = read_root_disk() {
                    snap.disk_free_gb = free_gb;
                    snap.disk_total_gb = total_gb;
                    snap.disk_used_percent = used_pct;
                }
            }
            self.disk_refresh_tick = self.disk_refresh_tick.wrapping_add(1);
        }

        if (mask & MASK_BATTERY) != 0 {
            snap.battery = read_battery();
        }

        if let Some(up) = read_uptime_secs() {
            snap.uptime_secs = up;
        }

        let net_t0 = Instant::now();
        if (mask & MASK_NET) != 0 {
            if let Ok(raw) = fs::read_to_string("/proc/net/dev") {
                let (rx, tx) = parse_net_dev(&raw);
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
        } else {
            self.last_net = None;
        }
        let net_us = net_t0.elapsed().as_micros() as u64;

        if self.cpu_history.len() >= 60 {
            self.cpu_history.pop_front();
        }
        self.cpu_history.push_back(snap.cpu_percent);
        self.latest = snap;
        (sys_us, net_us)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_stat_cpu_line() {
        let sample = "cpu  100 20 30 400 50 5 5 10 0 0\ncpu0 50 10 15 200 25 2 2 5 0 0\n";
        let t = parse_proc_stat_cpu(sample).unwrap();
        assert_eq!(t.idle, 450);
        assert_eq!(t.total, 620);
    }

    #[test]
    fn parses_meminfo() {
        let sample = "MemTotal:       16777216 kB\nMemFree:         2097152 kB\nMemAvailable:    8388608 kB\n";
        let (used, total, pct) = parse_meminfo(sample).unwrap();
        assert!((total - 16.0).abs() < 0.01);
        assert!((used - 8.0).abs() < 0.01);
        assert!((pct - 50.0).abs() < 0.01);
    }

    #[test]
    fn parses_cpuinfo_and_uptime_and_nvidia_csv() {
        assert!(
            (parse_cpuinfo_mhz("processor : 0\ncpu MHz\t\t: 3600.0\ncpu MHz : 4000.0\n").unwrap()
                - 3800.0)
                .abs()
                < 0.01
        );
        assert_eq!(parse_uptime("12345.67 98765.43\n"), Some(12345));
        let nv = parse_nvidia_smi_csv("25, 1024, 52\n60, 2048, 61\n");
        assert_eq!(nv.percent, Some(60.0));
        assert_eq!(nv.vram_used_mb, Some(3072.0));
        assert_eq!(nv.temp_c, Some(61.0));
    }
}
