//! Donanım arayüzü: gerçek (EC + ACPI) ve sahte (test) gerçekleştirmeler.
use xcore::acpi::{self, EcTelemetry, LedMode, PowerMode, Rgb};
use xcore::cpu::{self, CpuSetting, CpuStatus};
use xcore::ec::Ec;
use std::time::{Duration, Instant};

pub trait Hw: Send {
    fn telemetry(&mut self) -> Result<EcTelemetry, String>;
    fn power_mode(&mut self) -> Result<Option<PowerMode>, String>;
    fn set_power_mode(&mut self, m: PowerMode) -> Result<(), String>;
    fn set_keyboard(&mut self, mode: LedMode, brightness: u8, c: Rgb) -> Result<(), String>;
    fn set_zones(&mut self, mode: LedMode, brightness: u8, l: Rgb, c: Rgb, r: Rgb) -> Result<(), String>;
    /// Animasyon karesi, tek renk (tek yazım).
    fn set_frame(&mut self, brightness: u8, c: Rgb) -> Result<(), String>;
    fn lights_off(&mut self) -> Result<(), String>;
    fn set_fans(&mut self, cpu: u8, gpu: u8) -> Result<(), String>;
    fn fans_auto(&mut self) -> Result<(), String>;
    fn cpu_status(&mut self) -> CpuStatus;
    fn cpu_apply(&mut self, s: &CpuSetting) -> Result<(), String>;
    /// Sistem şu an istenen CPU ayarıyla örtüşüyor mu?
    fn cpu_in_effect(&mut self, s: &CpuSetting) -> bool;
    /// İşlemci paketinin ortalama gücü (W), son çağrıdan bu yana. Linux'ta None: orada `PowerMeter` sysfs'ten okur.
    fn package_power(&mut self) -> Option<f32> { None }
}

#[cfg_attr(windows, allow(dead_code))]
fn e<T: std::fmt::Display>(x: T) -> String { x.to_string() }

// Linux donanımı; Windows'ta hw_win::WinHw kullanılır.
#[cfg_attr(windows, allow(dead_code))]
#[derive(Default)]
pub struct RealHw {
    ec: Option<Ec>,
    // EC trafiğini az tut (Windows'taki WinHw ile aynı süreler): her ACPI okuması BIOS'ta EC erişimi demek.
    telemetry_last: Option<(EcTelemetry, Instant)>,
    mode_last: Option<(Option<PowerMode>, Instant)>,
    fans_last: Option<(u8, u8, Instant)>,
}

#[cfg_attr(windows, allow(dead_code))]
const TELEMETRY_TTL: Duration = Duration::from_millis(1500);
#[cfg_attr(windows, allow(dead_code))]
const MODE_TTL: Duration = Duration::from_secs(15);
/// Aynı fan hedefi en çok bu sıklıkta yeniden yazılır (EC kendiliğinden otomatiğe dönmüş olabilir).
#[cfg_attr(windows, allow(dead_code))]
const FAN_REFRESH: Duration = Duration::from_secs(60);

#[cfg_attr(windows, allow(dead_code))]
impl RealHw {
    fn ec(&mut self) -> Result<&mut Ec, String> {
        if self.ec.is_none() {
            self.ec = Some(Ec::open_write().map_err(e)?);
        }
        Ok(self.ec.as_mut().unwrap())
    }
}

#[cfg_attr(windows, allow(dead_code))]
impl RealHw {
    fn defaults() -> Result<cpu::Defaults, String> {
        cpu::ensure_defaults(std::path::Path::new(cpu::DEFAULTS_FILE)).map_err(e)
    }
}

impl Hw for RealHw {
    fn cpu_status(&mut self) -> CpuStatus { cpu::read_status() }
    fn cpu_apply(&mut self, s: &CpuSetting) -> Result<(), String> {
        let d = Self::defaults()?;
        cpu::apply_target(&cpu::resolve(s, &d), d.limits).map_err(e)
    }
    fn cpu_in_effect(&mut self, s: &CpuSetting) -> bool {
        Self::defaults().map(|d| cpu::in_effect(&cpu::resolve(s, &d))).unwrap_or(true)
    }
    fn telemetry(&mut self) -> Result<EcTelemetry, String> {
        if let Some((t, at)) = &self.telemetry_last { if at.elapsed() < TELEMETRY_TTL { return Ok(t.clone()); } }
        let t = acpi::telemetry().map_err(e)?;
        self.telemetry_last = Some((t.clone(), Instant::now()));
        Ok(t)
    }
    fn power_mode(&mut self) -> Result<Option<PowerMode>, String> {
        if let Some((m, at)) = self.mode_last { if at.elapsed() < MODE_TTL { return Ok(m); } }
        let m = acpi::power_mode().map_err(e)?;
        self.mode_last = Some((m, Instant::now()));
        Ok(m)
    }
    fn set_power_mode(&mut self, m: PowerMode) -> Result<(), String> {
        // Mod değişince EC fan hedefini sıfırlayabilir; ikisi de yeniden okunsun/yazılsın.
        self.mode_last = None;
        self.fans_last = None;
        acpi::set_power_mode(m).map_err(e)
    }
    fn set_keyboard(&mut self, mode: LedMode, b: u8, c: Rgb) -> Result<(), String> { acpi::set_keyboard(mode, b, c).map_err(e) }
    fn set_frame(&mut self, b: u8, c: Rgb) -> Result<(), String> { acpi::set_keyboard_frame(b, c).map_err(e) }
    fn set_zones(&mut self, m: LedMode, b: u8, l: Rgb, c: Rgb, r: Rgb) -> Result<(), String> { acpi::set_keyboard_zones(m, b, l, c, r).map_err(e) }
    fn lights_off(&mut self) -> Result<(), String> { acpi::lights_off().map_err(e) }
    fn set_fans(&mut self, cpu: u8, gpu: u8) -> Result<(), String> {
        if self.fans_last.is_some_and(|(c, g, at)| (c, g) == (cpu, gpu) && at.elapsed() < FAN_REFRESH) { return Ok(()); }
        let r = self.ec()?.set_fans(cpu, gpu).map_err(e);
        self.fans_last = r.is_ok().then(|| (cpu, gpu, Instant::now()));
        if r.is_err() { self.ec = None; } // sonraki denemede yeniden aç
        r
    }
    fn fans_auto(&mut self) -> Result<(), String> {
        self.fans_last = None;
        let r = self.ec()?.reset_fans_auto().map_err(e);
        if r.is_err() { self.ec = None; }
        r
    }
}

/// Test ve `--mock` için: donanıma dokunmaz, çağrıları kaydeder.
#[derive(Default)]
pub struct MockHw {
    pub log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    pub temps: std::sync::Arc<std::sync::Mutex<(u32, u32)>>,
    pub fail_fans: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub verbose: bool,
    pub cpu_drift: std::sync::Arc<std::sync::atomic::AtomicBool>,
    power: Option<PowerMode>,
}

impl MockHw {
    pub fn new(verbose: bool) -> Self {
        let m = Self { verbose, power: Some(PowerMode::Turbo), ..Default::default() };
        *m.temps.lock().unwrap() = (55, 50);
        m
    }
    fn rec(&self, s: String) {
        if self.verbose { eprintln!("[mock] {s}"); }
        self.log.lock().unwrap().push(s);
    }
}

impl Hw for MockHw {
    fn package_power(&mut self) -> Option<f32> { Some(33.5) }
    fn telemetry(&mut self) -> Result<EcTelemetry, String> {
        let (c, g) = *self.temps.lock().unwrap();
        Ok(EcTelemetry { cpu_temp_c: c, gpu_temp_c: g, cpu_fan_rpm: 2500, gpu_fan_rpm: 2400 })
    }
    fn power_mode(&mut self) -> Result<Option<PowerMode>, String> { Ok(self.power) }
    fn set_power_mode(&mut self, m: PowerMode) -> Result<(), String> { self.power = Some(m); self.rec(format!("power {m:?}")); Ok(()) }
    fn set_keyboard(&mut self, mode: LedMode, b: u8, c: Rgb) -> Result<(), String> { self.rec(format!("led {mode:?} {b} {c:?}")); Ok(()) }
    fn set_frame(&mut self, b: u8, c: Rgb) -> Result<(), String> { self.rec(format!("frame {b} {c:?}")); Ok(()) }
    fn set_zones(&mut self, m: LedMode, b: u8, l: Rgb, c: Rgb, r: Rgb) -> Result<(), String> { self.rec(format!("zones {m:?} {b} {l:?} {c:?} {r:?}")); Ok(()) }
    fn lights_off(&mut self) -> Result<(), String> { self.rec("led off".into()); Ok(()) }
    fn set_fans(&mut self, cpu: u8, gpu: u8) -> Result<(), String> {
        if self.fail_fans.load(std::sync::atomic::Ordering::SeqCst) { return Err("EC yazma hatası (sahte)".into()); }
        self.rec(format!("fans {cpu} {gpu}")); Ok(())
    }
    fn fans_auto(&mut self) -> Result<(), String> { self.rec("fans auto".into()); Ok(()) }
    fn cpu_status(&mut self) -> CpuStatus {
        CpuStatus { pl1_ceiling_w: None, limits: Some(cpu::Limits { pl1_w: 65, pl2_w: 115 }), default_limits: Some(cpu::Limits { pl1_w: 65, pl2_w: 115 }), tdp_w: Some(45), epp: Some("performance".into()),
            epp_available: ["default", "performance", "balance_performance", "balance_power", "power"].map(String::from).to_vec(),
            governor: Some("powersave".into()), turbo: Some(true), ppd_profile: Some("performance".into()), power_w: Some(12.5) }
    }
    fn cpu_apply(&mut self, s: &CpuSetting) -> Result<(), String> { self.rec(format!("cpu {s:?}")); Ok(()) }
    fn cpu_in_effect(&mut self, _s: &CpuSetting) -> bool { !self.cpu_drift.load(std::sync::atomic::Ordering::SeqCst) }
}
