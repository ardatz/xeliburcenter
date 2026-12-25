//! Casper Excalibur ACPI-WMI arayüzü (`\_SB.GWMI`), `acpi_call` modülü üzerinden.
//! DSDT'den çıkarıldı (bkz. docs/acpi-notes.md). Root + `modprobe acpi_call` gerekir.
//!
//! Güvenlik: bu modül genel bir "yaz" fonksiyonu sunmaz. Okuma yalnızca bilinen alt komutlarla,
//! yazma yalnızca güç modu ile yapılır. MUX/ekran modu (0x0203) yalnızca okunur.
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::{Read, Write};

pub const CALL_PATH: &str = "/proc/acpi/call";

const CMD_READ: u16 = 0xFA00;
const CMD_WRITE: u16 = 0xFB00;
const SUB_TELEMETRY: u16 = 0x0200;
const SUB_DISPLAY: u16 = 0x0203;
const SUB_POWER: u16 = 0x0300;

#[derive(Debug)]
pub enum AcpiError {
    Io(std::io::Error),
    Call(String),
    Parse(String),
    Verify(String),
}

impl std::fmt::Display for AcpiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{CALL_PATH} açılamadı: {e} (root gerekli; `sudo modprobe acpi_call`)"),
            Self::Call(s) => write!(f, "ACPI çağrısı başarısız: {s}"),
            Self::Parse(s) => write!(f, "ACPI çıktısı çözülemedi: {s}"),
            Self::Verify(s) => write!(f, "{s}"),
        }
    }
}
impl std::error::Error for AcpiError {}
impl From<std::io::Error> for AcpiError {
    fn from(e: std::io::Error) -> Self { Self::Io(e) }
}

/// EC'nin güç modu. Değerler APMD register'ına yazılır.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PowerMode { Turbo = 0, Balanced = 1, Silent = 2 }

impl PowerMode {
    pub fn from_raw(v: u32) -> Option<Self> {
        match v { 0 => Some(Self::Turbo), 1 => Some(Self::Balanced), 2 => Some(Self::Silent), _ => None }
    }
}

impl std::str::FromStr for PowerMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_lowercase().as_str() {
            "turbo" => Ok(Self::Turbo),
            "balanced" | "dengeli" => Ok(Self::Balanced),
            "silent" | "sessiz" => Ok(Self::Silent),
            _ => Err(format!("bilinmeyen güç modu: {s} (turbo|balanced|silent)")),
        }
    }
}

/// 32 baytlık SMI tamponu: a0:u16 a1:u16 a2..a6:u32 (little-endian) + rezerve.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Smi {
    pub a0: u16, pub a1: u16,
    pub a2: u32, pub a3: u32, pub a4: u32, pub a5: u32, pub a6: u32,
}

impl Smi {
    pub fn pack(&self) -> [u8; 32] {
        let mut b = [0u8; 32];
        b[0..2].copy_from_slice(&self.a0.to_le_bytes());
        b[2..4].copy_from_slice(&self.a1.to_le_bytes());
        for (i, v) in [self.a2, self.a3, self.a4, self.a5, self.a6].iter().enumerate() {
            b[4 + i * 4..8 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        b
    }

    pub fn unpack(b: &[u8]) -> Self {
        let mut p = [0u8; 32];
        let n = b.len().min(32);
        p[..n].copy_from_slice(&b[..n]);
        let u16_at = |o: usize| u16::from_le_bytes([p[o], p[o + 1]]);
        let u32_at = |o: usize| u32::from_le_bytes([p[o], p[o + 1], p[o + 2], p[o + 3]]);
        Self { a0: u16_at(0), a1: u16_at(2), a2: u32_at(4), a3: u32_at(8), a4: u32_at(12), a5: u32_at(16), a6: u32_at(20) }
    }
}

/// `{0x00, 0xfa, ...}` biçimindeki acpi_call çıktısını bayt dizisine çevirir.
pub fn parse_buffer(s: &str) -> Result<Vec<u8>, AcpiError> {
    let t = s.trim().trim_matches('\0');
    if t.starts_with("Error") { return Err(AcpiError::Call(t.to_string())); }
    let inner = t.strip_prefix('{').and_then(|x| x.strip_suffix('}'))
        .ok_or_else(|| AcpiError::Parse(format!("{t:?}")))?;
    inner.split(',').map(|x| x.trim()).filter(|x| !x.is_empty())
        .map(|x| u8::from_str_radix(x.trim_start_matches("0x"), 16).map_err(|_| AcpiError::Parse(format!("{t:?}"))))
        .collect()
}

fn acpi_call(expr: &str) -> Result<String, AcpiError> {
    let mut f = OpenOptions::new().write(true).open(CALL_PATH)?;
    f.write_all(expr.as_bytes())?;
    drop(f);
    // acpi_call çıktıyı tek okumada verir; küçük tamponla okumak veriyi keser. Büyük tamponla oku.
    let mut buf = vec![0u8; 64 * 1024];
    let n = OpenOptions::new().read(true).open(CALL_PATH)?.read(&mut buf)?;
    let out = String::from_utf8_lossy(&buf[..n]);
    Ok(out.trim_matches(|c| c == '\0' || c == '\n' || c == ' ').to_string())
}

fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

/// WSAA ile komutu gönderir, WQAA ile sonuç tamponunu okur.
fn transact(smi: Smi) -> Result<Smi, AcpiError> {
    let r = acpi_call(&format!("\\_SB.GWMI.WSAA 0x0 b{}", hex(&smi.pack())))?;
    if r.starts_with("Error") { return Err(AcpiError::Call(r)); }
    let out = acpi_call("\\_SB.GWMI.WQAA 0x0")?;
    Ok(Smi::unpack(&parse_buffer(&out)?))
}

fn read(sub: u16) -> Result<Smi, AcpiError> {
    debug_assert!(matches!(sub, SUB_TELEMETRY | SUB_DISPLAY | SUB_POWER));
    transact(Smi { a0: CMD_READ, a1: sub, ..Default::default() })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EcTelemetry {
    pub cpu_temp_c: u32,
    pub gpu_temp_c: u32,
    pub cpu_fan_rpm: u32,
    pub gpu_fan_rpm: u32,
}

pub fn telemetry() -> Result<EcTelemetry, AcpiError> {
    let r = read(SUB_TELEMETRY)?;
    Ok(EcTelemetry { cpu_temp_c: r.a2, gpu_temp_c: r.a3, cpu_fan_rpm: r.a4, gpu_fan_rpm: r.a5 })
}

pub fn power_mode() -> Result<Option<PowerMode>, AcpiError> {
    Ok(PowerMode::from_raw(read(SUB_POWER)?.a2))
}

/// Güç modunu yazar ve geri okuyarak doğrular. EC'ye ve NVIDIA güç limitlerine (NPCF) etki eder.
pub fn set_power_mode(mode: PowerMode) -> Result<(), AcpiError> {
    transact(Smi { a0: CMD_WRITE, a1: SUB_POWER, a2: mode as u32, ..Default::default() })?;
    match power_mode()? {
        Some(m) if m == mode => Ok(()),
        other => Err(AcpiError::Verify(format!("güç modu yazıldı ama geri okuma {other:?} döndü, beklenen {mode:?}"))),
    }
}

/// MUX/ekran modu. SALT OKUNUR: ham değerler, anlamı doğrulanmadı.
#[derive(Debug, Clone, Serialize)]
pub struct DisplayMode {
    pub raw_mode: u32,
    pub gpio: u32,
}

pub fn display_mode() -> Result<DisplayMode, AcpiError> {
    let r = read(SUB_DISPLAY)?;
    Ok(DisplayMode { raw_mode: r.a2, gpio: r.a3 })
}


// ---- RGB klavye (0x0100) ----------------------------------------------------------------------
const SUB_LED: u16 = 0x0100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LedMode { Off = 0, Static = 1, Cycle = 2, Breathing = 3, Heartbeat = 4, ColorfulCycle = 6, Rainbow = 7 }

impl std::str::FromStr for LedMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_lowercase().as_str() {
            "off" => Ok(Self::Off),
            "static" | "sabit" => Ok(Self::Static),
            "cycle" => Ok(Self::Cycle),
            "breathing" | "nefes" => Ok(Self::Breathing),
            "heartbeat" | "kalp" => Ok(Self::Heartbeat),
            "colorful" | "colorfulcycle" => Ok(Self::ColorfulCycle),
            "rainbow" | "gokkusagi" => Ok(Self::Rainbow),
            _ => Err(format!("bilinmeyen mod: {s} (off|static|cycle|breathing|heartbeat|colorful|rainbow)")),
        }
    }
}

/// EC LED bölgeleri. Fiziksel eşleme E-Helper'dan: EC bölge 5 fiziksel olarak SOL (WASD),
/// bölge 3 SAĞ (numpad) taraftır.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Zone { All = 0, EcLeft = 3, Center = 4, EcRight = 5, AllKeyboard = 6 }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl std::str::FromStr for Rgb {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let h = s.trim_start_matches('#');
        if h.len() != 6 { return Err(format!("renk RRGGBB olmalı: {s}")); }
        let v = u32::from_str_radix(h, 16).map_err(|_| format!("geçersiz renk: {s}"))?;
        Ok(Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
    }
}

/// E-Helper'daki PackLedData ile aynı: [mod:4 parlaklık:4][R][G][B].
fn pack_led(mode: LedMode, brightness: u8, c: Rgb) -> u32 {
    let ma = ((mode as u32) << 4) | (brightness as u32 & 0x0F);
    (ma << 24) | ((c.0 as u32) << 16) | ((c.1 as u32) << 8) | c.2 as u32
}

// LED komutları platformdan bağımsız üretilir (`led_*` → SMI listesi); Linux acpi_call ile, Windows WMI ile gönderir.

fn led(zone: Zone, mode: LedMode, brightness: u8, c: Rgb) -> Smi {
    Smi { a0: CMD_WRITE, a1: SUB_LED, a2: zone as u32, a3: pack_led(mode, brightness, c), ..Default::default() }
}

fn all_zones_cmds(mode: LedMode, brightness: u8, c: Rgb) -> Vec<Smi> {
    // E-Helper: EC'nin güvenilir uyanması için master, tüm klavye ve tek tek bölgelere yazılır.
    [Zone::All, Zone::AllKeyboard, Zone::EcLeft, Zone::Center, Zone::EcRight].into_iter().map(|z| led(z, mode, brightness, c)).collect()
}

pub fn led_off() -> Vec<Smi> { all_zones_cmds(LedMode::Off, 0, Rgb(0, 0, 0)) }

/// Tüm klavye. `brightness`: 0 = kapalı, 1 = %50, 2 = %100.
pub fn led_keyboard(mode: LedMode, brightness: u8, c: Rgb) -> Result<Vec<Smi>, String> {
    if brightness > 2 { return Err("parlaklık 0–2 olmalı".into()); }
    if mode == LedMode::Off || brightness == 0 { return Ok(led_off()); }
    let mut v = Vec::new();
    // Animasyonlu modlara geçerken EC PWM'i önce sabit renkle uyandırılır (E-Helper davranışı).
    if matches!(mode, LedMode::Cycle | LedMode::Heartbeat | LedMode::ColorfulCycle | LedMode::Rainbow) {
        v.push(led(Zone::All, LedMode::Static, brightness, c));
        v.push(led(Zone::AllKeyboard, LedMode::Static, brightness, c));
    }
    v.extend(all_zones_cmds(mode, brightness, c));
    Ok(v)
}

/// Animasyon karesi: tüm klavyeyi tek yazımla sabit renge boyar (kare başına 1 SMI çağrısı).
pub fn led_frame(brightness: u8, c: Rgb) -> Smi { led(Zone::AllKeyboard, LedMode::Static, brightness.clamp(1, 2), c) }

/// Üç bölge: sol (WASD), orta, sağ (numpad); efekt her bölgeye ayrı yazılır.
pub fn led_zones(mode: LedMode, brightness: u8, left: Rgb, center: Rgb, right: Rgb) -> Result<Vec<Smi>, String> {
    if brightness > 2 { return Err("parlaklık 0–2 olmalı".into()); }
    if brightness == 0 || mode == LedMode::Off { return Ok(led_off()); }
    let mut v = Vec::new();
    // Animasyonlu modlarda EC PWM'i önce sabit renkle uyandır (tek renkli yoldaki gibi).
    if matches!(mode, LedMode::Cycle | LedMode::Heartbeat | LedMode::ColorfulCycle | LedMode::Rainbow) {
        v.push(led(Zone::EcRight, LedMode::Static, brightness, left));
        v.push(led(Zone::Center, LedMode::Static, brightness, center));
        v.push(led(Zone::EcLeft, LedMode::Static, brightness, right));
    }
    v.push(led(Zone::EcRight, mode, brightness, left));
    v.push(led(Zone::Center, mode, brightness, center));
    v.push(led(Zone::EcLeft, mode, brightness, right));
    Ok(v)
}

fn send_all(cmds: Vec<Smi>) -> Result<(), AcpiError> {
    for s in cmds { transact(s)?; }
    Ok(())
}

pub fn set_keyboard(mode: LedMode, brightness: u8, c: Rgb) -> Result<(), AcpiError> {
    send_all(led_keyboard(mode, brightness, c).map_err(AcpiError::Verify)?)
}

pub fn set_keyboard_frame(brightness: u8, c: Rgb) -> Result<(), AcpiError> {
    transact(led_frame(brightness, c)).map(|_| ())
}

pub fn set_keyboard_zones(mode: LedMode, brightness: u8, left: Rgb, center: Rgb, right: Rgb) -> Result<(), AcpiError> {
    send_all(led_zones(mode, brightness, left, center, right).map_err(AcpiError::Verify)?)
}

pub fn lights_off() -> Result<(), AcpiError> { send_all(led_off()) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_matches_known_read_request() {
        let b = Smi { a0: CMD_READ, a1: SUB_TELEMETRY, ..Default::default() }.pack();
        assert_eq!(&b[..4], &[0x00, 0xFA, 0x00, 0x02]);
        assert!(b[4..].iter().all(|&x| x == 0));
    }

    #[test]
    fn pack_write_power_mode() {
        let b = Smi { a0: CMD_WRITE, a1: SUB_POWER, a2: 2, ..Default::default() }.pack();
        assert_eq!(&b[..8], &[0x00, 0xFB, 0x00, 0x03, 0x02, 0, 0, 0]);
    }

    #[test]
    fn parses_real_telemetry_output() {
        // Bu makinede alınan gerçek çıktı
        let s = "{0x00, 0xfa, 0x00, 0x02, 0x49, 0x00, 0x00, 0x00, 0x48, 0x00, 0x00, 0x00, 0x61, 0x0b, 0x00, 0x00, 0xe9, 0x0a, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00}";
        let smi = Smi::unpack(&parse_buffer(s).unwrap());
        assert_eq!((smi.a0, smi.a1), (0xFA00, 0x0200));
        assert_eq!((smi.a2, smi.a3, smi.a4, smi.a5, smi.a6), (73, 72, 2913, 2793, 2));
    }

    #[test]
    fn errors_are_reported() {
        assert!(parse_buffer("Error: AE_NOT_FOUND").is_err());
        assert!(parse_buffer("0x2").is_err());
    }

    #[test]
    fn power_mode_mapping() {
        assert_eq!(PowerMode::from_raw(0), Some(PowerMode::Turbo));
        assert_eq!(PowerMode::from_raw(3), None);
    }

    #[test]
    fn led_packing_matches_ehelper() {
        // E-Helper: PackLedData(Static, 2, 255, 0, 0) = 0x12FF0000
        assert_eq!(pack_led(LedMode::Static, 2, Rgb(255, 0, 0)), 0x12FF_0000);
        let b = Smi { a0: CMD_WRITE, a1: SUB_LED, a2: 6, a3: pack_led(LedMode::Static, 2, Rgb(255, 0, 0)), ..Default::default() }.pack();
        // DSDT: bayt0=mavi, bayt1=yeşil, bayt2=kırmızı, bayt3=mod/parlaklık
        assert_eq!(&b[8..12], &[0x00, 0x00, 0xFF, 0x12]);
    }

    #[test]
    fn color_parsing() {
        assert_eq!("ff8000".parse::<Rgb>().unwrap(), Rgb(255, 128, 0));
        assert_eq!("#00ff00".parse::<Rgb>().unwrap(), Rgb(0, 255, 0));
        assert!("xyz".parse::<Rgb>().is_err());
    }
}
