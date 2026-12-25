//! Canlı ölçümler (saniyelik yoklama için): çekirdek başına frekans/kullanım ve GPU motorları.
//! Hepsi salt okunurdur, root gerekmez.
use serde::Serialize;
use std::fs;
use std::process::Command;
use std::sync::Mutex;

#[derive(Debug, Serialize, Default, Clone, PartialEq)]
pub struct Core {
    pub id: u32,
    /// Hibrit işlemcilerde "P" (performans) ya da "E" (verimlilik); değilse boş.
    pub kind: String,
    pub freq_mhz: Option<u32>,
    pub usage: Option<f32>,
}

#[derive(Debug, Serialize, Default)]
pub struct CpuLive {
    pub usage: Option<f32>,
    pub freq_mhz: Option<u32>,
    pub max_mhz: Option<u32>,
    pub cores: Vec<Core>,
}

#[derive(Debug, Serialize, Default, PartialEq)]
pub struct GpuLive {
    /// "active" | "suspended" (uykuda, sorgulanmadı)
    pub state: String,
    pub name: String,
    pub temp_c: Option<f32>,
    /// 3D / grafik motoru
    pub util_gpu: Option<u32>,
    /// Bellek denetleyicisi
    pub util_mem: Option<u32>,
    pub util_enc: Option<u32>,
    pub util_dec: Option<u32>,
    pub mem_used_mib: Option<u32>,
    pub mem_total_mib: Option<u32>,
    pub power_w: Option<f32>,
    pub power_limit_w: Option<f32>,
    pub clock_gr_mhz: Option<u32>,
    pub clock_mem_mhz: Option<u32>,
    pub clock_max_gr_mhz: Option<u32>,
    pub pstate: Option<String>,
    pub fan_percent: Option<u32>,
}

#[derive(Debug, Serialize, Default)]
pub struct Live {
    pub cpu: CpuLive,
    pub gpu: Option<GpuLive>,
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    pub battery: Option<crate::battery::Battery>,
}

// ---- CPU ------------------------------------------------------------------------------------

/// (cpu numarası; toplam satırı için None, boşta, toplam)
type Times = Vec<(Option<u32>, u64, u64)>;

pub fn parse_stat(s: &str) -> Times {
    s.lines()
        .filter(|l| l.starts_with("cpu"))
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let name = it.next()?;
            let id = if name == "cpu" { None } else { Some(name[3..].parse().ok()?) };
            // user nice system idle iowait irq softirq steal (guest zaten user içinde sayılır)
            let v: Vec<u64> = it.take(8).filter_map(|x| x.parse().ok()).collect();
            if v.len() < 5 { return None; }
            Some((id, v[3] + v[4], v.iter().sum()))
        })
        .collect()
}

/// İki ölçüm arasındaki kullanım yüzdesi.
fn usage(prev: (u64, u64), cur: (u64, u64)) -> Option<f32> {
    let dt = cur.1.checked_sub(prev.1)?;
    if dt == 0 { return None; }
    let di = cur.0.saturating_sub(prev.0).min(dt);
    Some((dt - di) as f32 * 100.0 / dt as f32)
}

static PREV: Mutex<Option<Times>> = Mutex::new(None);

fn read_stat() -> Times { parse_stat(&fs::read_to_string("/proc/stat").unwrap_or_default()) }

fn sysfs_u32(path: String) -> Option<u32> { fs::read_to_string(path).ok()?.trim().parse().ok() }

#[cfg(windows)]
pub fn cpu() -> CpuLive { crate::win::cpu_live() }

#[cfg(not(windows))]
pub fn cpu() -> CpuLive {
    let cur = read_stat();
    let prev = {
        let mut g = PREV.lock().unwrap();
        // İlk çağrıda kısa bir ara ile ikinci ölçümü al; sonrakilerde bir önceki çağrı kullanılır.
        let p = match g.take() {
            Some(p) => p,
            None => {
                let first = cur.clone();
                drop(g);
                std::thread::sleep(std::time::Duration::from_millis(150));
                let second = read_stat();
                *PREV.lock().unwrap() = Some(second.clone());
                return build_cpu(&first, &second);
            }
        };
        *g = Some(cur.clone());
        p
    };
    build_cpu(&prev, &cur)
}

fn build_cpu(prev: &Times, cur: &Times) -> CpuLive {
    let find = |t: &Times, id: Option<u32>| t.iter().find(|x| x.0 == id).map(|x| (x.1, x.2));
    let total = match (find(prev, None), find(cur, None)) { (Some(p), Some(c)) => usage(p, c), _ => None };
    let mut cores: Vec<Core> = cur.iter().filter_map(|(id, ..)| *id).map(|id| {
        let u = match (find(prev, Some(id)), find(cur, Some(id))) { (Some(p), Some(c)) => usage(p, c), _ => None };
        // scaling_cur_freq kHz; hepsi okunabilir (root gerekmez)
        let f = sysfs_u32(format!("/sys/devices/system/cpu/cpu{id}/cpufreq/scaling_cur_freq")).map(|k| k / 1000);
        Core { id, kind: String::new(), freq_mhz: f, usage: u }
    }).collect();
    cores.sort_by_key(|c| c.id);

    // Hibrit mi? Çekirdeklerin en yüksek frekansları farklıysa en yükseği "P", kalanı "E".
    let maxes: Vec<Option<u32>> = cores.iter()
        .map(|c| sysfs_u32(format!("/sys/devices/system/cpu/cpu{}/cpufreq/cpuinfo_max_freq", c.id)).map(|k| k / 1000)).collect();
    let top = maxes.iter().flatten().max().copied();
    let low = maxes.iter().flatten().min().copied();
    if top != low {
        for (c, m) in cores.iter_mut().zip(&maxes) {
            c.kind = if *m == top { "P" } else { "E" }.into();
        }
    }
    let freqs: Vec<u32> = cores.iter().filter_map(|c| c.freq_mhz).collect();
    let freq = if freqs.is_empty() { None } else { Some(freqs.iter().sum::<u32>() / freqs.len() as u32) };
    CpuLive { usage: total, freq_mhz: freq, max_mhz: top, cores }
}

// ---- GPU ------------------------------------------------------------------------------------

const GPU_QUERY: &str = "name,temperature.gpu,utilization.gpu,utilization.memory,utilization.encoder,utilization.decoder,\
memory.used,memory.total,power.draw,power.limit,clocks.gr,clocks.mem,clocks.max.gr,pstate,fan.speed";

/// "[N/A]" gibi değerler None olur.
fn num<T: std::str::FromStr>(s: &str) -> Option<T> { s.trim().parse().ok() }

pub fn parse_gpu_csv(line: &str) -> Option<GpuLive> {
    let f: Vec<&str> = line.split(',').map(str::trim).collect();
    if f.len() < 15 { return None; }
    Some(GpuLive {
        state: "active".into(),
        name: f[0].replace("NVIDIA ", "").replace("GeForce ", "").replace(" Laptop GPU", ""),
        temp_c: num(f[1]), util_gpu: num(f[2]), util_mem: num(f[3]), util_enc: num(f[4]), util_dec: num(f[5]),
        mem_used_mib: num(f[6]), mem_total_mib: num(f[7]), power_w: num(f[8]), power_limit_w: num(f[9]),
        clock_gr_mhz: num(f[10]), clock_mem_mhz: num(f[11]), clock_max_gr_mhz: num(f[12]),
        pstate: Some(f[13].to_string()).filter(|p| p.starts_with('P')), fan_percent: num(f[14]),
    })
}

#[cfg(windows)]
pub(crate) fn nvidia_runtime_status() -> Option<String> { crate::win::nvidia_state() }

/// NVIDIA ekran kartının (PCI sınıfı 0x03) çalışma zamanı güç durumu; yoksa None.
#[cfg(not(windows))]
pub(crate) fn nvidia_runtime_status() -> Option<String> {
    for e in fs::read_dir("/sys/bus/pci/devices").ok()?.flatten() {
        let p = e.path();
        let rd = |n: &str| fs::read_to_string(p.join(n)).unwrap_or_default();
        if rd("vendor").trim() == "0x10de" && rd("class").trim().starts_with("0x03") {
            return Some(rd("power/runtime_status").trim().to_string());
        }
    }
    None
}

pub fn gpu() -> Option<GpuLive> {
    let status = nvidia_runtime_status()?;
    // Uyuyan kartı nvidia-smi ile uyandırmayız.
    if status == "suspended" {
        return Some(GpuLive { state: "suspended".into(), ..Default::default() });
    }
    let mut cmd = Command::new("nvidia-smi");
    cmd.args([&format!("--query-gpu={GPU_QUERY}"), "--format=csv,noheader,nounits"]);
    #[cfg(windows)]
    crate::win::hidden(&mut cmd);
    let out = cmd.output().ok()?;
    if !out.status.success() { return None; }
    parse_gpu_csv(String::from_utf8_lossy(&out.stdout).lines().next()?)
}

pub fn collect() -> Live {
    let (ru, rt) = crate::info::ram();
    Live { cpu: cpu(), gpu: gpu(), ram_used_gb: ru, ram_total_gb: rt, battery: crate::battery::read() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_parsing_and_usage() {
        let a = parse_stat("cpu  100 0 100 700 100 0 0 0 0 0\ncpu0 50 0 50 350 50 0 0 0 0 0\nintr 1 2 3\n");
        let b = parse_stat("cpu  200 0 200 750 100 0 0 0 0 0\ncpu0 100 0 100 375 50 0 0 0 0 0\n");
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].0, None);
        assert_eq!(a[1].0, Some(0));
        // toplam: Δtoplam = 1250-1000 = 250, Δboşta = 850-800 = 50 → %80
        let u = usage((a[0].1, a[0].2), (b[0].1, b[0].2)).unwrap();
        assert!((u - 80.0).abs() < 0.01, "{u}");
    }

    #[test]
    fn usage_edge_cases() {
        assert_eq!(usage((10, 100), (10, 100)), None); // süre geçmedi
        assert_eq!(usage((10, 100), (5, 90)), None); // sayaç geri gitti
        assert_eq!(usage((0, 0), (100, 100)), Some(0.0)); // tamamen boşta
    }

    #[test]
    fn gpu_line_from_real_hardware() {
        let g = parse_gpu_csv("NVIDIA GeForce RTX 4060 Laptop GPU, 59.30, 5, 2, 0, 0, 930, 8188, 14.42, [N/A], 630, 6001, 3105, P0, [N/A]").unwrap();
        assert_eq!(g.name, "RTX 4060");
        assert_eq!((g.util_gpu, g.util_mem, g.util_enc, g.util_dec), (Some(5), Some(2), Some(0), Some(0)));
        assert_eq!((g.mem_used_mib, g.mem_total_mib), (Some(930), Some(8188)));
        assert_eq!(g.power_w, Some(14.42));
        assert_eq!(g.power_limit_w, None); // [N/A]
        assert_eq!(g.clock_gr_mhz, Some(630));
        assert_eq!(g.pstate.as_deref(), Some("P0"));
        assert_eq!(g.fan_percent, None);
    }

    #[test]
    fn short_gpu_line_is_rejected() {
        assert!(parse_gpu_csv("RTX, 50").is_none());
    }
}
