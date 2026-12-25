//! CPU güç ayarları: Intel RAPL (PL1/PL2), EPP ve turbo. Yazma için root gerekir.
//!
//! Güvenlik: hiçbir zaman firmware'in başlangıç değerlerini aşmayız. Başlangıç değerleri ilk yazmadan
//! önce bir dosyaya kaydedilir; `restore` bunlara döner.
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const RAPL_MSR: &str = "/sys/class/powercap/intel-rapl:0";
pub const RAPL_MMIO: &str = "/sys/class/powercap/intel-rapl-mmio:0";
const CPU_DIR: &str = "/sys/devices/system/cpu";
pub const DEFAULTS_FILE: &str = "/var/lib/xeliburcenter/cpu_defaults.json";

/// PL1'in alt sınırı: bunun altına inmek sistemi kullanılamaz kılabilir.
pub const MIN_PL1_W: u32 = 15;
/// Firmware başlangıç değerlerinin üstüne çıkmak için açıkça onay verilse bile geçilemeyen mutlak tavanlar.
pub const ABS_MAX_PL1_W: u32 = 115;
pub const ABS_MAX_PL2_W: u32 = 140;

/// Varsayılan olarak aşılamayan üst sınır: firmware başlangıç değerleri.
/// `allow_above_default` açıkça verilirse mutlak tavanlara kadar çıkılabilir.
pub fn ceiling(defaults: Limits, allow_above_default: bool) -> Limits {
    if allow_above_default {
        Limits { pl1_w: defaults.pl1_w.max(ABS_MAX_PL1_W), pl2_w: defaults.pl2_w.max(ABS_MAX_PL2_W) }
    } else {
        defaults
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub pl1_w: u32,
    pub pl2_w: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CpuStatus {
    pub limits: Option<Limits>,
    /// PL1'in donanım tavanı (Windows: BIOS'un MCHBAR/MMIO kopyası; üstü etkisiz). Bilinmiyorsa None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pl1_ceiling_w: Option<u32>,
    /// Firmware'in başlangıç limitleri (aşılamaz üst sınır); henüz kaydedilmediyse None.
    #[serde(default)]
    pub default_limits: Option<Limits>,
    /// Donanımın bildirdiği TDP (PL1 "max_power"), varsa.
    pub tdp_w: Option<u32>,
    pub epp: Option<String>,
    pub epp_available: Vec<String>,
    pub governor: Option<String>,
    pub turbo: Option<bool>,
    /// power-profiles-daemon aktif profili (EPP'yi o da yönetebilir).
    pub ppd_profile: Option<String>,
    /// İşlemci paketinin anlık gücü (W): RAPL enerji sayacından servis hesaplar. Eski servislerde yoktur.
    #[serde(default)]
    pub power_w: Option<f32>,
}

#[derive(Debug)]
pub enum CpuError {
    Io(String),
    Invalid(String),
    NotHeld(String),
}
impl std::fmt::Display for CpuError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(s) | Self::Invalid(s) | Self::NotHeld(s) => write!(f, "{s}"),
        }
    }
}
impl std::error::Error for CpuError {}

fn rd(p: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}
fn rd_u64(p: impl AsRef<Path>) -> Option<u64> { rd(p)?.parse().ok() }
fn wr(p: impl AsRef<Path>, v: &str) -> Result<(), CpuError> {
    fs::write(p.as_ref(), v).map_err(|e| CpuError::Io(format!("{}: {e}", p.as_ref().display())))
}

fn rapl_dir() -> Option<&'static str> {
    [RAPL_MSR, RAPL_MMIO].into_iter().find(|d| Path::new(d).join("constraint_0_power_limit_uw").exists())
}

pub fn read_limits() -> Option<Limits> {
    let d = rapl_dir()?;
    let w = |c: u8| rd_u64(format!("{d}/constraint_{c}_power_limit_uw")).map(|u| (u / 1_000_000) as u32);
    Some(Limits { pl1_w: w(0)?, pl2_w: w(1)? })
}

pub fn read_status() -> CpuStatus {
    let c0 = format!("{CPU_DIR}/cpu0/cpufreq");
    let tdp = rapl_dir()
        .and_then(|d| rd_u64(format!("{d}/constraint_0_max_power_uw")))
        .map(|u| (u / 1_000_000) as u32)
        .filter(|w| *w > 0);
    CpuStatus {
        pl1_ceiling_w: None,
        limits: read_limits(),
        default_limits: rd(DEFAULTS_FILE).and_then(|s| serde_json::from_str::<Defaults>(&s).ok()).map(|d| d.limits),
        tdp_w: tdp,
        epp: rd(format!("{c0}/energy_performance_preference")),
        epp_available: rd(format!("{c0}/energy_performance_available_preferences"))
            .map(|s| s.split_whitespace().map(String::from).collect())
            .unwrap_or_default(),
        governor: rd(format!("{c0}/scaling_governor")),
        turbo: rd(format!("{CPU_DIR}/intel_pstate/no_turbo")).map(|v| v == "0"),
        ppd_profile: Command::new("powerprofilesctl").arg("get").output().ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()),
        power_w: None,
    }
}

/// RAPL paket enerji sayacından (root gerekir) iki okuma arasındaki ortalama gücü hesaplar.
#[derive(Default)]
pub struct PowerMeter {
    last: Option<(std::time::Instant, u64)>,
    watts: Option<f32>,
}

/// En az bu kadar sürede bir yeni değer hesaplanır; daha sık çağrılırsa son değer döner.
const METER_MIN_SECS: f64 = 0.4;

impl PowerMeter {
    pub fn sample(&mut self) -> Option<f32> {
        let d = rapl_dir()?;
        let Some(e) = rd_u64(format!("{d}/energy_uj")) else { self.watts = None; return None };
        let now = std::time::Instant::now();
        match self.last {
            Some((t, e0)) => {
                let dt = now.duration_since(t).as_secs_f64();
                if dt >= METER_MIN_SECS {
                    let range = rd_u64(format!("{d}/max_energy_range_uj")).unwrap_or(0);
                    self.watts = Self::watts(e0, e, range, dt);
                    self.last = Some((now, e));
                }
            }
            None => self.last = Some((now, e)),
        }
        self.watts
    }

    /// Sayaç taşmasını (wrap-around) hesaba katar; saçma değerleri (>400 W) atar.
    pub fn watts(e0: u64, e1: u64, range: u64, dt: f64) -> Option<f32> {
        let delta = if e1 >= e0 { e1 - e0 } else if range > e0 { range - e0 + e1 } else { return None };
        let w = delta as f64 / 1e6 / dt;
        (0.0..400.0).contains(&w).then_some(w as f32)
    }
}

/// Yeni limitlerin geçerli olup olmadığını denetler. `defaults`: firmware'in başlangıç değerleri (üst sınır).
pub fn validate(new: Limits, defaults: Limits) -> Result<(), CpuError> {
    if new.pl1_w < MIN_PL1_W {
        return Err(CpuError::Invalid(format!("PL1 en az {MIN_PL1_W} W olmalı")));
    }
    if new.pl2_w < new.pl1_w {
        return Err(CpuError::Invalid("PL2, PL1'den küçük olamaz".into()));
    }
    if new.pl1_w > defaults.pl1_w || new.pl2_w > defaults.pl2_w {
        return Err(CpuError::Invalid(format!(
            "izin verilen üst sınır aşıldı (PL1 ≤ {} W, PL2 ≤ {} W)", defaults.pl1_w, defaults.pl2_w)));
    }
    Ok(())
}

/// Sistemin ilk durumu: geri dönülecek değerler. Eski kayıtlarda EPP/turbo olmayabilir (o zaman dokunulmaz).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Defaults {
    #[serde(flatten)]
    pub limits: Limits,
    #[serde(default)]
    pub epp: Option<String>,
    #[serde(default)]
    pub turbo: Option<bool>,
}

/// Başlangıç değerlerini döndürür; dosya yoksa mevcut değerleri kaydeder (ilk yazmadan önce çağrılmalı).
pub fn ensure_defaults(path: &Path) -> Result<Defaults, CpuError> {
    if let Some(d) = rd(path).and_then(|s| serde_json::from_str::<Defaults>(&s).ok()) {
        return Ok(d);
    }
    let cur = read_limits().ok_or_else(|| CpuError::Io("RAPL arayüzü bulunamadı".into()))?;
    if cur.pl1_w < MIN_PL1_W {
        return Err(CpuError::Invalid(format!("mevcut PL1 ({} W) olağan dışı; başlangıç değeri olarak kaydedilmedi", cur.pl1_w)));
    }
    let st = read_status();
    let d = Defaults { limits: cur, epp: st.epp, turbo: st.turbo };
    if let Some(dir) = path.parent() { fs::create_dir_all(dir).map_err(|e| CpuError::Io(e.to_string()))?; }
    fs::write(path, serde_json::to_string_pretty(&d).unwrap()).map_err(|e| CpuError::Io(e.to_string()))?;
    Ok(d)
}

fn write_limit_files(dir: &str, l: Limits, raise_pl2_first: bool) -> Result<(), CpuError> {
    let p1 = || wr(format!("{dir}/constraint_0_power_limit_uw"), &(l.pl1_w as u64 * 1_000_000).to_string());
    let p2 = || wr(format!("{dir}/constraint_1_power_limit_uw"), &(l.pl2_w as u64 * 1_000_000).to_string());
    if raise_pl2_first { p2()?; p1() } else { p1()?; p2() }
}

/// PL1/PL2'yi yazar ve geri okuyarak doğrular. Dönen değer: geri okunan gerçek limitler.
pub fn set_limits(new: Limits, defaults: Limits) -> Result<Limits, CpuError> {
    validate(new, defaults)?;
    let cur = read_limits().ok_or_else(|| CpuError::Io("RAPL arayüzü bulunamadı".into()))?;
    let raise_pl2_first = new.pl2_w >= cur.pl2_w;
    let mut wrote = false;
    let mut last_err = None;
    for dir in [RAPL_MSR, RAPL_MMIO] {
        if !Path::new(dir).exists() { continue; }
        match write_limit_files(dir, new, raise_pl2_first) {
            Ok(()) => wrote = true,
            Err(e) => last_err = Some(e),
        }
    }
    if !wrote {
        return Err(last_err.unwrap_or_else(|| CpuError::Io("RAPL arayüzü bulunamadı".into())));
    }
    let back = read_limits().ok_or_else(|| CpuError::Io("geri okunamadı".into()))?;
    if back != new {
        return Err(CpuError::NotHeld(format!(
            "yazıldı ama geri okuma farklı: istenen {}/{} W, okunan {}/{} W (firmware kilitli olabilir)",
            new.pl1_w, new.pl2_w, back.pl1_w, back.pl2_w)));
    }
    Ok(back)
}

pub fn set_epp(pref: &str) -> Result<(), CpuError> {
    let st = read_status();
    if !st.epp_available.iter().any(|p| p == pref) {
        return Err(CpuError::Invalid(format!("geçersiz EPP: {pref} (seçenekler: {})", st.epp_available.join(", "))));
    }
    let mut n = 0;
    for e in fs::read_dir(CPU_DIR).map_err(|e| CpuError::Io(e.to_string()))?.flatten() {
        let p = e.path().join("cpufreq/energy_performance_preference");
        if p.exists() { wr(&p, pref)?; n += 1; }
    }
    if n == 0 { return Err(CpuError::Io("EPP arayüzü bulunamadı".into())); }
    if read_status().epp.as_deref() != Some(pref) {
        return Err(CpuError::NotHeld("EPP yazıldı ama geri okuma farklı".into()));
    }
    Ok(())
}

pub fn set_turbo(on: bool) -> Result<(), CpuError> {
    let p = PathBuf::from(format!("{CPU_DIR}/intel_pstate/no_turbo"));
    if !p.exists() { return Err(CpuError::Io("intel_pstate no_turbo bulunamadı".into())); }
    wr(&p, if on { "0" } else { "1" })?;
    if read_status().turbo != Some(on) { return Err(CpuError::NotHeld("turbo yazıldı ama geri okuma farklı".into())); }
    Ok(())
}

// ---- Profiller ---------------------------------------------------------------------------------

use crate::fan::Preset;

/// İstenen CPU güç ayarı.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CpuSetting {
    /// Sistemin ilk durumuna dön (PL1/PL2, EPP ve turbo; kaydedilmişse).
    Default,
    Preset { preset: Preset },
    Custom { pl1_w: u32, pl2_w: u32, epp: Option<String>, turbo: Option<bool> },
}

/// Çözülmüş hedef: gerçekte yazılacak değerler.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CpuTarget {
    pub limits: Limits,
    pub epp: Option<String>,
    pub turbo: Option<bool>,
}

/// Ayarı, başlangıç değerlerine göre sınırlayarak hedefe çevirir.
pub fn resolve(s: &CpuSetting, d: &Defaults) -> CpuTarget {
    let clamp = |pl1: u32, pl2: u32| {
        let pl1 = pl1.clamp(MIN_PL1_W, d.limits.pl1_w.max(MIN_PL1_W));
        let pl2 = pl2.clamp(pl1, d.limits.pl2_w.max(pl1));
        Limits { pl1_w: pl1, pl2_w: pl2 }
    };
    match s {
        CpuSetting::Default => CpuTarget { limits: d.limits, epp: d.epp.clone(), turbo: d.turbo },
        CpuSetting::Preset { preset: Preset::Turbo } => CpuTarget {
            limits: d.limits, epp: Some("performance".into()), turbo: Some(true),
        },
        CpuSetting::Preset { preset: Preset::Balanced } => CpuTarget {
            limits: clamp(45, 90), epp: Some("balance_performance".into()), turbo: Some(true),
        },
        CpuSetting::Preset { preset: Preset::Silent } => CpuTarget {
            limits: clamp(28, 45), epp: Some("balance_power".into()), turbo: Some(false),
        },
        // Özel ayar, kullanıcı isterse firmware başlangıç değerlerinin üstüne çıkabilir; mutlak tavanları aşamaz.
        CpuSetting::Custom { pl1_w, pl2_w, epp, turbo } => {
            let c = ceiling(d.limits, true);
            let pl1 = (*pl1_w).clamp(MIN_PL1_W, c.pl1_w);
            let pl2 = (*pl2_w).clamp(pl1, c.pl2_w.max(pl1));
            CpuTarget { limits: Limits { pl1_w: pl1, pl2_w: pl2 }, epp: epp.clone(), turbo: *turbo }
        }
    }
}

/// Hedefi uygular. EPP geçersizse (bu işlemcide yoksa) o adım atlanmaz, hata verir.
pub fn apply_target(t: &CpuTarget, defaults: Limits) -> Result<(), CpuError> {
    // Hazır profiller zaten başlangıç değerlerine sıkıştırılmıştır (`resolve`); burada yalnızca mutlak tavan denetlenir.
    // Önce EPP'yi doğrula: geçersizse limitler yazılıp yarım kalmasın.
    if let Some(e) = &t.epp {
        let st = read_status();
        if !st.epp_available.iter().any(|p| p == e) {
            return Err(CpuError::Invalid(format!("geçersiz EPP: {e} (seçenekler: {})", st.epp_available.join(", "))));
        }
    }
    set_limits(t.limits, ceiling(defaults, true))?;
    if let Some(e) = &t.epp { set_epp(e)?; }
    if let Some(on) = t.turbo { set_turbo(on)?; }
    Ok(())
}

/// Sistemin şu anki durumu hedefle örtüşüyor mu (firmware veya başka bir araç değiştirmiş olabilir).
pub fn in_effect(t: &CpuTarget) -> bool {
    let st = read_status();
    st.limits == Some(t.limits)
        && t.epp.as_ref().map_or(true, |e| st.epp.as_ref() == Some(e))
        && t.turbo.map_or(true, |on| st.turbo == Some(on))
}

#[cfg(test)]
mod tests {
    #[test]
    fn power_meter_math_and_wraparound() {
        // 30 J / 2 s = 15 W
        assert_eq!(PowerMeter::watts(1_000_000, 31_000_000, 0, 2.0), Some(15.0));
        // sayaç taştı: range 100 J, 90 J -> 10 J = 20 J fark / 2 s = 10 W
        assert_eq!(PowerMeter::watts(90_000_000, 10_000_000, 100_000_000, 2.0), Some(10.0));
        // range bilinmiyorsa ve geriye gittiyse güvenilmez
        assert_eq!(PowerMeter::watts(50, 10, 0, 1.0), None);
        // saçma yüksek değer atılır
        assert_eq!(PowerMeter::watts(0, 900_000_000, 0, 1.0), None);
    }

    use super::*;
    const D: Limits = Limits { pl1_w: 65, pl2_w: 115 };

    #[test]
    fn valid_reductions_pass() {
        assert!(validate(Limits { pl1_w: 45, pl2_w: 90 }, D).is_ok());
        assert!(validate(Limits { pl1_w: 65, pl2_w: 115 }, D).is_ok());
        assert!(validate(Limits { pl1_w: 15, pl2_w: 15 }, D).is_ok());
    }

    #[test]
    fn exceeding_firmware_defaults_is_rejected() {
        assert!(validate(Limits { pl1_w: 66, pl2_w: 115 }, D).is_err());
        assert!(validate(Limits { pl1_w: 65, pl2_w: 120 }, D).is_err());
    }

    #[test]
    fn dangerous_values_are_rejected() {
        assert!(validate(Limits { pl1_w: 5, pl2_w: 20 }, D).is_err());
        assert!(validate(Limits { pl1_w: 0, pl2_w: 0 }, D).is_err());
        assert!(validate(Limits { pl1_w: 50, pl2_w: 40 }, D).is_err()); // PL2 < PL1
    }

    fn dd(l: Limits) -> Defaults { Defaults { limits: l, epp: Some("performance".into()), turbo: Some(true) } }

    #[test]
    fn presets_never_exceed_firmware_defaults() {
        for p in [Preset::Silent, Preset::Balanced, Preset::Turbo] {
            let t = resolve(&CpuSetting::Preset { preset: p }, &dd(D));
            assert!(validate(t.limits, D).is_ok(), "{p:?}");
        }
        let t = resolve(&CpuSetting::Default, &dd(D));
        assert_eq!((t.limits, t.epp.as_deref(), t.turbo), (D, Some("performance"), Some(true)));
    }

    #[test]
    fn old_defaults_file_without_epp_still_parses() {
        let d: Defaults = serde_json::from_str(r#"{"pl1_w":65,"pl2_w":115}"#).unwrap();
        assert_eq!((d.limits, d.epp.clone(), d.turbo), (D, None, None));
        // EPP bilinmiyorsa Varsayılan EPP/turbo'ya dokunmaz
        let t = resolve(&CpuSetting::Default, &d);
        assert_eq!((t.epp, t.turbo), (None, None));
    }

    #[test]
    fn custom_is_clamped_to_safe_range() {
        // Özel ayar başlangıç değerinin üstüne çıkabilir ama mutlak tavanı (115/140) aşamaz.
        let hi = resolve(&CpuSetting::Custom { pl1_w: 200, pl2_w: 300, epp: None, turbo: None }, &dd(D));
        assert_eq!(hi.limits, Limits { pl1_w: ABS_MAX_PL1_W, pl2_w: ABS_MAX_PL2_W });
        let ok = resolve(&CpuSetting::Custom { pl1_w: 115, pl2_w: 115, epp: None, turbo: None }, &dd(D));
        assert_eq!(ok.limits, Limits { pl1_w: 115, pl2_w: 115 });
        assert!(validate(ok.limits, ceiling(D, true)).is_ok());
        let lo = resolve(&CpuSetting::Custom { pl1_w: 3, pl2_w: 1, epp: None, turbo: None }, &dd(D));
        assert_eq!(lo.limits, Limits { pl1_w: MIN_PL1_W, pl2_w: MIN_PL1_W });
    }

    #[test]
    fn low_default_machine_gets_clamped_presets() {
        // Başlangıç değerleri düşükse (örn. 35/50) Dengeli onların üstüne çıkamaz.
        let d = Limits { pl1_w: 35, pl2_w: 50 };
        let t = resolve(&CpuSetting::Preset { preset: Preset::Balanced }, &dd(d));
        assert_eq!(t.limits, Limits { pl1_w: 35, pl2_w: 50 });
        assert!(validate(t.limits, d).is_ok());
    }

    #[test]
    fn raising_above_firmware_needs_opt_in_and_has_hard_ceiling() {
        let up = Limits { pl1_w: 75, pl2_w: 115 };
        assert!(validate(up, ceiling(D, false)).is_err());
        assert!(validate(up, ceiling(D, true)).is_ok());
        // Onayla bile mutlak tavan aşılamaz
        assert!(validate(Limits { pl1_w: 116, pl2_w: 120 }, ceiling(D, true)).is_err());
        assert!(validate(Limits { pl1_w: 75, pl2_w: 141 }, ceiling(D, true)).is_err());
        assert!(validate(Limits { pl1_w: 750, pl2_w: 750 }, ceiling(D, true)).is_err());
    }
}
