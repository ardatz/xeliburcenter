//! Batarya durumu ve sağlığı (`/sys/class/power_supply/BAT*`). Yalnızca okur, root gerekmez.
use serde::Serialize;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Battery {
    /// "Charging", "Discharging", "Not charging", "Full" ...
    pub status: String,
    pub percent: Option<u32>,
    /// Tam şarj kapasitesi / fabrika tasarım kapasitesi (%). 100'ün üstü ölçüm gürültüsüdür, 100'e kırpılır.
    pub health_percent: Option<f64>,
    pub full_mah: Option<u32>,
    pub design_mah: Option<u32>,
    /// Anlık güç (W, her zaman pozitif); yön `status` ile anlaşılır.
    pub power_w: Option<f64>,
    pub voltage_v: Option<f64>,
    /// EC çoğu cihazda 0 bildirir; 0 ise `None` döner (bilinmiyor).
    pub cycles: Option<u32>,
}

fn num(get: &dyn Fn(&str) -> Option<String>, k: &str) -> Option<f64> {
    get(k)?.trim().parse::<f64>().ok()
}

/// Sysfs değerlerinden `Battery` üretir (test edilebilsin diye okuma işlevi dışarıdan gelir).
pub fn from_values(get: &dyn Fn(&str) -> Option<String>) -> Option<Battery> {
    let status = get("status")?.trim().to_string();
    // Cihaz "charge_*" (µAh) veya "energy_*" (µWh) bildirir; oran aynı çıkar.
    let (full, design, unit_mah) = match (num(get, "charge_full"), num(get, "charge_full_design")) {
        (Some(f), Some(d)) => (Some(f), Some(d), true),
        _ => (num(get, "energy_full"), num(get, "energy_full_design"), false),
    };
    let health = match (full, design) {
        (Some(f), Some(d)) if d > 0.0 && f > 0.0 => Some((f / d * 100.0).min(100.0)),
        _ => None,
    };
    let voltage_v = num(get, "voltage_now").map(|v| v / 1e6).filter(|v| *v > 0.0);
    let power_w = num(get, "power_now").map(|p| p / 1e6)
        .or_else(|| match (num(get, "current_now"), voltage_v) {
            (Some(c), Some(v)) => Some(c / 1e6 * v),
            _ => None,
        })
        .map(f64::abs);
    let mah = |v: Option<f64>| if unit_mah { v.map(|x| (x / 1000.0).round() as u32) } else { None };
    Some(Battery {
        status,
        percent: num(get, "capacity").map(|c| c as u32),
        health_percent: health.map(|h| (h * 10.0).round() / 10.0),
        full_mah: mah(full),
        design_mah: mah(design),
        power_w: power_w.map(|p| (p * 10.0).round() / 10.0),
        voltage_v,
        cycles: num(get, "cycle_count").map(|c| c as u32).filter(|c| *c > 0),
    })
}

#[cfg(windows)]
pub fn read() -> Option<Battery> { crate::win::battery() }

#[cfg(not(windows))]
pub fn read() -> Option<Battery> {
    let dir = fs::read_dir("/sys/class/power_supply").ok()?.flatten().map(|e| e.path()).find(|p| {
        p.file_name().map_or(false, |n| n.to_string_lossy().starts_with("BAT"))
            && fs::read_to_string(p.join("type")).map_or(false, |t| t.trim() == "Battery")
    })?;
    from_values(&|k| fs::read_to_string(Path::new(&dir).join(k)).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn parse(pairs: &[(&str, &str)]) -> Option<Battery> {
        let m: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        from_values(&|k| m.get(k).cloned())
    }

    #[test]
    fn real_excalibur_values() {
        let b = parse(&[("status", "Not charging\n"), ("capacity", "96\n"), ("charge_full", "3171000"),
            ("charge_full_design", "4170000"), ("voltage_now", "16538000"), ("current_now", "0"), ("cycle_count", "0")]).unwrap();
        assert_eq!(b.percent, Some(96));
        assert_eq!(b.health_percent, Some(76.0));
        assert_eq!((b.full_mah, b.design_mah), (Some(3171), Some(4170)));
        assert_eq!(b.power_w, Some(0.0));
        assert_eq!(b.cycles, None, "0 döngü = bilinmiyor");
    }

    #[test]
    fn power_from_current_and_voltage_and_energy_units() {
        let b = parse(&[("status", "Discharging"), ("capacity", "50"), ("energy_full", "40000000"),
            ("energy_full_design", "50000000"), ("voltage_now", "15000000"), ("current_now", "-1000000"), ("cycle_count", "212")]).unwrap();
        assert_eq!(b.power_w, Some(15.0));
        assert_eq!(b.health_percent, Some(80.0));
        assert_eq!(b.full_mah, None);
        assert_eq!(b.cycles, Some(212));
    }

    #[test]
    fn health_is_capped_and_missing_is_none() {
        let b = parse(&[("status", "Full"), ("charge_full", "5000000"), ("charge_full_design", "4000000")]).unwrap();
        assert_eq!(b.health_percent, Some(100.0));
        assert!(parse(&[("capacity", "50")]).is_none());
        assert_eq!(parse(&[("status", "Full")]).unwrap().health_percent, None);
    }
}
