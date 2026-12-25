//! Servis mantığı: istekleri işler, fan eğrisini sürer, ayarları saklar ve geri yükler.
use crate::hw::Hw;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use xcore::acpi::{LedMode, Rgb};
use xcore::cpu::CpuSetting;
use xcore::powersave::{self, PowerSaveStatus};
use xcore::fan::{self, Controller, FanCurve};
use xcore::proto::{Config, FanSetting, FanStatus, LedSetting, Request, Response, ServiceStatus};

pub struct Service {
    hw: Box<dyn Hw>,
    cfg: Config,
    cfg_path: Option<PathBuf>,
    ctl: Option<Controller>,
    last_written: Option<(u8, u8)>,
    emergency: bool,
    last_error: Option<String>,
    last_cpu_check: Instant,
    ps_active: bool,
    last_gpu_check: Instant,
    meter: xcore::cpu::PowerMeter,
    hist: std::collections::VecDeque<xcore::proto::HistorySample>,
    last_hist: Option<Instant>,
    /// Döngü / gökkuşağı: EC'nin kendi modları yerine yazılımla çizilen animasyon (E-Helper gibi).
    anim: Option<Anim>,
}

#[derive(Clone, Copy)]
struct Anim { rainbow: bool, brightness: u8, speed: u8, phase: f32, last: Instant, sent: Option<(Rgb, Rgb, Rgb)> }

/// Renk tonunun saniyedeki ilerleme açısı: yavaş / orta / hızlı.
const ANIM_DEG_PER_SEC: [f32; 3] = [45.0, 130.0, 300.0];
/// Kareler arası bekleme. Klavyeyi de EC yönetir: EC'ye durmadan yazmak tuş basışlarını geciktirip klavyeyi
/// dondurur. Bu yüzden yazma sıklığı sınırlı: döngüde kare başına 1 SMI (saniyede 5, dakikada 300),
/// gökkuşağında kare başına 3 SMI (saniyede 2 kare = 6 yazma, dakikada 360).
const ANIM_FRAME_CYCLE: Duration = Duration::from_millis(200);
const ANIM_FRAME_RAINBOW: Duration = Duration::from_millis(500);
/// Yazılım animasyonu Windows'ta kapalı: BIOS'un ışık yöntemi (WSAA 0xFB00/0x0100) her yazışta EC'nin onayını zaman
/// aşımı olmayan iki `While` döngüsüyle bekler; onay kaçarsa çağrı dönmez ve servis takılır. Onun yerine EC'nin kendi
/// efektleri (6 renkli döngü, 7 gökkuşağı) bir kez yazılır, kareleri EC çizer (bkz. `hw_effect`).
const SOFT_ANIM: bool = !cfg!(windows);

/// Yazılım animasyonu kapalıysa "döngü" yerine EC'nin renkli döngüsü kullanılır: EC'nin 2 numaralı modu renkler
/// arasında dönmez, seçili renkte yanıp söner. Gökkuşağı (7) EC'de düzgün çalışır, olduğu gibi yazılır.
fn hw_effect(m: LedMode) -> LedMode {
    if !SOFT_ANIM && m == LedMode::Cycle { LedMode::ColorfulCycle } else { m }
}
fn anim_frame(rainbow: bool) -> Duration { if rainbow { ANIM_FRAME_RAINBOW } else { ANIM_FRAME_CYCLE } }

/// Ton (0–360), doygunluk ve parlaklık tam: HSV → RGB.
fn hue_rgb(h: f32) -> Rgb {
    let h = h.rem_euclid(360.0) / 60.0;
    let x = 1.0 - ((h % 2.0) - 1.0).abs();
    let (r, g, b) = match h as u32 { 0 => (1.0, x, 0.0), 1 => (x, 1.0, 0.0), 2 => (0.0, 1.0, x), 3 => (0.0, x, 1.0), 4 => (x, 0.0, 1.0), _ => (1.0, 0.0, x) };
    Rgb((r * 255.0).round() as u8, (g * 255.0).round() as u8, (b * 255.0).round() as u8)
}

/// Geçmiş: en fazla bu kadar örnek (≈ 2 saat) ve örnekler arası en az bu süre.
const HIST_MAX: usize = 1200;
const HIST_EVERY: Duration = Duration::from_secs(5);

/// Pil tasarrufu etkinken işlemci: 15 W sabit, turbo kapalı, en düşük enerji tercihi.
fn saving_cpu() -> CpuSetting {
    CpuSetting::Custom { pl1_w: 15, pl2_w: 15, epp: Some("power".into()), turbo: Some(false) }
}

fn valid_temp(t: u32) -> Option<i32> {
    let t = t as i32;
    (10..=125).contains(&t).then_some(t)
}

impl Service {
    pub fn new(hw: Box<dyn Hw>, cfg_path: Option<PathBuf>) -> Self {
        let mut cfg: Config = cfg_path.as_ref().and_then(|p| load_config(p)).unwrap_or_default();
        // Pil tasarrufu özelliği kaldırıldı: eski kayıtta açık olsa bile hep kapalı.
        cfg.powersave = powersave::PowerSaveMode::Off;
        Self { hw, cfg, cfg_path, ctl: None, last_written: None, emergency: false, last_error: None, last_cpu_check: Instant::now(), ps_active: false, last_gpu_check: Instant::now(), meter: Default::default(), hist: Default::default(), last_hist: None, anim: None }
    }

    /// Açılışta: önce fanları EC'ye bırak, sonra kayıtlı ayarları uygula. Hatalar günlüğe yazılır, servis düşmez.
    pub fn apply_saved(&mut self) {
        if let Err(e) = self.hw.fans_auto() { self.note(format!("açılışta fanlar otomatiğe alınamadı: {e}")); }
        if let Some(m) = self.cfg.power {
            if let Err(e) = self.hw.set_power_mode(m) { self.note(format!("güç modu geri yüklenemedi: {e}")); }
        }
        if let Some(l) = self.cfg.led.clone() {
            if let Err(e) = self.apply_led(&l) { self.note(format!("LED geri yüklenemedi: {e}")); }
        }
        if let Some(c) = self.cfg.cpu.clone() {
            if let Err(e) = self.hw.cpu_apply(&c) { self.note(format!("CPU ayarı geri yüklenemedi: {e}")); }
        }
        let fan = self.cfg.fan.clone();
        if let Err(e) = self.apply_fan(fan) {
            self.note(format!("fan ayarı geri yüklenemedi, otomatiğe dönüldü: {e}"));
            self.cfg.fan = FanSetting::Auto;
        }
        self.guard_powersave();
    }

    pub fn shutdown(&mut self) {
        if let Err(e) = self.hw.fans_auto() { eprintln!("UYARI: çıkışta fanlar otomatiğe alınamadı: {e}"); }
        // CPU ayarı yaptıysak sistemin ilk durumuna dön (yalnızca biz değiştirdiysek).
        if self.ps_active {
            for w in self.hw.powersave_restore() { eprintln!("UYARI: pil tasarrufu geri alınamadı: {w}"); }
        }
        if self.cfg.cpu.is_some() || self.ps_active {
            if let Err(e) = self.hw.cpu_apply(&CpuSetting::Default) { eprintln!("UYARI: çıkışta CPU ayarı geri alınamadı: {e}"); }
        }
    }

    fn note(&mut self, m: String) {
        eprintln!("{m}");
        self.last_error = Some(m);
    }

    pub fn handle(&mut self, req: Request) -> Response {
        let r = match req {
            Request::Status => return Response::Status { status: self.status() },
            Request::History => return Response::History { samples: self.hist.iter().cloned().collect() },
            Request::SetPower { mode } => self.hw.set_power_mode(mode).map(|_| self.cfg.power = Some(mode)),
            Request::SetLed { setting } => self.apply_led(&setting).map(|_| self.cfg.led = Some(setting)),
            Request::SetFan { setting } => self.apply_fan(setting),
            Request::SetCpu { .. } if self.ps_active => Err("Pil tasarrufu etkin: işlemci tasarruf profilinde tutuluyor. Önce tasarrufu kapatın (veya Otomatik modda prize takın).".to_string()),
            // Pil tasarrufu özelliği kaldırıldı; yalnız "kapalı" kabul edilir.
            Request::SetPowerSave { mode } if mode != powersave::PowerSaveMode::Off => {
                Err("Pil tasarrufu özelliği kaldırıldı.".to_string())
            }
            Request::SetPowerSave { .. } => Ok(()),
            Request::SetCpu { setting } => self.hw.cpu_apply(&setting).map(|_| {
                // Hazır profil EC güç modunu da aynı moda alır (tek tıkla Turbo / Dengeli / Sessiz).
                if let CpuSetting::Preset { preset } = &setting {
                    let m = match preset {
                        xcore::fan::Preset::Turbo => xcore::acpi::PowerMode::Turbo,
                        xcore::fan::Preset::Balanced => xcore::acpi::PowerMode::Balanced,
                        xcore::fan::Preset::Silent => xcore::acpi::PowerMode::Silent,
                    };
                    match self.hw.set_power_mode(m) {
                        Ok(()) => self.cfg.power = Some(m),
                        Err(e) => eprintln!("profil: güç modu ayarlanamadı: {e}"),
                    }
                }
                // "Varsayılan" seçilince kayıtlı ayarı temizle: sistem ilk durumunda.
                self.cfg.cpu = if setting == CpuSetting::Default { None } else { Some(setting) };
            }),
        };
        match r {
            Ok(()) => { self.last_error = None; self.save(); Response::Ok }
            Err(message) => { self.last_error = Some(message.clone()); Response::Error { message } }
        }
    }

    fn apply_led(&mut self, l: &LedSetting) -> Result<(), String> {
        match l {
            LedSetting::Keyboard { mode, color, brightness, speed } => {
                if self.start_anim(*mode, *brightness, *speed) { return Ok(()); }
                self.hw.set_keyboard(hw_effect(*mode), *brightness, *color)
            }
            LedSetting::Zones { left, center, right, brightness, mode, speed } => {
                if self.start_anim(*mode, *brightness, *speed) { return Ok(()); }
                let mode = hw_effect(*mode);
                // Bu efektlerde bölge renklerinin anlamı yok: tüm klavyeye birlikte yazılır.
                if !SOFT_ANIM && matches!(mode, LedMode::ColorfulCycle | LedMode::Rainbow) { return self.hw.set_keyboard(mode, *brightness, *left); }
                self.hw.set_zones(mode, *brightness, *left, *center, *right)
            }
            LedSetting::Off => { self.anim = None; self.hw.lights_off() }
        }
    }

    /// Döngü / gökkuşağı ise animasyonu başlatır (ilk kare hemen yazılır); değilse eskisini durdurur.
    fn start_anim(&mut self, mode: LedMode, brightness: u8, speed: u8) -> bool {
        self.anim = None;
        if !SOFT_ANIM { return false; }
        let rainbow = match mode { LedMode::Cycle => false, LedMode::Rainbow => true, _ => return false };
        if brightness == 0 { return false; }
        self.anim = Some(Anim { rainbow, brightness: brightness.min(2), speed: speed.min(2), phase: 0.0, last: Instant::now(), sent: None });
        self.anim_step();
        true
    }

    /// Bir animasyon karesi yazar; bir sonraki kareye kadar beklenecek süreyi döndürür.
    /// Renk tonu geçen gerçek süreye göre ilerler: kare hızı düşse de hız sabit kalır, yalnızca akıcılık değişir.
    pub fn anim_step(&mut self) -> Duration {
        let Some(mut a) = self.anim else { return Duration::from_millis(200) };
        if self.ps_active { a.last = Instant::now(); self.anim = Some(a); return Duration::from_millis(500); }
        let now = Instant::now();
        // Kare aralığından uzun olmasın (uykudan dönüşte sıçramasın), ama kare aralığını da kesmesin.
        let dt = now.duration_since(a.last).as_secs_f32().min(1.0);
        a.last = now;
        a.phase = (a.phase + ANIM_DEG_PER_SEC[a.speed as usize] * dt) % 360.0;
        let frame = anim_frame(a.rainbow);
        // Ton tam derecelere yuvarlanır: bir renk turunda en çok 360 farklı renk.
        let h = a.phase.floor();
        let (l, c, r) = if a.rainbow {
            (hue_rgb(h + 100.0), hue_rgb(h + 50.0), hue_rgb(h))
        } else {
            let x = hue_rgb(h); (x, x, x)
        };
        // Renk bir önceki kareyle aynıysa donanıma yazma.
        if a.sent == Some((l, c, r)) { self.anim = Some(a); return frame; }
        let res = if a.rainbow { self.hw.set_zones(LedMode::Static, a.brightness, l, c, r) } else { self.hw.set_frame(a.brightness, c) };
        match res {
            Ok(()) => { a.sent = Some((l, c, r)); self.anim = Some(a); }
            Err(e) => { self.anim = None; self.note(format!("ışık animasyonu durdu: {e}")); }
        }
        frame
    }

    fn apply_fan(&mut self, s: FanSetting) -> Result<(), String> {
        match s {
            FanSetting::Auto => {
                self.hw.fans_auto()?;
                self.ctl = None; self.last_written = None; self.emergency = false;
                self.cfg.fan = FanSetting::Auto;
            }
            FanSetting::Manual { cpu, gpu } => {
                if !(fan::MIN_PERCENT..=100).contains(&cpu) || !(fan::MIN_PERCENT..=100).contains(&gpu) {
                    return Err(format!("fan hızı {}–100 olmalı", fan::MIN_PERCENT));
                }
                // Sabit modda da sıcaklık korumasını atlama: ısınmış cihazda düşük değer yazma.
                let t = self.hw.telemetry().ok();
                let hot = fan::emergency_with_hysteresis(
                    self.emergency,
                    t.as_ref().and_then(|t| valid_temp(t.cpu_temp_c)),
                    t.as_ref().and_then(|t| valid_temp(t.gpu_temp_c)));
                let (wc, wg) = if hot { (100, 100) } else { (cpu, gpu) };
                self.hw.set_fans(wc, wg)?;
                self.ctl = None; self.emergency = hot;
                self.last_written = Some((wc, wg));
                self.cfg.fan = FanSetting::Manual { cpu, gpu };
            }
            FanSetting::Preset { preset } => return self.apply_fan(FanSetting::Curve { curve: FanCurve::preset(preset) }),
            FanSetting::Curve { curve } => {
                self.ctl = Some(Controller::new(curve.clone())?);
                self.emergency = false; self.last_written = None;
                self.cfg.fan = FanSetting::Curve { curve };
                self.tick(); // ilk değeri hemen yaz
                if let Some(e) = &self.last_error { if matches!(self.cfg.fan, FanSetting::Auto) { return Err(e.clone()); } }
            }
        }
        Ok(())
    }

    /// Periyodik: eğriyi sürer; sabit modda acil durum korumasını uygular.
    pub fn tick(&mut self) {
        // Sayaç hep güncel kalsın. Linux: sysfs RAPL; Windows: aynı sayacın MSR karşılığı.
        let w = self.meter.sample().or_else(|| self.hw.package_power());
        self.record_history(w);
        self.guard_powersave();
        self.guard_cpu();
        if matches!(self.cfg.fan, FanSetting::Auto) { return; }
        let t = self.hw.telemetry().ok();
        let cpu = t.as_ref().and_then(|t| valid_temp(t.cpu_temp_c));
        let gpu = t.as_ref().and_then(|t| valid_temp(t.gpu_temp_c));

        let target: Option<(u8, u8)> = match (&self.cfg.fan, self.ctl.as_mut()) {
            (FanSetting::Curve { .. }, Some(ctl)) => {
                let d = ctl.step(cpu, gpu);
                self.emergency = d.emergency;
                d.write.then_some((d.cpu, d.gpu))
            }
            (FanSetting::Manual { cpu: mc, gpu: mg }, _) => {
                let was = self.emergency;
                let hot = fan::emergency_with_hysteresis(was, cpu, gpu);
                let unknown = cpu.is_none() && gpu.is_none();
                self.emergency = hot || unknown;
                if self.emergency { Some((100, 100)) } else if was { Some((*mc, *mg)) } else { None }
            }
            _ => None,
        };

        if let Some((c, g)) = target {
            match self.hw.set_fans(c, g) {
                Ok(()) => self.last_written = Some((c, g)),
                Err(e) => {
                    // Yazma başarısızsa güvenli tarafa: EC otomatiğine dön ve eğriyi bırak.
                    let _ = self.hw.fans_auto();
                    self.ctl = None; self.cfg.fan = FanSetting::Auto; self.last_written = None; self.emergency = false;
                    self.note(format!("fan yazma hatası, otomatiğe dönüldü: {e}"));
                    self.save();
                }
            }
        }
    }

    /// Güç adaptörü değişimi vb. nedenlerle firmware CPU ayarını değiştirdiyse yeniden uygular (en çok 15 sn'de bir bakar).
    fn guard_cpu(&mut self) {
        let Some(c) = (if self.ps_active { Some(saving_cpu()) } else { self.cfg.cpu.clone() }) else { return };
        if self.last_cpu_check.elapsed() < Duration::from_secs(15) { return; }
        self.last_cpu_check = Instant::now();
        if !self.hw.cpu_in_effect(&c) {
            match self.hw.cpu_apply(&c) {
                Ok(()) => eprintln!("CPU ayarı sapmıştı, yeniden uygulandı."),
                Err(e) => self.note(format!("CPU ayarı yeniden uygulanamadı: {e}")),
            }
        }
    }

    /// Seçilen moda ve adaptör durumuna göre pil tasarrufunu açar/kapatır (her turda).
    fn guard_powersave(&mut self) {
        let ac = self.hw.ac_online();
        let want = powersave::desired(self.cfg.powersave, ac);
        if want && !self.ps_active {
            for w in self.hw.powersave_engage() { self.note(format!("pil tasarrufu: {w}")); }
            if let Err(e) = self.hw.cpu_apply(&saving_cpu()) { self.note(format!("pil tasarrufu: işlemci ayarlanamadı: {e}")); }
            if let Err(e) = self.hw.lights_off() { self.note(format!("pil tasarrufu: klavye ışığı kapatılamadı: {e}")); }
            self.ps_active = true;
            self.last_gpu_check = Instant::now();
        } else if !want && self.ps_active {
            for w in self.hw.powersave_restore() { self.note(format!("pil tasarrufu geri alınırken: {w}")); }
            let back = self.cfg.cpu.clone().unwrap_or(CpuSetting::Default);
            if let Err(e) = self.hw.cpu_apply(&back) { self.note(format!("işlemci ayarı geri yüklenemedi: {e}")); }
            if let Some(l) = self.cfg.led.clone() {
                if let Err(e) = self.apply_led(&l) { self.note(format!("klavye ışığı geri yüklenemedi: {e}")); }
            }
            self.ps_active = false;
        } else if self.ps_active && self.last_gpu_check.elapsed() >= Duration::from_secs(15) {
            // Kart uyurken saat kilidi konamadıysa, uyandığında koy.
            self.last_gpu_check = Instant::now();
            for w in self.hw.powersave_refresh_gpu() { self.note(format!("pil tasarrufu: {w}")); }
        }
    }

    fn record_history(&mut self, cpu_w: Option<f32>) {
        if self.last_hist.is_some_and(|t| t.elapsed() < HIST_EVERY) { return; }
        self.last_hist = Some(Instant::now());
        let t = self.hw.telemetry().ok();
        let temp = |v: u32| valid_temp(v).map(|x| x as u32);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        if self.hist.len() >= HIST_MAX { self.hist.pop_front(); }
        self.hist.push_back(xcore::proto::HistorySample {
            t: now,
            cpu_c: t.as_ref().and_then(|t| temp(t.cpu_temp_c)),
            gpu_c: t.as_ref().and_then(|t| temp(t.gpu_temp_c)),
            cpu_w,
            cpu_rpm: t.as_ref().map(|t| t.cpu_fan_rpm),
            gpu_rpm: t.as_ref().map(|t| t.gpu_fan_rpm),
        });
    }

    pub fn status(&mut self) -> ServiceStatus {
        let mode = match self.cfg.fan { FanSetting::Auto => "auto", FanSetting::Manual { .. } => "manual", _ => "curve" };
        ServiceStatus {
            version: env!("CARGO_PKG_VERSION").into(),
            telemetry: self.hw.telemetry().ok(),
            power_mode: self.hw.power_mode().ok().flatten(),
            fan: FanStatus {
                mode: mode.into(),
                cpu_percent: self.last_written.map(|x| x.0),
                gpu_percent: self.last_written.map(|x| x.1),
                emergency: self.emergency,
                curve: match &self.cfg.fan { FanSetting::Curve { curve } => Some(curve.clone()), _ => None },
            },
            led: self.cfg.led.clone(),
            last_error: self.last_error.clone(),
            cpu: Some({
                let mut c = self.hw.cpu_status();
                // Gerçek donanımda RAPL sayacından; sahte donanımda hw'nin verdiği değer kalır.
                if let Some(w) = self.meter.sample() { c.power_w = Some(w); }
                c
            }),
            cpu_setting: self.cfg.cpu.clone(),
            powersave: Some(PowerSaveStatus { mode: self.cfg.powersave, active: self.ps_active, ac: self.hw.ac_online() }),
        }
    }

    fn save(&self) {
        let Some(p) = &self.cfg_path else { return };
        if let Err(e) = save_config(p, &self.cfg) { eprintln!("ayarlar kaydedilemedi: {e}"); }
    }
}

fn load_config(p: &PathBuf) -> Option<Config> {
    let c: Config = serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()?;
    if let FanSetting::Curve { curve } = &c.fan { curve.validate().ok()?; }
    Some(c)
}

fn save_config(p: &PathBuf, c: &Config) -> std::io::Result<()> {
    if let Some(d) = p.parent() { std::fs::create_dir_all(d)?; }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(c).map_err(std::io::Error::other)?)?;
    std::fs::rename(tmp, p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::MockHw;
    use std::sync::atomic::Ordering;
    use xcore::fan::Preset;
    use xcore::powersave::PowerSaveMode;

    fn svc() -> (Service, std::sync::Arc<std::sync::Mutex<Vec<String>>>, std::sync::Arc<std::sync::Mutex<(u32, u32)>>, std::sync::Arc<std::sync::atomic::AtomicBool>) {
        let hw = MockHw::new(false);
        let (log, temps, fail) = (hw.log.clone(), hw.temps.clone(), hw.fail_fans.clone());
        (Service::new(Box::new(hw), None), log, temps, fail)
    }

    #[test]
    fn manual_rejects_below_floor() {
        let (mut s, log, _, _) = svc();
        let r = s.handle(Request::SetFan { setting: FanSetting::Manual { cpu: 5, gpu: 50 } });
        assert!(matches!(r, Response::Error { .. }));
        assert!(log.lock().unwrap().is_empty());
    }

    #[test]
    fn curve_writes_and_reports() {
        let (mut s, log, _, _) = svc();
        let r = s.handle(Request::SetFan { setting: FanSetting::Preset { preset: Preset::Silent } });
        assert!(matches!(r, Response::Ok));
        assert!(log.lock().unwrap().iter().any(|l| l.starts_with("fans ")));
        assert_eq!(s.status().fan.mode, "curve");
    }

    #[test]
    fn manual_goes_full_speed_on_overheat_and_recovers() {
        let (mut s, log, temps, _) = svc();
        s.handle(Request::SetFan { setting: FanSetting::Manual { cpu: 40, gpu: 40 } });
        *temps.lock().unwrap() = (92, 60);
        s.tick();
        assert_eq!(log.lock().unwrap().last().unwrap(), "fans 100 100");
        assert!(s.status().fan.emergency);
        *temps.lock().unwrap() = (60, 60);
        s.tick();
        assert_eq!(log.lock().unwrap().last().unwrap(), "fans 40 40");
        assert!(!s.status().fan.emergency);
    }

    #[test]
    fn write_failure_falls_back_to_auto() {
        let (mut s, log, temps, fail) = svc();
        s.handle(Request::SetFan { setting: FanSetting::Preset { preset: Preset::Balanced } });
        fail.store(true, Ordering::SeqCst);
        *temps.lock().unwrap() = (80, 60); // eğri yeni değer ister, yazma denenir ve başarısız olur
        s.tick();
        let st = s.status();
        assert_eq!(st.fan.mode, "auto");
        assert!(st.last_error.is_some());
        assert_eq!(log.lock().unwrap().last().unwrap(), "fans auto");
    }

    #[test]
    fn cpu_setting_is_applied_saved_and_cleared_by_default() {
        let (mut s, log, _, _) = svc();
        let r = s.handle(Request::SetCpu { setting: CpuSetting::Preset { preset: Preset::Silent } });
        assert!(matches!(r, Response::Ok));
        assert!(log.lock().unwrap().iter().any(|l| l.starts_with("cpu Preset")));
        assert!(s.status().cpu_setting.is_some());
        s.handle(Request::SetCpu { setting: CpuSetting::Default });
        assert!(s.status().cpu_setting.is_none());
    }

    #[test]
    fn cpu_drift_is_reapplied() {
        let hw = MockHw::new(false);
        let (log, drift) = (hw.log.clone(), hw.cpu_drift.clone());
        let mut s = Service::new(Box::new(hw), None);
        s.handle(Request::SetCpu { setting: CpuSetting::Preset { preset: Preset::Balanced } });
        let n = || log.lock().unwrap().iter().filter(|l| l.starts_with("cpu ")).count();
        assert_eq!(n(), 1);
        drift.store(true, Ordering::SeqCst);
        s.last_cpu_check = Instant::now() - Duration::from_secs(60); // kontrol zamanı geldi
        s.tick();
        assert_eq!(n(), 2);
        // 15 sn dolmadan tekrar denemez
        s.tick();
        assert_eq!(n(), 2);
    }

    #[test]
    fn shutdown_restores_cpu_only_if_we_changed_it() {
        let (mut s, log, _, _) = svc();
        s.shutdown();
        assert!(!log.lock().unwrap().iter().any(|l| l.starts_with("cpu ")));
        s.handle(Request::SetCpu { setting: CpuSetting::Preset { preset: Preset::Silent } });
        s.shutdown();
        assert_eq!(log.lock().unwrap().last().unwrap(), "cpu Default");
    }

    #[test]
    fn config_roundtrip_and_restore() {
        let dir = std::env::temp_dir().join(format!("xsvc-test-{}", std::process::id()));
        let path = dir.join("config.json");
        {
            let mut s = Service::new(Box::new(MockHw::new(false)), Some(path.clone()));
            s.handle(Request::SetPower { mode: xcore::acpi::PowerMode::Silent });
            s.handle(Request::SetFan { setting: FanSetting::Preset { preset: Preset::Turbo } });
        }
        let hw = MockHw::new(false);
        let log = hw.log.clone();
        let mut s2 = Service::new(Box::new(hw), Some(path));
        s2.apply_saved();
        let l = log.lock().unwrap().clone();
        assert_eq!(l[0], "fans auto");
        assert!(l.contains(&"power Silent".to_string()));
        assert!(l.iter().any(|x| x.starts_with("fans ") && x != "fans auto"));
        let _ = std::fs::remove_dir_all(dir);
    }

    fn svc_ac() -> (Service, std::sync::Arc<std::sync::Mutex<Vec<String>>>, std::sync::Arc<std::sync::Mutex<Option<bool>>>) {
        let hw = MockHw::new(false);
        let (log, ac) = (hw.log.clone(), hw.ac.clone());
        (Service::new(Box::new(hw), None), log, ac)
    }

    /// Pil tasarrufu kaldırıldı: açma istekleri reddedilir, pilde de hiç devreye girmez.
    #[test]
    fn powersave_is_removed_and_never_engages() {
        let (mut s, log, ac) = svc_ac();
        for m in [PowerSaveMode::Auto, PowerSaveMode::On] {
            assert!(matches!(s.handle(Request::SetPowerSave { mode: m }), Response::Error { .. }));
        }
        assert!(matches!(s.handle(Request::SetPowerSave { mode: PowerSaveMode::Off }), Response::Ok));
        *ac.lock().unwrap() = Some(false);
        s.tick();
        assert!(!s.status().powersave.unwrap().active);
        assert!(!log.lock().unwrap().iter().any(|x| x == "powersave on"));
        // İşlemci ayarları serbest.
        assert!(matches!(s.handle(Request::SetCpu { setting: CpuSetting::Default }), Response::Ok));
    }

    #[test]
    fn history_records_rate_limited_samples() {
        let (mut s, _log, _ac) = svc_ac();
        s.tick();
        s.tick(); // hemen ardından: aralık dolmadı, yeni örnek yok
        match s.handle(Request::History) {
            Response::History { samples } => {
                assert_eq!(samples.len(), 1);
                assert!(samples[0].t > 1_700_000_000);
                assert!(samples[0].cpu_c.is_some());
                assert!(samples[0].cpu_w.is_some(), "güç geçmişe yazılmalı");
            }
            other => panic!("beklenmeyen yanıt: {other:?}"),
        }
    }
}

#[cfg(test)]
mod anim_tests {
    use super::*;
    use crate::hw::MockHw;

    #[test]
    fn hue_wheel_corners() {
        assert_eq!(hue_rgb(0.0), Rgb(255, 0, 0));
        assert_eq!(hue_rgb(120.0), Rgb(0, 255, 0));
        assert_eq!(hue_rgb(240.0), Rgb(0, 0, 255));
        assert_eq!(hue_rgb(360.0), Rgb(255, 0, 0));
    }

    /// Windows: animasyonlar EC'ye bir kez yazılır, ardından hiç yazılmaz.
    #[cfg(windows)]
    #[test]
    fn animated_modes_use_ec_effects_once() {
        let k = |mode| LedSetting::Keyboard { mode, color: Rgb(1, 2, 3), brightness: 2, speed: 2 };
        let z = |mode| LedSetting::Zones { left: Rgb(1, 2, 3), center: Rgb(4, 5, 6), right: Rgb(7, 8, 9), brightness: 2, mode, speed: 0 };
        let run = |setting| {
            let hw = MockHw::new(false);
            let log = hw.log.clone();
            let mut s = Service::new(Box::new(hw), None);
            assert!(matches!(s.handle(Request::SetLed { setting }), Response::Ok));
            for _ in 0..5 { s.anim_step(); }
            let l = log.lock().unwrap().clone();
            l
        };
        let want = run(k(LedMode::ColorfulCycle));
        assert_eq!(want.len(), 1, "{want:?}");
        for s in [k(LedMode::Cycle), z(LedMode::Cycle), z(LedMode::ColorfulCycle)] { assert_eq!(run(s), want); }
        let rainbow = run(k(LedMode::Rainbow));
        assert_eq!(rainbow.len(), 1, "{rainbow:?}");
        assert_ne!(rainbow, want);
        assert_eq!(run(z(LedMode::Rainbow)), rainbow);
        for m in [LedMode::Heartbeat, LedMode::Breathing] {
            assert_eq!(run(k(m)).len(), 1);
            assert_eq!(run(z(m)).len(), 1);
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn cycle_is_drawn_in_software_not_sent_as_ec_mode() {
        let hw = MockHw::new(false);
        let log = hw.log.clone();
        let mut s = Service::new(Box::new(hw), None);
        let r = s.handle(Request::SetLed { setting: LedSetting::Keyboard { mode: LedMode::Cycle, color: Rgb(1, 2, 3), brightness: 2, speed: 2 } });
        assert!(matches!(r, Response::Ok));
        std::thread::sleep(Duration::from_millis(60));
        s.anim_step();
        {
            let l = log.lock().unwrap();
            let f: Vec<_> = l.iter().filter(|x| x.starts_with("frame")).collect();
            assert!(!f.is_empty(), "{l:?}");
            assert!(!l.iter().any(|x| x.starts_with("led ") || x.starts_with("zones")), "EC döngü modu yazılmamalı: {l:?}");
        }
        // Statik renge geçince animasyon durur.
        s.handle(Request::SetLed { setting: LedSetting::Keyboard { mode: LedMode::Static, color: Rgb(9, 9, 9), brightness: 2, speed: 1 } });
        let n = log.lock().unwrap().len();
        s.anim_step();
        assert_eq!(log.lock().unwrap().len(), n);
        // Kapatınca da durur.
        s.handle(Request::SetLed { setting: LedSetting::Keyboard { mode: LedMode::Rainbow, color: Rgb(0, 0, 0), brightness: 1, speed: 0 } });
        s.handle(Request::SetLed { setting: LedSetting::Off });
        let n = log.lock().unwrap().len();
        s.anim_step();
        assert_eq!(log.lock().unwrap().len(), n);
    }
}
