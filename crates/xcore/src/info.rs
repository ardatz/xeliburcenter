//! Donanım bilgileri: DMI, CPU, RAM, disk, GPU (nvidia-smi).
use serde::Serialize;
use std::fs;
use std::process::Command;

#[derive(Debug, Serialize, Default)]
pub struct Gpu {
    pub name: String,
    pub temp_c: Option<f32>,
    pub usage_percent: Option<u32>,
    pub fan_percent: Option<u32>,
}

#[derive(Debug, Serialize, Default)]
pub struct SystemInfo {
    pub vendor: String,
    pub model: String,
    pub board: String,
    pub is_casper_excalibur: bool,
    pub cpu_name: String,
    pub cpu_temp_c: Option<f32>,
    pub cpu_usage_percent: Option<u32>,
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    pub disk_used_gb: f64,
    pub disk_total_gb: f64,
    pub gpu: Option<Gpu>,
}

fn dmi(name: &str) -> String {
    fs::read_to_string(format!("/sys/class/dmi/id/{name}")).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn cpu_name() -> String {
    fs::read_to_string("/proc/cpuinfo").ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("model name")).map(|l| l.split(':').nth(1).unwrap_or("").trim().to_string()))
        .unwrap_or_default()
}

/// `coretemp` (Intel) ya da `k10temp` (AMD) hwmon'undan paket sıcaklığı.
pub fn cpu_temp() -> Option<f32> {
    for entry in fs::read_dir("/sys/class/hwmon").ok()?.flatten() {
        let p = entry.path();
        let name = fs::read_to_string(p.join("name")).unwrap_or_default();
        if matches!(name.trim(), "coretemp" | "k10temp") {
            let v: f32 = fs::read_to_string(p.join("temp1_input")).ok()?.trim().parse().ok()?;
            return Some(v / 1000.0);
        }
    }
    None
}

fn cpu_times() -> Option<(u64, u64)> {
    let s = fs::read_to_string("/proc/stat").ok()?;
    let v: Vec<u64> = s.lines().next()?.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
    if v.len() < 5 { return None; }
    Some((v[3] + v[4], v.iter().sum()))
}

/// 200 ms arayla ölçülen CPU kullanımı.
pub fn cpu_usage() -> Option<u32> {
    let (i1, t1) = cpu_times()?;
    std::thread::sleep(std::time::Duration::from_millis(200));
    let (i2, t2) = cpu_times()?;
    let dt = t2.checked_sub(t1)?;
    if dt == 0 { return None; }
    let idle = i2.saturating_sub(i1).min(dt);
    Some((((dt - idle) * 100) / dt) as u32)
}

#[cfg(windows)]
pub fn ram() -> (f64, f64) { crate::win::ram() }

#[cfg(not(windows))]
pub fn ram() -> (f64, f64) {
    let s = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let get = |k: &str| s.lines().find(|l| l.starts_with(k))
        .and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    let total = get("MemTotal:") / 1048576.0;
    let avail = get("MemAvailable:") / 1048576.0;
    (total - avail, total)
}

#[cfg(unix)]
fn disk(path: &str) -> (f64, f64) {
    let c = std::ffi::CString::new(path).unwrap();
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 { return (0.0, 0.0); }
    let gb = 1024f64 * 1024.0 * 1024.0;
    let total = st.f_blocks as f64 * st.f_frsize as f64 / gb;
    let free = st.f_bfree as f64 * st.f_frsize as f64 / gb;
    (total - free, total)
}

pub fn gpu() -> Option<Gpu> {
    // Uyuyan NVIDIA kartı nvidia-smi ile uyandırılmaz.
    if crate::live::nvidia_runtime_status().as_deref() == Some("suspended") { return None; }
    let mut cmd = Command::new("nvidia-smi");
    cmd.args(["--query-gpu=name,temperature.gpu,utilization.gpu,fan.speed", "--format=csv,noheader,nounits"]);
    #[cfg(windows)]
    crate::win::hidden(&mut cmd);
    let out = cmd.output().ok()?;
    if !out.status.success() { return None; }
    let line = String::from_utf8_lossy(&out.stdout);
    let f: Vec<&str> = line.lines().next()?.split(',').map(|s| s.trim()).collect();
    if f.len() < 4 { return None; }
    Some(Gpu {
        name: f[0].replace("NVIDIA ", "").replace("GeForce ", "").replace(" Laptop GPU", ""),
        temp_c: f[1].parse().ok(),
        usage_percent: f[2].parse().ok(),
        fan_percent: f[3].parse().ok(), // "[N/A]" ise None
    })
}

pub fn collect() -> SystemInfo {
    #[cfg(not(windows))]
    let (vendor, model, board, cpu_name, cpu_temp, cpu_usage, (du, dt)) =
        (dmi("sys_vendor"), dmi("product_name"), dmi("board_name"), cpu_name(), cpu_temp(), cpu_usage(), disk("/"));
    // Windows: CPU sıcaklığı yönetici hakkı ister; arayüz onu servisten (EC) alır.
    #[cfg(windows)]
    let ((vendor, model, board), cpu_name, cpu_temp, cpu_usage, (du, dt)) = (
        crate::win::dmi(), crate::win::cpu_name(), None,
        crate::win::cpu_live().usage.map(|u| u.round() as u32), crate::win::disk(),
    );
    let is_exc = vendor.to_lowercase().contains("casper") || model.to_lowercase().contains("excalibur");
    let (ru, rt) = ram();
    SystemInfo {
        vendor, model, board, is_casper_excalibur: is_exc,
        cpu_name, cpu_temp_c: cpu_temp, cpu_usage_percent: cpu_usage,
        ram_used_gb: ru, ram_total_gb: rt, disk_used_gb: du, disk_total_gb: dt,
        gpu: gpu(),
    }
}
