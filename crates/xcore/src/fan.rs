//! Fan eğrisi ve güvenlik mantığı. E-Helper'daki FanCurve/FanCurveController'ın Rust portu (GPL-3.0).
//! Bu modül donanıma dokunmaz: yalnızca "bu sıcaklıkta fan kaç olsun" hesabını yapar.
use serde::{Deserialize, Serialize};

pub const POINT_COUNT: usize = 8;
/// Yazılan hedefin alt sınırı. Eğri bundan düşük isterse yükseltilir.
pub const MIN_PERCENT: u8 = 20;
/// Bu sıcaklıkta (CPU veya GPU) eğri ne derse desin fanlar %100 olur.
pub const EMERGENCY_TEMP_C: i32 = 90;
/// Sensör okunamazsa kullanılan güvenli hedef.
pub const UNKNOWN_TEMP_PERCENT: u8 = 100;
/// Acil durumdan çıkış eşiği: 90 °C ile 89 °C arasında fan salınmasın.
pub const EMERGENCY_EXIT_C: i32 = 85;

/// Acil durum kararı (histerezisli): `EMERGENCY_TEMP_C` ve üstünde girer, her iki sensör de `EMERGENCY_EXIT_C` altına inene kadar sürer.
pub fn emergency_with_hysteresis(was: bool, cpu: Option<i32>, gpu: Option<i32>) -> bool {
    let limit = if was { EMERGENCY_EXIT_C } else { EMERGENCY_TEMP_C };
    cpu.unwrap_or(0) >= limit || gpu.unwrap_or(0) >= limit
}

const RAMP_UP: i32 = 10;
const RAMP_DOWN: i32 = 3;
#[cfg(not(windows))]
pub const MIN_CHANGE_TO_WRITE: i32 = 2;
/// Windows'ta EC portları acpi.sys ile paylaşılıyor: daha seyrek yaz.
#[cfg(windows)]
pub const MIN_CHANGE_TO_WRITE: i32 = 5;

const MIN_TEMP: u8 = 20;
const MAX_TEMP: u8 = 100;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Point(pub u8, pub u8); // (sıcaklık °C, yüzde)

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FanCurve {
    pub cpu: Vec<Point>,
    pub gpu: Vec<Point>,
    /// true ise iki fan da en sıcak bileşene göre aynı yüzdeyi alır.
    #[serde(default)]
    pub shared_temp: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preset { Silent, Balanced, Turbo }

impl std::str::FromStr for Preset {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_lowercase().as_str() {
            "silent" | "sessiz" => Ok(Self::Silent),
            "balanced" | "dengeli" => Ok(Self::Balanced),
            "turbo" => Ok(Self::Turbo),
            _ => Err(format!("bilinmeyen mod: {s} (silent|balanced|turbo)")),
        }
    }
}

fn points(percents: [u8; POINT_COUNT]) -> Vec<Point> {
    const TEMPS: [u8; POINT_COUNT] = [40, 50, 55, 60, 70, 75, 85, 95];
    TEMPS.iter().zip(percents).map(|(&t, p)| Point(t, p)).collect()
}

impl FanCurve {
    pub fn preset(p: Preset) -> Self {
        let pc = match p {
            Preset::Silent => [20, 25, 30, 35, 45, 60, 80, 100],
            Preset::Balanced => [25, 30, 40, 50, 60, 75, 90, 100],
            Preset::Turbo => [35, 45, 55, 65, 80, 90, 100, 100],
        };
        Self { cpu: points(pc), gpu: points(pc), shared_temp: true }
    }

    pub fn validate(&self) -> Result<(), String> {
        for (name, pts) in [("cpu", &self.cpu), ("gpu", &self.gpu)] {
            if pts.len() != POINT_COUNT {
                return Err(format!("{name}: {POINT_COUNT} nokta gerekli, {} var", pts.len()));
            }
            for (i, p) in pts.iter().enumerate() {
                if !(MIN_TEMP..=MAX_TEMP).contains(&p.0) {
                    return Err(format!("{name}[{i}]: sıcaklık {MIN_TEMP}–{MAX_TEMP} olmalı"));
                }
                if p.1 > 100 {
                    return Err(format!("{name}[{i}]: yüzde 100'ü geçemez"));
                }
                if i > 0 && p.0 <= pts[i - 1].0 {
                    return Err(format!("{name}[{i}]: sıcaklıklar artan olmalı"));
                }
                // Sıcaklık artarken fan hızı düşmemeli: aksi halde en sıcak noktada fan yavaşlar.
                if i > 0 && p.1 < pts[i - 1].1 {
                    return Err(format!("{name}[{i}]: fan yüzdesi sıcaklıkla birlikte azalamaz"));
                }
            }
        }
        Ok(())
    }

    /// Doğrusal enterpolasyon; ilk noktanın altı ve son noktanın üstü sabit.
    pub fn evaluate(points: &[Point], temp: i32) -> u8 {
        let first = points[0];
        let last = points[points.len() - 1];
        if temp <= first.0 as i32 { return first.1; }
        if temp >= last.0 as i32 { return last.1; }
        for w in points.windows(2) {
            let (a, b) = (w[0], w[1]);
            if temp < b.0 as i32 {
                let span = b.0 as i32 - a.0 as i32;
                let off = temp - a.0 as i32;
                let v = a.1 as i32 + (b.1 as i32 - a.1 as i32) * off / span;
                return v.clamp(0, 100) as u8;
            }
        }
        last.1
    }
}

/// Eğriyi uygular: rampa, alt sınır, acil durum ve değişim eşiği.
pub struct Controller {
    curve: FanCurve,
    last: Option<(i32, i32)>,
    written: Option<(i32, i32)>,
    in_emergency: bool,
}

/// Hesaplanan karar.
#[derive(Debug, PartialEq, Eq)]
pub struct Decision {
    pub cpu: u8,
    pub gpu: u8,
    pub emergency: bool,
    /// Donanıma yazılmalı mı (değişim eşiğini aştı mı).
    pub write: bool,
}

impl Controller {
    pub fn new(curve: FanCurve) -> Result<Self, String> {
        curve.validate()?;
        Ok(Self { curve, last: None, written: None, in_emergency: false })
    }

    /// `None` = sensör okunamadı.
    pub fn step(&mut self, cpu_temp: Option<i32>, gpu_temp: Option<i32>) -> Decision {
        // 0 veya makul olmayan okuma = bilinmiyor
        let valid = |t: Option<i32>| t.filter(|v| (10..=125).contains(v));
        let (cpu_t, gpu_t) = (valid(cpu_temp), valid(gpu_temp));

        let emergency = emergency_with_hysteresis(self.in_emergency, cpu_t, gpu_t);
        self.in_emergency = emergency;

        let (mut cpu_target, mut gpu_target) = if emergency {
            (100, 100)
        } else if self.curve.shared_temp {
            let shared = match (cpu_t, gpu_t) {
                (None, _) => UNKNOWN_TEMP_PERCENT, // CPU okunamıyorsa (GPU uyurken zaten None olur ama CPU olmaz) güvenli taraf
                (c, g) => FanCurve::evaluate(&self.curve.cpu, c.unwrap_or(0).max(g.unwrap_or(0))),
            };
            (shared as i32, shared as i32)
        } else {
            let c = cpu_t.map_or(UNKNOWN_TEMP_PERCENT, |t| FanCurve::evaluate(&self.curve.cpu, t));
            let g = gpu_t.map_or(c, |t| FanCurve::evaluate(&self.curve.gpu, t));
            (c as i32, g as i32)
        };
        cpu_target = cpu_target.max(MIN_PERCENT as i32);
        gpu_target = gpu_target.max(MIN_PERCENT as i32);

        let (cpu, gpu) = if emergency {
            (100, 100) // acil durumda rampa yok
        } else {
            let prev = self.last;
            (ramp(prev.map(|p| p.0), cpu_target), ramp(prev.map(|p| p.1), gpu_target))
        };
        self.last = Some((cpu, gpu));

        let write = match self.written {
            None => true,
            Some((wc, wg)) => emergency
                || (cpu - wc).abs() >= MIN_CHANGE_TO_WRITE
                || (gpu - wg).abs() >= MIN_CHANGE_TO_WRITE,
        };
        if write { self.written = Some((cpu, gpu)); }
        Decision { cpu: cpu as u8, gpu: gpu as u8, emergency, write }
    }
}

fn ramp(current: Option<i32>, target: i32) -> i32 {
    match current {
        None => target,
        Some(c) if target > c => target.min(c + RAMP_UP),
        Some(c) => target.max(c - RAMP_DOWN),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_valid() {
        for p in [Preset::Silent, Preset::Balanced, Preset::Turbo] {
            FanCurve::preset(p).validate().unwrap();
        }
    }

    #[test]
    fn interpolation() {
        let c = FanCurve::preset(Preset::Balanced);
        assert_eq!(FanCurve::evaluate(&c.cpu, 30), 25); // alt sınır sabit
        assert_eq!(FanCurve::evaluate(&c.cpu, 45), 27); // 40→25, 50→30
        assert_eq!(FanCurve::evaluate(&c.cpu, 120), 100);
    }

    #[test]
    fn floor_applies() {
        let mut c = Controller::new(FanCurve { cpu: points([0; 8]), gpu: points([0; 8]), shared_temp: true }).unwrap();
        let d = c.step(Some(45), Some(40));
        assert_eq!((d.cpu, d.gpu), (MIN_PERCENT, MIN_PERCENT));
    }

    #[test]
    fn emergency_forces_full_speed_without_ramp() {
        let mut c = Controller::new(FanCurve::preset(Preset::Silent)).unwrap();
        c.step(Some(45), Some(45));
        let d = c.step(Some(91), Some(50));
        assert!(d.emergency && d.write);
        assert_eq!((d.cpu, d.gpu), (100, 100));
    }

    #[test]
    fn emergency_has_hysteresis() {
        let mut c = Controller::new(FanCurve::preset(Preset::Silent)).unwrap();
        assert!(c.step(Some(90), Some(50)).emergency);
        assert!(c.step(Some(88), Some(50)).emergency, "89-88 °C'de acil durum sürmeli");
        assert!(!c.step(Some(84), Some(50)).emergency, "85 altına inince çıkmalı");
    }

    #[test]
    fn shared_mode_cpu_sensor_loss_goes_full() {
        let mut c = Controller::new(FanCurve { cpu: points([0; 8]), gpu: points([0; 8]), shared_temp: true }).unwrap();
        let d = c.step(None, Some(40));
        assert_eq!((d.cpu, d.gpu), (100, 100));
    }

    #[test]
    fn unknown_sensors_go_full() {
        let mut c = Controller::new(FanCurve::preset(Preset::Balanced)).unwrap();
        let d = c.step(None, None);
        assert_eq!((d.cpu, d.gpu), (100, 100));
        let d = c.step(Some(0), Some(0)); // 0 = okunamadı, güvenli tarafta kal
        assert_eq!(d.cpu, 100);
    }

    #[test]
    fn ramps_up_fast_down_slow() {
        let mut c = Controller::new(FanCurve::preset(Preset::Balanced)).unwrap();
        assert_eq!(c.step(Some(40), Some(40)).cpu, 25);
        assert_eq!(c.step(Some(80), Some(40)).cpu, 35); // hedef 82, +10 ile sınırlı
        assert_eq!(c.step(Some(40), Some(40)).cpu, 32); // -3
    }

    #[test]
    fn small_changes_not_written() {
        let mut c = Controller::new(FanCurve::preset(Preset::Balanced)).unwrap();
        assert!(c.step(Some(40), Some(40)).write);
        assert!(!c.step(Some(40), Some(40)).write);
    }

    #[test]
    fn decreasing_percent_rejected() {
        let mut bad = FanCurve::preset(Preset::Balanced);
        bad.cpu[4].1 = 90; // 70 °C'de %90, sonraki 75 °C'de %75
        assert!(bad.validate().is_err());
    }

    #[test]
    fn invalid_curve_rejected() {
        let mut bad = FanCurve::preset(Preset::Balanced);
        bad.cpu[3].0 = 40; // artan değil
        assert!(bad.validate().is_err());
    }
}
