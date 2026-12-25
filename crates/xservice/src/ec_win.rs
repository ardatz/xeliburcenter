//! Windows'ta EC'ye PawnIO (LpcACPIEC modülü) üzerinden erişim (GPL-3.0-or-later).
//! Protokol ve register'lar E-Helper'dan (GPL-3.0, Hardware/Casper/EcFanDriver.cs); o da ExcaliburReimagined'ı (MIT) izler.
//! PawnIO sürücüsü ile yalnız IOCTL arayüzü üzerinden (PawnIOLib.dll) konuşulur.
//!
//! Yazma yalnız iki fan hedefi register'ına (0x2C, 0x2D) ve yalnız 0–100 ya da 0xFF (EC otomatiği) değerine izinlidir.
use crate::pawn::Pawn;
use std::time::{Duration, Instant};
use windows::core::{s, w};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CreateMutexExW, ReleaseMutex, WaitForSingleObject, MUTEX_MODIFY_STATE, SYNCHRONIZATION_SYNCHRONIZE,
};

const DATA: u64 = 0x62;
const CMD: u64 = 0x66;
const OBF: u8 = 0x01;
const IBF: u8 = 0x02;
/// EC'nin işletim sistemine bildireceği olay var (Windows birazdan sorgulayacak).
const SCI_EVT: u8 = 0x20;
const EC_READ: u8 = 0x80;
const EC_WRITE: u8 = 0x81;

pub const CPU_FAN_TARGET: u8 = 0x2C;
pub const GPU_FAN_TARGET: u8 = 0x2D;
pub const CPU_FAN_APPLIED: u8 = 0x2E;
pub const GPU_FAN_APPLIED: u8 = 0x2F;
pub const AUTO: u8 = 0xFF;

pub struct Ec {
    pawn: Pawn,
    mutex: HANDLE,
}

// Mutex tutamağı süreç geneli; Ec, Service'in Mutex'i arkasında kullanılır.
unsafe impl Send for Ec {}

impl Ec {
    pub fn open() -> Result<Self, String> {
        let pawn = Pawn::open("LpcACPIEC.bin")?;
        // Diğer EC araçlarıyla ortak kilit (\BaseNamedObjects\Access_EC).
        // Yalnız bekleme + bırakma yetkisi iste: kilidi başka bir hesap (ör. SYSTEM olarak çalışan servis ya da
        // başka bir EC aracı) oluşturduysa tam yetki istemek "erişim engellendi" verir.
        let access = SYNCHRONIZATION_SYNCHRONIZE.0 | MUTEX_MODIFY_STATE.0;
        let mutex = unsafe { CreateMutexExW(None, w!("Global\\Access_EC"), 0, access) }.map_err(|e| format!("Access_EC: {e}"))?;
        Ok(Self { pawn, mutex })
    }

    fn inb(&self, port: u64) -> Result<u8, String> {
        self.pawn.exec(s!("ioctl_pio_read"), &[port], 1)?.first().map(|v| *v as u8).ok_or("EC okuma boş".into())
    }
    fn outb(&self, port: u64, v: u8) -> Result<(), String> { self.pawn.exec(s!("ioctl_pio_write"), &[port, v as u64], 0).map(|_| ()) }

    fn wait(&self, flag: u8, set: bool) -> Result<(), String> {
        let end = Instant::now() + Duration::from_millis(100);
        while Instant::now() < end {
            if ((self.inb(CMD)? & flag) != 0) == set { return Ok(()); }
            std::hint::spin_loop();
        }
        Err(format!("EC durum biti {flag:#04X} zaman aşımı"))
    }

    /// Windows'un EC sürücüsü (acpi.sys) aynı portları kullanır ama Access_EC kilidini almaz. Çıktı tamponunda bayt
    /// varsa büyük olasılıkla onundur: okuyup almak onu zaman aşımına düşürür (ACPI olayı 13), BIOS yöntemlerini
    /// kilitleyebilir. Bu yüzden EC boşalana dek beklenir; bayt 500 ms sahipsiz kalırsa ancak o zaman atılır.
    fn wait_idle(&self) {
        let end = Instant::now() + Duration::from_millis(500);
        let mut idle = 0;
        while Instant::now() < end {
            match self.inb(CMD) {
                Ok(s) if s & (OBF | IBF | SCI_EVT) == 0 => { idle += 1; if idle == 3 { return; } }
                _ => idle = 0,
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        if self.inb(CMD).map(|s| s & OBF != 0).unwrap_or(false) { let _ = self.inb(DATA); }
    }

    fn locked<T>(&self, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        let r = unsafe { WaitForSingleObject(self.mutex, 2000) };
        if r != WAIT_OBJECT_0 && r != WAIT_ABANDONED { return Err("EC kilidi 2 sn içinde alınamadı".into()); }
        self.wait_idle();
        let out = f();
        unsafe { let _ = ReleaseMutex(self.mutex); }
        out
    }

    fn read_raw(&self, reg: u8) -> Result<u8, String> {
        self.wait(IBF, false)?;
        self.outb(CMD, EC_READ)?;
        self.wait(IBF, false)?;
        self.outb(DATA, reg)?;
        self.wait(OBF, true)?;
        self.inb(DATA)
    }

    fn write_raw(&self, reg: u8, v: u8) -> Result<(), String> {
        self.wait(IBF, false)?;
        self.outb(CMD, EC_WRITE)?;
        self.wait(IBF, false)?;
        self.outb(DATA, reg)?;
        self.wait(IBF, false)?;
        self.outb(DATA, v)?;
        self.wait(IBF, false)
    }

    pub fn read(&self, reg: u8) -> Result<u8, String> {
        self.locked(|| self.read_raw(reg))
    }

    /// ACPI EC SMBus posta kutusu (EC 0x00 SMPR, 0x01 SMST, 0x02 SMAD, 0x03 SMCM, 0x04.. SMD0, 0x24 BCNT) üzerinden
    /// YALNIZ OKUMA isteği: 0x07 byte, 0x09 word, 0x0B blok oku. Posta kutusunun yalnız istek alanına
    /// (0x01–0x03 ve en son 0x00) yazılır; yazma protokolleri kodda yoktur.
    /// `addr`: 7 bit SMBus adresi (pil 0x0B, şarj çipi 0x09).
    pub fn smbus_read(&self, addr: u8, cmd: u8, proto: u8) -> Result<Vec<u8>, String> {
        if !matches!(proto, 0x07 | 0x09 | 0x0B) { return Err(format!("izinsiz SMBus protokolü {proto:#04X}")); }
        self.locked(|| {
            if self.read_raw(0x00)? != 0 { return Err("SMBus posta kutusu meşgul".into()); }
            self.write_raw(0x01, 0x00)?; // durumu temizle
            self.write_raw(0x02, addr << 1)?;
            self.write_raw(0x03, cmd)?;
            self.write_raw(0x00, proto)?; // isteği başlat
            let end = Instant::now() + Duration::from_millis(300);
            loop {
                if self.read_raw(0x00)? == 0 { break; }
                if Instant::now() > end { return Err("SMBus yanıt vermedi (zaman aşımı)".into()); }
                std::thread::sleep(Duration::from_millis(2));
            }
            let st = self.read_raw(0x01)?;
            if st & 0x1F != 0 { return Err(format!("SMBus hata durumu {st:#04X}")); }
            let n = match proto { 0x07 => 1, 0x09 => 2, _ => (self.read_raw(0x24)? as usize).min(32) };
            (0..n).map(|i| self.read_raw(0x04 + i as u8)).collect()
        })
    }

    /// Yalnız fan hedefleri (0x2C/0x2D), yalnız 0–100 ya da 0xFF.
    pub fn write_fan_target(&self, reg: u8, value: u8) -> Result<(), String> {
        if reg != CPU_FAN_TARGET && reg != GPU_FAN_TARGET { return Err(format!("{reg:#04X} bir fan hedefi değil")); }
        if value > 100 && value != AUTO { return Err(format!("geçersiz fan değeri {value}")); }
        self.locked(|| {
            self.wait(IBF, false)?;
            self.outb(CMD, EC_WRITE)?;
            self.wait(IBF, false)?;
            self.outb(DATA, reg)?;
            self.wait(IBF, false)?;
            self.outb(DATA, value)?;
            self.wait(IBF, false)
        })
    }

    /// Yalnız tanı denemesi: izin listesindeki tek bir biti açar/kapatır (oku-değiştir-yaz).
    /// İzinli: 0x69 bit4 (BCTC), 0x69 bit5 (BMNC). Başka her şey reddedilir.
    pub fn set_test_bit(&self, reg: u8, bit: u8, on: bool) -> Result<u8, String> {
        if !(reg == 0x69 && (bit == 4 || bit == 5)) { return Err(format!("{reg:#04X} bit{bit} deneme izin listesinde değil")); }
        let cur = self.read(reg)?;
        let new = if on { cur | (1 << bit) } else { cur & !(1 << bit) };
        self.locked(|| {
            self.wait(IBF, false)?;
            self.outb(CMD, EC_WRITE)?;
            self.wait(IBF, false)?;
            self.outb(DATA, reg)?;
            self.wait(IBF, false)?;
            self.outb(DATA, new)?;
            self.wait(IBF, false)
        })?;
        Ok(new)
    }

    pub fn version(&self) -> Option<String> {
        let v: String = (0..6).map(|i| self.read(0xFA + i).map(|b| b as char)).collect::<Result<_, _>>().ok()?;
        v.chars().all(|c| c.is_ascii_digit() || c.is_ascii_uppercase()).then_some(v)
    }
}

impl Drop for Ec {
    fn drop(&mut self) {
        unsafe { let _ = CloseHandle(self.mutex); }
        // Pawn kendi Drop'unda kapanır.
    }
}
