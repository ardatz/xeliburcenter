//! Windows'ta Intel işlemci paket güç limitleri (PL1/PL2) — PawnIO IntelMSR modülü (GPL-3.0-or-later).
//! MSR 0x610 (PKG_POWER_LIMIT) okunur/yazılır; MCHBAR+0x59A0 (aynı limitlerin MMIO kopyası) yalnız okunur.
//! Etkin limit ikisinin küçüğüdür: MMIO kopyası MSR'dan düşükse MSR'ı yükseltmek işe yaramaz.
use crate::pawn::Pawn;
use windows::core::s;

const MSR_RAPL_POWER_UNIT: u64 = 0x606;
const MSR_PKG_POWER_LIMIT: u64 = 0x610;
const MSR_PKG_ENERGY_STATUS: u64 = 0x611;
const MSR_PKG_POWER_INFO: u64 = 0x614;
const MCHBAR_PKG_POWER_LIMIT: u64 = 0x59A0;

/// Güvenlik sınırları (Linux sürümüyle aynı): PL1 ≤ 115 W, PL2 ≤ 140 W; tuhaf düşük değerlere de izin yok.
pub const ABS_MAX_PL1_W: u32 = 115;
pub const ABS_MAX_PL2_W: u32 = 140;
pub const ABS_MIN_W: u32 = 10;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PowerLimit {
    pub pl1_w: f64,
    pub pl1_on: bool,
    pub pl1_tau_s: f64,
    pub pl2_w: f64,
    pub pl2_on: bool,
    pub locked: bool,
}

pub struct Rapl {
    msr: Pawn,
    mchbar: Option<Pawn>,
    /// 1 birim = 1/2^pu W
    power_unit: f64,
    time_unit: f64,
    energy_unit: f64,
}

fn decode(raw: u64, pu: f64, tu: f64) -> PowerLimit {
    let tau = |bits: u64| {
        let y = (bits & 0x1F) as i32;
        let z = ((bits >> 5) & 0x3) as f64;
        2f64.powi(y) * (1.0 + z / 4.0) * tu
    };
    PowerLimit {
        pl1_w: (raw & 0x7FFF) as f64 * pu,
        pl1_on: raw & (1 << 15) != 0,
        pl1_tau_s: tau((raw >> 17) & 0x7F),
        pl2_w: ((raw >> 32) & 0x7FFF) as f64 * pu,
        pl2_on: raw & (1 << 47) != 0,
        locked: raw & (1 << 63) != 0,
    }
}

impl Rapl {
    pub fn open() -> Result<Self, String> {
        let msr = Pawn::open("IntelMSR.bin")?;
        let u = msr.exec(s!("ioctl_read_msr"), &[MSR_RAPL_POWER_UNIT], 1)?.first().copied().ok_or("0x606 boş")?;
        let mchbar = Pawn::open("IntelMCHBAR.bin").ok();
        Ok(Self {
            msr,
            mchbar,
            power_unit: 1.0 / 2f64.powi((u & 0xF) as i32),
            energy_unit: 1.0 / 2f64.powi(((u >> 8) & 0x1F) as i32),
            time_unit: 1.0 / 2f64.powi(((u >> 16) & 0xF) as i32),
        })
    }

    fn rd(&self, msr: u64) -> Result<u64, String> {
        self.msr.exec(s!("ioctl_read_msr"), &[msr], 1)?.first().copied().ok_or(format!("{msr:#x} boş"))
    }

    pub fn raw_msr(&self) -> Result<u64, String> { self.rd(MSR_PKG_POWER_LIMIT) }
    pub fn msr_limit(&self) -> Result<PowerLimit, String> { Ok(decode(self.raw_msr()?, self.power_unit, self.time_unit)) }

    pub fn raw_mmio(&self) -> Option<u64> {
        self.mchbar.as_ref()?.exec(s!("ioctl_read_qword"), &[MCHBAR_PKG_POWER_LIMIT], 1).ok()?.first().copied()
    }
    pub fn mmio_limit(&self) -> Option<PowerLimit> { self.raw_mmio().map(|r| decode(r, self.power_unit, self.time_unit)) }

    /// PKG_POWER_INFO: (TDP W, en az W, en çok W); 0 olanlar None.
    pub fn power_info(&self) -> Result<(Option<f64>, Option<f64>, Option<f64>), String> {
        let r = self.rd(MSR_PKG_POWER_INFO)?;
        let w = |b: u64| { let v = (b & 0x7FFF) as f64 * self.power_unit; (v > 0.0).then_some(v) };
        Ok((w(r), w(r >> 16), w(r >> 32)))
    }

    /// Paket enerji sayacı (J, 32 bit sarar).
    pub fn energy_j(&self) -> Result<f64, String> {
        Ok((self.rd(MSR_PKG_ENERGY_STATUS)? & 0xFFFF_FFFF) as f64 * self.energy_unit)
    }
    pub fn energy_wrap_j(&self) -> f64 { 4294967296.0 * self.energy_unit }

    /// Yalnız PL1/PL2 değer alanlarını değiştirir; zaman pencereleri, kenetleme ve diğer bitler korunur.
    /// Kilitliyse (bit 63) ya da değerler sınır dışıysa reddeder. Yazdıktan sonra geri okuyup doğrular.
    pub fn set_limits(&self, pl1_w: u32, pl2_w: u32) -> Result<PowerLimit, String> {
        if !(ABS_MIN_W..=ABS_MAX_PL1_W).contains(&pl1_w) { return Err(format!("PL1 {pl1_w} W izinli aralıkta değil ({ABS_MIN_W}–{ABS_MAX_PL1_W})")); }
        if !(ABS_MIN_W..=ABS_MAX_PL2_W).contains(&pl2_w) { return Err(format!("PL2 {pl2_w} W izinli aralıkta değil ({ABS_MIN_W}–{ABS_MAX_PL2_W})")); }
        if pl2_w < pl1_w { return Err("PL2, PL1'den küçük olamaz".into()); }
        let raw = self.raw_msr()?;
        if raw & (1 << 63) != 0 { return Err("MSR 0x610 kilitli (BIOS)".into()); }
        let units = |w: u32| ((w as f64 / self.power_unit).round() as u64) & 0x7FFF;
        let new = (raw & !0x7FFF & !(0x7FFFu64 << 32)) | units(pl1_w) | (units(pl2_w) << 32) | (1 << 15) | (1 << 47);
        self.msr.exec(s!("ioctl_write_msr"), &[MSR_PKG_POWER_LIMIT, new], 0)?;
        let back = self.raw_msr()?;
        if back != new { return Err(format!("yazılan değer tutmadı (yazılan {new:#018x}, okunan {back:#018x})")); }
        Ok(decode(back, self.power_unit, self.time_unit))
    }

    /// Daha önce okunmuş ham değeri aynen geri yazar (ilk duruma dönüş).
    pub fn restore_raw(&self, raw: u64) -> Result<(), String> {
        if self.raw_msr()? & (1 << 63) != 0 { return Err("MSR 0x610 kilitli".into()); }
        self.msr.exec(s!("ioctl_write_msr"), &[MSR_PKG_POWER_LIMIT, raw & !(1 << 63)], 0).map(|_| ())
    }
}
