//! Ayarlar > Hakkında için sabit sistem özellikleri (GPL-3.0-or-later). Salt okunur, yönetici hakkı istemez.
use serde::Serialize;

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct Spec { pub k: String, pub v: String }

fn add(out: &mut Vec<Spec>, k: &str, v: String) {
    let v = v.split_whitespace().collect::<Vec<_>>().join(" ");
    if !v.is_empty() { out.push(Spec { k: k.into(), v }); }
}

#[cfg(not(windows))]
pub fn collect() -> Vec<Spec> {
    let i = crate::info::collect();
    let mut out = Vec::new();
    add(&mut out, "Cihaz", format!("{} {}", i.vendor, i.model));
    add(&mut out, "Anakart", i.board);
    add(&mut out, "İşlemci", clean_cpu(&i.cpu_name));
    add(&mut out, "Bellek", format!("{:.0} GB", i.ram_total_gb));
    if let Some(g) = i.gpu { add(&mut out, "Ekran kartı", g.name); }
    add(&mut out, "Disk", format!("{:.0} GB", i.disk_total_gb));
    out
}

#[cfg(windows)]
pub fn collect() -> Vec<Spec> {
    use crate::win;
    let mut out = Vec::new();
    let (vendor, model, board) = win::dmi();
    add(&mut out, "Cihaz", format!("{} {model}", vendor.replace(" BILGISAYAR SISTEMLERI", "")));
    let (p, e, t) = win::core_counts();
    add(&mut out, "İşlemci", clean_cpu(&win::cpu_name()));
    add(&mut out, "Çekirdek", match (p, e) {
        (0, 0) => String::new(),
        (p, 0) => format!("{p}, {t} iş parçacığı"),
        (p, e) => format!("{} ({p} P + {e} E), {t} iş parçacığı", p + e),
    });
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

    #[cfg(windows)]
    #[test]
    fn prints_this_machine() {
        let v = collect();
        for s in &v { println!("{}: {}", s.k, s.v); }
        assert!(v.iter().any(|s| s.k == "İşlemci"));
    }
}
