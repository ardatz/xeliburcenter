//! Pil tasarrufu: sistemin boşta güç tüketimini düşüren ayarlar ve prize/pile göre otomatik geçiş.
//!
//! Burası yalnızca sistem ayarlarını yapar (root gerekir) ve eski değerleri `Snapshot` olarak döndürür;
//! ne zaman açılıp kapanacağına servis karar verir. Yapılanlar:
//! - PCIe ASPM politikası → `powersupersave`
//! - Wi-Fi güç tasarrufu → açık
//! - PCI ve USB aygıtlarında otomatik uyku (USB'de klavye/fare gibi HID aygıtlar hariç)
//! - NVIDIA grafik saati ≤ 1000 MHz ve bellek saati 810 MHz (kart uyuyorsa dokunulmaz, uyandırılmaz)
//! - `power-profiles-daemon` → `power-saver`
//!
//! CPU sınırları ve klavye ışığı servis tarafında yönetilir.
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Kullanıcının seçtiği mod.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerSaveMode {
    /// Hiç uygulanmaz.
    #[default]
    Off,
    /// Her zaman uygulanır.
    On,
    /// Pildeyken uygulanır, prize takılınca kapanır.
    Auto,
}

impl std::str::FromStr for PowerSaveMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_lowercase().as_str() {
            "off" | "kapali" | "kapalı" => Ok(Self::Off),
            "on" | "acik" | "açık" => Ok(Self::On),
            "auto" | "otomatik" => Ok(Self::Auto),
            _ => Err(format!("geçersiz mod: {s} (off | on | auto)")),
        }
    }
}

/// Arayüze gösterilen durum.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PowerSaveStatus {
    pub mode: PowerSaveMode,
    /// Tasarruf ayarları şu an uygulanıyor mu.
    pub active: bool,
    /// Adaptör takılı mı (bilinmiyorsa `None`).
    pub ac: Option<bool>,
}

/// Seçilen mod ve prize bağlı olup olmamaya göre tasarruf uygulanmalı mı?
/// Adaptör durumu bilinmiyorsa `Auto` uygulamaz (masaüstü gibi pilsiz sistemde yanlışlıkla kısmamak için).
pub fn desired(mode: PowerSaveMode, ac: Option<bool>) -> bool {
    match mode {
        PowerSaveMode::Off => false,
        PowerSaveMode::On => true,
        PowerSaveMode::Auto => ac == Some(false),
    }
}

/// Adaptör (Mains) takılı mı?
pub fn ac_online() -> Option<bool> {
    ac_online_in(Path::new("/sys/class/power_supply"))
}

fn ac_online_in(dir: &Path) -> Option<bool> {
    let mut seen = None;
    for e in fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if fs::read_to_string(p.join("type")).map(|t| t.trim() == "Mains").unwrap_or(false) {
            let on = fs::read_to_string(p.join("online")).map(|v| v.trim() == "1").unwrap_or(false);
            seen = Some(seen.unwrap_or(false) || on);
        }
    }
    seen
}

/// Uygulamadan önceki değerler; geri yüklemek için.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    aspm: Option<String>,
    wifi: Vec<(String, bool)>,
    pm: Vec<(PathBuf, String)>,
    ppd: Option<String>,
    /// NVIDIA saat kilitleri bizim tarafımızdan konuldu mu.
    pub gpu_locked: bool,
}

const GPU_MAX_CLOCK_MHZ: u32 = 1000;
const GPU_MEM_CLOCK_MHZ: u32 = 810;

fn run(cmd: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(cmd).args(args).output().map_err(|e| format!("{cmd}: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let msg = if err.trim().is_empty() { String::from_utf8_lossy(&out.stdout).to_string() } else { err.to_string() };
        return Err(format!("{cmd} {}: {}", args.join(" "), msg.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// `[default] performance powersave` → `default`.
pub(crate) fn parse_bracketed(s: &str) -> Option<String> {
    let a = s.find('[')?;
    let b = s[a..].find(']')? + a;
    Some(s[a + 1..b].to_string())
}

/// `iw dev` çıktısından arayüz adları.
pub(crate) fn parse_iw_interfaces(s: &str) -> Vec<String> {
    s.lines().filter_map(|l| l.trim().strip_prefix("Interface ")).map(|n| n.trim().to_string()).collect()
}

/// `Power save: on` → `Some(true)`.
pub(crate) fn parse_iw_power_save(s: &str) -> Option<bool> {
    let v = s.lines().find_map(|l| l.trim().strip_prefix("Power save:"))?.trim();
    match v { "on" => Some(true), "off" => Some(false), _ => None }
}

/// USB aygıtında HID (klavye, fare...) arayüzü var mı? Bunlarda otomatik uyku ilk tuşta gecikme yapar.
fn usb_has_hid(dev: &Path) -> bool {
    let Ok(rd) = fs::read_dir(dev) else { return false };
    rd.flatten().any(|e| {
        e.file_name().to_string_lossy().contains(':')
            && fs::read_to_string(e.path().join("bInterfaceClass")).map(|c| c.trim() == "03").unwrap_or(false)
    })
}

/// `power/control` = "on" olan PCI ve USB aygıtlarını "auto" yapar; önceki değerleri döndürür.
pub(crate) fn runtime_pm_auto(sys: &Path) -> Vec<(PathBuf, String)> {
    let mut changed = Vec::new();
    for bus in ["pci", "usb"] {
        let Ok(rd) = fs::read_dir(sys.join("bus").join(bus).join("devices")) else { continue };
        for e in rd.flatten() {
            let dev = e.path();
            // USB arayüzleri ("1-2:1.0") değil, aygıtın kendisi; HID aygıtları atlanır.
            if bus == "usb" && (e.file_name().to_string_lossy().contains(':') || usb_has_hid(&dev)) { continue; }
            let ctl = dev.join("power/control");
            let Ok(cur) = fs::read_to_string(&ctl) else { continue };
            if cur.trim() != "on" { continue; }
            if fs::write(&ctl, "auto").is_ok() { changed.push((ctl, "on".to_string())); }
        }
    }
    changed
}

fn gpu_awake() -> bool {
    matches!(crate::live::nvidia_runtime_status().as_deref(), Some(s) if s != "suspended")
}

/// NVIDIA saat sınırlarını koyar. Kart uyuyorsa uyandırmamak için dokunmaz (`false` döner).
pub fn lock_gpu_clocks() -> Result<bool, String> {
    if !gpu_awake() { return Ok(false); }
    run("nvidia-smi", &["-lgc", &format!("210,{GPU_MAX_CLOCK_MHZ}")])?;
    run("nvidia-smi", &["-lmc", &GPU_MEM_CLOCK_MHZ.to_string()])?;
    Ok(true)
}

/// Tasarruf ayarlarını uygular. Tek tek başarısız olabilen adımlar uyarı olarak döner; hiçbiri diğerlerini durdurmaz.
pub fn engage() -> (Snapshot, Vec<String>) {
    let mut snap = Snapshot::default();
    let mut warn = Vec::new();

    // PCIe ASPM
    let aspm = "/sys/module/pcie_aspm/parameters/policy";
    if let Some(cur) = fs::read_to_string(aspm).ok().and_then(|s| parse_bracketed(&s)) {
        if cur != "powersupersave" {
            match fs::write(aspm, "powersupersave") {
                Ok(()) => snap.aspm = Some(cur),
                Err(e) => warn.push(format!("PCIe ASPM: {e}")),
            }
        }
    }

    // Wi-Fi
    if let Ok(out) = run("iw", &["dev"]) {
        for ifc in parse_iw_interfaces(&out) {
            let cur = run("iw", &["dev", &ifc, "get", "power_save"]).ok().and_then(|s| parse_iw_power_save(&s));
            if cur == Some(false) {
                match run("iw", &["dev", &ifc, "set", "power_save", "on"]) {
                    Ok(_) => snap.wifi.push((ifc, false)),
                    Err(e) => warn.push(format!("Wi-Fi: {e}")),
                }
            }
        }
    }

    snap.pm = runtime_pm_auto(Path::new("/sys"));

    // power-profiles-daemon
    if let Ok(cur) = run("powerprofilesctl", &["get"]) {
        let cur = cur.trim().to_string();
        if cur != "power-saver" {
            match run("powerprofilesctl", &["set", "power-saver"]) {
                Ok(_) => snap.ppd = Some(cur),
                Err(e) => warn.push(format!("güç profili: {e}")),
            }
        }
    }

    match lock_gpu_clocks() {
        Ok(locked) => snap.gpu_locked = locked,
        Err(e) => warn.push(format!("ekran kartı saatleri: {e}")),
    }
    (snap, warn)
}

/// Kullanıcı dışarıdan değiştirmiş olabilir; yalnızca bizim değiştirdiklerimizi geri alır.
pub fn restore(snap: &Snapshot) -> Vec<String> {
    let mut warn = Vec::new();
    if let Some(v) = &snap.aspm {
        if let Err(e) = fs::write("/sys/module/pcie_aspm/parameters/policy", v) { warn.push(format!("PCIe ASPM: {e}")); }
    }
    for (ifc, was_on) in &snap.wifi {
        let v = if *was_on { "on" } else { "off" };
        if let Err(e) = run("iw", &["dev", ifc, "set", "power_save", v]) { warn.push(format!("Wi-Fi: {e}")); }
    }
    for (path, prev) in &snap.pm {
        if path.exists() { let _ = fs::write(path, prev); }
    }
    if let Some(p) = &snap.ppd {
        if let Err(e) = run("powerprofilesctl", &["set", p]) { warn.push(format!("güç profili: {e}")); }
    }
    if snap.gpu_locked && gpu_awake() {
        if let Err(e) = run("nvidia-smi", &["-rgc"]) { warn.push(format!("ekran kartı saatleri: {e}")); }
        if let Err(e) = run("nvidia-smi", &["-rmc"]) { warn.push(format!("ekran kartı saatleri: {e}")); }
    }
    warn
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn tmp() -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!("xbc-ps-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn put(p: &Path, v: &str) { fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(p, v).unwrap(); }

    #[test]
    fn auto_follows_adapter_and_unknown_does_not_save() {
        assert!(!desired(PowerSaveMode::Off, Some(false)));
        assert!(desired(PowerSaveMode::On, Some(true)));
        assert!(desired(PowerSaveMode::Auto, Some(false)));
        assert!(!desired(PowerSaveMode::Auto, Some(true)));
        assert!(!desired(PowerSaveMode::Auto, None));
    }

    #[test]
    fn mode_parses_and_serializes() {
        assert_eq!("auto".parse::<PowerSaveMode>().unwrap(), PowerSaveMode::Auto);
        assert_eq!("Açık".parse::<PowerSaveMode>().unwrap(), PowerSaveMode::On);
        assert!("x".parse::<PowerSaveMode>().is_err());
        assert_eq!(serde_json::to_string(&PowerSaveMode::Auto).unwrap(), "\"auto\"");
    }

    #[test]
    fn parses_real_command_output() {
        assert_eq!(parse_bracketed("[default] performance powersave powersupersave\n").as_deref(), Some("default"));
        assert_eq!(parse_bracketed("default performance powersave [powersupersave]").as_deref(), Some("powersupersave"));
        assert_eq!(parse_iw_interfaces("phy#0\n\tInterface wlan0\n\t\tifindex 3\n"), vec!["wlan0"]);
        assert_eq!(parse_iw_power_save("Power save: off\n"), Some(false));
        assert_eq!(parse_iw_power_save("Power save: on"), Some(true));
        assert_eq!(parse_iw_power_save("garbage"), None);
    }

    #[test]
    fn adapter_detection() {
        let d = tmp();
        put(&d.join("ADP1/type"), "Mains\n");
        put(&d.join("ADP1/online"), "0\n");
        put(&d.join("BAT0/type"), "Battery\n");
        assert_eq!(ac_online_in(&d), Some(false));
        put(&d.join("ADP1/online"), "1\n");
        assert_eq!(ac_online_in(&d), Some(true));
        let none = tmp();
        put(&none.join("BAT0/type"), "Battery\n");
        assert_eq!(ac_online_in(&none), None);
    }

    #[test]
    fn runtime_pm_skips_hid_and_already_auto_and_is_restorable() {
        let s = tmp();
        put(&s.join("bus/pci/devices/0000:02:00.0/power/control"), "on");
        put(&s.join("bus/pci/devices/0000:01:00.0/power/control"), "auto");
        put(&s.join("bus/usb/devices/1-1/power/control"), "on"); // depolama gibi, HID yok
        put(&s.join("bus/usb/devices/1-1/1-1:1.0/bInterfaceClass"), "08");
        put(&s.join("bus/usb/devices/1-2/power/control"), "on"); // klavye
        put(&s.join("bus/usb/devices/1-2/1-2:1.0/bInterfaceClass"), "03");
        put(&s.join("bus/usb/devices/1-1:1.0/power/control"), "on"); // arayüz girdisi atlanır

        let changed = runtime_pm_auto(&s);
        let read = |p: &str| fs::read_to_string(s.join(p)).unwrap();
        assert_eq!(read("bus/pci/devices/0000:02:00.0/power/control"), "auto");
        assert_eq!(read("bus/usb/devices/1-1/power/control"), "auto");
        assert_eq!(read("bus/usb/devices/1-2/power/control"), "on", "HID aygıtına dokunulmamalı");
        assert_eq!(read("bus/usb/devices/1-1:1.0/power/control"), "on");
        assert_eq!(changed.len(), 2, "yalnızca 'on' olanlar değişir: {changed:?}");
        for (p, prev) in &changed { fs::write(p, prev).unwrap(); }
        assert_eq!(read("bus/pci/devices/0000:02:00.0/power/control"), "on");
    }
}
