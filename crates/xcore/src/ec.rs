//! EC erişimi: varsa kendi modülümüzün `/dev/xeliburcenter_ec` aygıtı (deb/rpm ile gelir), yoksa `ec_sys`
//! modülünün `/sys/kernel/debug/ec/ec0/io` dosyası (yazma için `write_support=1`). İkisi de root ister.
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};

pub const DEV_PATH: &str = "/dev/xeliburcenter_ec";
pub const IO_PATH: &str = "/sys/kernel/debug/ec/ec0/io";

fn path() -> &'static str {
    if std::path::Path::new(DEV_PATH).exists() { DEV_PATH } else { IO_PATH }
}

pub const CPU_FAN_TARGET: u8 = 0x2C;
pub const GPU_FAN_TARGET: u8 = 0x2D;
pub const CPU_FAN_APPLIED: u8 = 0x2E;
pub const GPU_FAN_APPLIED: u8 = 0x2F;
pub const EC_VERSION_START: u8 = 0xFA;
pub const EC_VERSION_LEN: usize = 6;
/// EC otomatik fan modu.
pub const AUTO: u8 = 0xFF;

#[derive(Debug)]
pub enum EcError {
    Io(std::io::Error),
    InvalidTarget(String),
}

impl std::fmt::Display for EcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EcError::Io(e) => write!(f, "EC erişim hatası: {e} (root gerekli; `xeliburcenter_ec` ya da `ec_sys write_support=1` modülü yüklü olmalı)"),
            EcError::InvalidTarget(s) => write!(f, "{s}"),
        }
    }
}
impl std::error::Error for EcError {}
impl From<std::io::Error> for EcError {
    fn from(e: std::io::Error) -> Self { EcError::Io(e) }
}

pub struct Ec {
    file: File,
    writable: bool,
}

impl Ec {
    pub fn open_read() -> Result<Self, EcError> {
        Ok(Self { file: File::open(path())?, writable: false })
    }

    pub fn open_write() -> Result<Self, EcError> {
        let file = OpenOptions::new().read(true).write(true).open(path())?;
        Ok(Self { file, writable: true })
    }

    pub fn read(&mut self, reg: u8) -> Result<u8, EcError> {
        self.file.seek(SeekFrom::Start(reg as u64))?;
        let mut b = [0u8; 1];
        self.file.read_exact(&mut b)?;
        Ok(b[0])
    }

    /// Yalnızca fan hedef register'ları (0x2C/0x2D) ve 0–100 ya da 0xFF kabul edilir.
    pub fn write_fan_target(&mut self, reg: u8, value: u8) -> Result<(), EcError> {
        if !matches!(reg, CPU_FAN_TARGET | GPU_FAN_TARGET) {
            return Err(EcError::InvalidTarget(format!("0x{reg:02X} bir fan hedefi değil")));
        }
        if value > 100 && value != AUTO {
            return Err(EcError::InvalidTarget(format!("fan hedefi 0–100 ya da 0xFF olmalı, gelen {value}")));
        }
        if !self.writable {
            return Err(EcError::InvalidTarget("EC salt okunur açıldı".into()));
        }
        self.file.seek(SeekFrom::Start(reg as u64))?;
        self.file.write_all(&[value])?;
        self.file.flush()?;
        Ok(())
    }

    pub fn set_fans(&mut self, cpu: u8, gpu: u8) -> Result<(), EcError> {
        self.write_fan_target(CPU_FAN_TARGET, cpu)?;
        self.write_fan_target(GPU_FAN_TARGET, gpu)
    }

    pub fn reset_fans_auto(&mut self) -> Result<(), EcError> {
        self.set_fans(AUTO, AUTO)
    }

    /// EC sürüm metni (örn. "P003K0"); geçersizse None.
    pub fn version(&mut self) -> Option<String> {
        let mut s = String::new();
        for i in 0..EC_VERSION_LEN {
            let c = self.read(EC_VERSION_START + i as u8).ok()? as char;
            if !(c.is_ascii_digit() || c.is_ascii_uppercase()) { return None; }
            s.push(c);
        }
        Some(s)
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct FanRegisters {
    pub ec_version: Option<String>,
    pub cpu_target: u8,
    pub gpu_target: u8,
    pub cpu_applied: u8,
    pub gpu_applied: u8,
}

pub fn read_fan_registers() -> Result<FanRegisters, EcError> {
    let mut ec = Ec::open_read()?;
    Ok(FanRegisters {
        ec_version: ec.version(),
        cpu_target: ec.read(CPU_FAN_TARGET)?,
        gpu_target: ec.read(GPU_FAN_TARGET)?,
        cpu_applied: ec.read(CPU_FAN_APPLIED)?,
        gpu_applied: ec.read(GPU_FAN_APPLIED)?,
    })
}
