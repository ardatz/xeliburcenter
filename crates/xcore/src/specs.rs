//! Ayarlar > Hakkında için sabit sistem özellikleri (GPL-3.0-or-later). Salt okunur, yönetici hakkı istemez.
use serde::Serialize;

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct Spec { pub k: String, pub v: String }

fn add(out: &mut Vec<Spec>, k: &str, v: String) {
    let v = v.split_whitespace().collect::<Vec<_>>().join(" ");
    if !v.is_empty() { out.push(Spec { k: k.into(), v }); }
}

// Linux: hepsi yönetici hakkı istemeyen kaynaklar; okunamayan satır gösterilmez.
#[cfg(not(windows))]
pub fn collect() -> Vec<Spec> {
    let i = crate::info::collect();
    let mut out = Vec::new();
    add(&mut out, "Cihaz", format!("{} {}", i.vendor.replace(" BILGISAYAR SISTEMLERI", ""), i.model));
    add(&mut out, "İşlemci", clean_cpu(&i.cpu_name));
    add(&mut out, "Çekirdek", core_text(cores()));
    let mem = parse_udev_memory(&read("/run/udev/data/+dmi:id"));
    add(&mut out, "Bellek", if mem.is_empty() { format!("{:.0} GB", i.ram_total_gb) } else { ram_text(&mem) });
    gpus(&mut out);
    add(&mut out, "Ekran", display());
    for d in disks() { add(&mut out, "Disk", d); }
    add(&mut out, "Anakart", i.board);
    add(&mut out, "BIOS", bios(&read("/sys/class/dmi/id/bios_version"), &read("/sys/class/dmi/id/bios_date")));
    add(&mut out, "İşletim sistemi", os());
    out
}

#[cfg(not(windows))]
fn read(p: impl AsRef<std::path::Path>) -> String { std::fs::read_to_string(p).unwrap_or_default().trim().to_string() }

/// (P çekirdek, E çekirdek, iş parçacığı). Melez olmayan işlemcide hepsi P sayılır.
#[cfg(not(windows))]
fn cores() -> (usize, usize, usize) {
    let (mut p, mut e, mut threads) = (std::collections::HashSet::new(), std::collections::HashSet::new(), 0);
    let atom = cpu_list(&read("/sys/devices/cpu_atom/cpus"));
    for n in cpu_list(&read("/sys/devices/system/cpu/online")) {
        let t = format!("/sys/devices/system/cpu/cpu{n}/topology");
        let id = (read(format!("{t}/physical_package_id")), read(format!("{t}/core_id")));
        threads += 1;
        if atom.contains(&n) { e.insert(id); } else { p.insert(id); }
    }
    (p.len(), e.len(), threads)
}

/// "0-7,10" → [0..=7, 10].
#[cfg_attr(windows, allow(dead_code))]
fn cpu_list(s: &str) -> Vec<usize> {
    s.split(',').filter_map(|r| {
        let (a, b) = r.trim().split_once('-').unwrap_or((r.trim(), r.trim()));
        Some(a.parse::<usize>().ok()?..=b.parse().ok()?)
    }).flatten().collect()
}

/// systemd'nin udev veritabanına yazdığı SMBIOS bellek yuvaları (DMI tablosunun kendisi yalnız root'a açık).
#[cfg_attr(windows, allow(dead_code))]
fn parse_udev_memory(s: &str) -> Vec<Mem> {
    let get = |i: usize, k: &str| {
        let key = format!("E:MEMORY_DEVICE_{i}_{k}=");
        s.lines().find_map(|l| l.strip_prefix(key.as_str()))
    };
    (0..16).filter_map(|i| {
        let mb = get(i, "SIZE")?.parse::<u64>().ok()? / 1048576;
        let kind = match get(i, "TYPE") { Some("DDR3") => "DDR3", Some("DDR4") => "DDR4", Some("DDR5") => "DDR5", Some("LPDDR4") => "LPDDR4", Some("LPDDR5") => "LPDDR5", _ => "" };
        let mts = get(i, "CONFIGURED_SPEED_MTS").or_else(|| get(i, "SPEED_MTS")).and_then(|v| v.parse().ok()).unwrap_or(0);
        (mb > 0).then_some(Mem { mb, kind, mts })
    }).collect()
}

#[cfg(not(windows))]
fn gpus(out: &mut Vec<Spec>) {
    let Ok(dir) = std::fs::read_dir("/sys/bus/pci/devices") else { return };
    let mut devs: Vec<_> = dir.flatten().map(|e| e.path()).filter(|p| read(p.join("class")).starts_with("0x03")).collect();
    devs.sort();
    for p in devs {
        let slot = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if read(p.join("vendor")) == "0x10de" {
            // /proc dosyası uyuyan kartı uyandırmadan adı verir.
            let info = read(format!("/proc/driver/nvidia/gpus/{slot}/information"));
            let name = info.lines().find_map(|l| l.strip_prefix("Model:")).map(str::trim).unwrap_or("NVIDIA");
            add(out, "Ekran kartı", name.replace("NVIDIA GeForce", "GeForce").replace(" Laptop GPU", " Laptop"));
            add(out, "NVIDIA sürücüsü", read("/sys/module/nvidia/version"));
        } else {
            let db = read(format!("/run/udev/data/+pci:{slot}"));
            let model = db.lines().find_map(|l| l.strip_prefix("E:ID_MODEL_FROM_DATABASE=")).unwrap_or("");
            let name = model.split_once('[').and_then(|(_, r)| r.split_once(']')).map_or(model, |x| x.0);
            let vendor = match read(p.join("vendor")).as_str() { "0x8086" => "Intel ", "0x1002" => "AMD ", _ => "" };
            if !name.is_empty() { add(out, "Ekran kartı", format!("{vendor}{name}")); }
        }
    }
}

/// Ana ekran: "1920 × 1080, 180 Hz". Plasma'da geçerli kipi kscreen verir; yoksa yalnız çözünürlük.
#[cfg(not(windows))]
fn display() -> String {
    let kscreen = std::process::Command::new("kscreen-doctor").arg("-j").output().ok()
        .filter(|o| o.status.success())
        .and_then(|o| parse_kscreen(&String::from_utf8_lossy(&o.stdout)));
    kscreen.unwrap_or_else(|| {
        let Ok(dir) = std::fs::read_dir("/sys/class/drm") else { return String::new() };
        let mut cons: Vec<_> = dir.flatten().map(|e| e.path()).filter(|p| read(p.join("enabled")) == "enabled").collect();
        cons.sort();
        cons.iter().find_map(|p| read(p.join("modes")).lines().next().map(|m| m.replace('x', " × "))).unwrap_or_default()
    })
}

#[cfg_attr(windows, allow(dead_code))]
fn parse_kscreen(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    // Açık ekranlar içinde önceliği en yüksek olan (1 = ana ekran).
    let o = v["outputs"].as_array()?.iter().filter(|o| o["enabled"] == true)
        .min_by_key(|o| o["priority"].as_u64().filter(|&p| p > 0).unwrap_or(u64::MAX))?;
    let m = o["modes"].as_array()?.iter().find(|m| m["id"] == o["currentModeId"])?;
    Some(format!("{} × {}, {:.0} Hz", m["size"]["width"].as_u64()?, m["size"]["height"].as_u64()?, m["refreshRate"].as_f64()?))
}

#[cfg(not(windows))]
fn disks() -> Vec<String> {
    let Ok(dir) = std::fs::read_dir("/sys/block") else { return Vec::new() };
    let mut names: Vec<_> = dir.flatten().map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| (n.starts_with("nvme") || n.starts_with("sd")) && read(format!("/sys/block/{n}/removable")) != "1")
        .collect();
    names.sort();
    names.iter().filter_map(|n| {
        let model = read(format!("/sys/block/{n}/device/model"));
        let bytes = read(format!("/sys/block/{n}/size")).parse::<u64>().ok()? * 512;
        (bytes > 0).then(|| disk_text(&model, bytes, if n.starts_with("nvme") { "NVMe" } else { "SATA" }))
    }).collect()
}

#[cfg_attr(windows, allow(dead_code))]
fn disk_text(model: &str, bytes: u64, bus: &str) -> String {
    let b = bytes as f64;
    let size = if b >= 9.5e11 { format!("{:.1} TB", b / 1e12).replace(".0 ", " ").replace('.', ",") } else { format!("{:.0} GB", b / 1e9) };
    format!("{model} · {size} {bus}")
}

/// Çekirdek tarihi "AA/GG/YYYY" biçimindedir.
#[cfg_attr(windows, allow(dead_code))]
fn bios(version: &str, date: &str) -> String {
    let p: Vec<&str> = date.split('/').collect();
    if version.is_empty() || p.len() != 3 { return version.into(); }
    format!("{version} ({}.{}.{})", p[1], p[0], p[2])
}

#[cfg(not(windows))]
fn os() -> String {
    let rel = read("/etc/os-release");
    let name = rel.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|v| v.trim_matches('"')).unwrap_or("Linux");
    format!("{name} ({})", read("/proc/sys/kernel/osrelease"))
}

#[cfg(windows)]
pub fn collect() -> Vec<Spec> {
    use crate::win;
    let mut out = Vec::new();
    let (vendor, model, board) = win::dmi();
    add(&mut out, "Cihaz", format!("{} {model}", vendor.replace(" BILGISAYAR SISTEMLERI", "")));
    let (p, e, t) = win::core_counts();
    add(&mut out, "İşlemci", clean_cpu(&win::cpu_name()));
    add(&mut out, "Çekirdek", core_text((p as usize, e as usize, t as usize)));
    add(&mut out, "Bellek", ram_text(&parse_memory(&win::smbios())));
    for g in win::gpus() {
        let vram = if g.vram > 0 { format!(" · {:.0} GB", g.vram as f64 / 1073741824.0) } else { String::new() };
        add(&mut out, "Ekran kartı", format!("{}{vram}", clean_cpu(&g.name).replace("NVIDIA GeForce", "GeForce").replace(" Laptop GPU", " Laptop")));
        if g.name.contains("NVIDIA") { add(&mut out, "NVIDIA sürücüsü", nvidia_version(&g.driver)); }
    }
    add(&mut out, "Ekran", win::display());
    for d in win::disks() { add(&mut out, "Disk", d); }
    add(&mut out, "Anakart", board);
    add(&mut out, "BIOS", win::bios());
    add(&mut out, "İşletim sistemi", win::os());
    out
}

fn core_text((p, e, t): (usize, usize, usize)) -> String {
    match (p, e) {
        (0, 0) => String::new(),
        (p, 0) => format!("{p}, {t} iş parçacığı"),
        (p, e) => format!("{} ({p} P + {e} E), {t} iş parçacığı", p + e),
    }
}

fn clean_cpu(s: &str) -> String { s.replace("(R)", "").replace("(TM)", "") }

/// "32.0.16.2124" → "621.24": NVIDIA sürümü son beş rakamdır.
#[cfg_attr(not(windows), allow(dead_code))]
fn nvidia_version(s: &str) -> String {
    let d: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    if d.len() < 5 { return s.into(); }
    let d = &d[d.len() - 5..];
    format!("{}.{}", &d[..3], &d[3..])
}

#[derive(Debug, PartialEq, Clone)]
struct Mem { mb: u64, kind: &'static str, mts: u16 }

/// SMBIOS tablosundaki dolu bellek yuvaları (tür 17).
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_memory(t: &[u8]) -> Vec<Mem> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 4 <= t.len() {
        let (ty, len) = (t[i], t[i + 1] as usize);
        if len < 4 || i + len > t.len() { break; }
        let s = &t[i..i + len];
        let w = |o: usize| s.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
        if ty == 17 {
            let mb = match w(0x0C) {
                0 | 0xFFFF => 0,
                0x7FFF => s.get(0x1C..0x20).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64 & 0x7FFF_FFFF).unwrap_or(0),
                n if n & 0x8000 != 0 => (n & 0x7FFF) as u64 / 1024,
                n => n as u64,
            };
            let kind = match s.get(0x12) {
                Some(0x18) => "DDR3", Some(0x1A) => "DDR4", Some(0x1E) => "LPDDR4", Some(0x22) => "DDR5", Some(0x23) => "LPDDR5", _ => "",
            };
            let mts = match w(0x20) { 0 | 0xFFFF => w(0x15), n => n };
            if mb > 0 { out.push(Mem { mb, kind, mts }); }
        }
        if ty == 127 { break; }
        // Yapıdan sonra metinler gelir; çift sıfırla biter.
        let mut j = i + len;
        while j + 1 < t.len() && (t[j] != 0 || t[j + 1] != 0) { j += 1; }
        i = j + 2;
    }
    out
}

#[cfg_attr(not(windows), allow(dead_code))]
fn ram_text(m: &[Mem]) -> String {
    let Some(a) = m.first() else { return String::new() };
    let total: u64 = m.iter().map(|x| x.mb).sum::<u64>() / 1024;
    let sticks = if m.iter().all(|x| x.mb == a.mb) { format!("{} × {} GB", m.len(), a.mb / 1024) }
        else { m.iter().map(|x| format!("{} GB", x.mb / 1024)).collect::<Vec<_>>().join(" + ") };
    let speed = if a.mts > 0 { format!(" {} MT/s", a.mts) } else { String::new() };
    format!("{total} GB {}{speed} ({sticks})", a.kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvidia_driver_number() {
        assert_eq!(nvidia_version("32.0.16.2124"), "621.24");
        assert_eq!(nvidia_version("1.2"), "1.2");
    }

    #[test]
    fn memory_from_smbios() {
        let mut s = vec![0u8; 0x22];
        s[0] = 17; s[1] = 0x22;
        s[0x0C..0x0E].copy_from_slice(&16384u16.to_le_bytes());
        s[0x12] = 0x1A;
        s[0x20..0x22].copy_from_slice(&3200u16.to_le_bytes());
        let mut empty = s.clone();
        empty[0x0C..0x0E].copy_from_slice(&[0, 0]);
        let mut t = Vec::new();
        for (x, txt) in [(&s, &b"A1\0B\0\0"[..]), (&empty, &b"\0\0"[..]), (&s, &b"A2\0\0"[..])] { t.extend(x); t.extend(txt); }
        t.extend([127, 4, 0, 0, 0, 0]);
        assert_eq!(ram_text(&parse_memory(&t)), "32 GB DDR4 3200 MT/s (2 × 16 GB)");
        assert!(parse_memory(&t[..20]).is_empty()); // kesik tablo çökertmesin
    }

    #[test]
    fn linux_sources() {
        assert_eq!(cpu_list("0-2,5"), vec![0, 1, 2, 5]);
        let db = "E:MEMORY_DEVICE_0_SIZE=17179869184\nE:MEMORY_DEVICE_0_TYPE=DDR4\nE:MEMORY_DEVICE_0_SPEED_MTS=3200\nE:MEMORY_DEVICE_2_SIZE=17179869184\nE:MEMORY_DEVICE_2_TYPE=DDR4\nE:MEMORY_DEVICE_2_CONFIGURED_SPEED_MTS=3200\n";
        assert_eq!(ram_text(&parse_udev_memory(db)), "32 GB DDR4 3200 MT/s (2 × 16 GB)");
        assert_eq!(bios("CQ111", "04/17/2023"), "CQ111 (17.04.2023)");
        assert_eq!(disk_text("X", 1_000_204_886_016, "NVMe"), "X · 1 TB NVMe");
        let j = r#"{"outputs":[{"enabled":false,"priority":0},{"enabled":true,"priority":1,"currentModeId":"4","modes":[{"id":"4","size":{"width":1920,"height":1080},"refreshRate":179.98}]}]}"#;
        assert_eq!(parse_kscreen(j).as_deref(), Some("1920 × 1080, 180 Hz"));
    }

    #[test]
    fn prints_this_machine() {
        let v = collect();
        for s in &v { println!("{}: {}", s.k, s.v); }
        assert!(v.iter().any(|s| s.k == "İşlemci"));
    }
}
