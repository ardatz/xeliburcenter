mod hw;
#[cfg(windows)]
mod ec_win;
#[cfg(windows)]
mod pawn;
#[cfg(windows)]
mod rapl_win;
#[cfg(windows)]
mod powerplan_win;
#[cfg(windows)]
mod win_svc;
#[cfg(windows)]
mod install_win;
#[cfg(windows)]
mod hw_win;
mod service;

use clap::Parser;
use hw::{Hw, MockHw};
use service::Service;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use xcore::proto::{Request, Response, DEFAULT_SOCKET};

#[cfg(unix)]
const DEFAULT_CONFIG: &str = "/var/lib/xeliburcenter/config.json";
#[cfg(windows)]
const DEFAULT_CONFIG: &str = r"C:\ProgramData\xeliburcenter\config.json";

#[derive(Parser)]
#[command(name = "xeliburcenterd", version, about = "Casper Excalibur donanım servisi (root / yönetici)")]
struct Args {
    /// Unix soketi (Windows'ta kullanılmaz; orada \\.\pipe\xeliburcenter)
    #[arg(long, default_value = DEFAULT_SOCKET)]
    socket: PathBuf,
    #[arg(long, default_value = DEFAULT_CONFIG)]
    config: PathBuf,
    /// Soketin grubu; varsa 0660 ile bu gruba izin verilir, yoksa yalnızca root. (yalnız Linux)
    #[arg(long, default_value = "xeliburcenter")]
    group: String,
    /// Fan/eğri ölçüm aralığı (ms)
    #[arg(long, default_value_t = 3000)]
    tick_ms: u64,
    /// Donanıma dokunma (geliştirme/test)
    #[arg(long)]
    mock: bool,
    /// (Windows) EC fan register'larını PawnIO ile yalnız okur, yazdırır ve çıkar.
    /// (Windows) Servis yöneticisi tarafından başlatılınca kullanılır; elle çalıştırılmaz.
    #[cfg(windows)]
    #[arg(long)]
    service: bool,
    /// (Windows, yönetici) PawnIO'yu gerekirse kurar, servisi kaydeder ve başlatır. MSI çağırır.
    #[cfg(windows)]
    #[arg(long)]
    servis_kur: bool,
    /// (Windows, yönetici) Servisi durdurup kaydını siler. MSI kaldırırken çağırır.
    #[cfg(windows)]
    #[arg(long)]
    servis_kaldir: bool,
    #[cfg(windows)]
    #[arg(long)]
    ec_oku: bool,
    /// (Windows, tanı) Verilen EC register'larını yalnız okur, ör. --ec-reg 0xBE,0x69. Yazma yok.
    #[cfg(windows)]
    #[arg(long, value_delimiter = ',')]
    ec_reg: Vec<String>,
    /// (Windows, tanı) EC'nin 256 baytını bu aralıkla (sn) yalnız okur, değişenleri pil durumuyla birlikte
    /// ekrana ve dosyaya yazar. Ctrl+C ile durur. Yazma yok.
    #[cfg(windows)]
    #[arg(long)]
    ec_izle: Option<u64>,
    /// (Windows, tanı) 0x69'un verilen bitini (4 ya da 5) 20 sn açar, akımı izler, sonra eski hâline döndürür.
    #[cfg(windows)]
    #[arg(long)]
    ec_bit_dene: Option<u8>,
    /// (Windows, tanı) EC'nin SMBus posta kutusundan pili (0x0B) ve şarj çipini (0x09) YALNIZ OKUR.
    #[cfg(windows)]
    #[arg(long)]
    smbus_tara: bool,
    /// --ec-izle günlük dosyası.
    #[cfg(windows)]
    #[arg(long, default_value = r"C:\ProgramData\xeliburcenter\ec-izle.log")]
    ec_izle_log: PathBuf,
    /// (Windows) İşlemci PL1/PL2'yi (MSR 0x610 ve MCHBAR) yalnız okur, yazdırır ve çıkar.
    #[cfg(windows)]
    #[arg(long)]
    pl_oku: bool,
    /// (Windows) Deneme: yük altında PL1 20 W / PL2 25 W yazar, gücü ölçer, eski değeri geri yazar.
    #[cfg(windows)]
    #[arg(long)]
    pl_dene: bool,
    /// (Windows) Deneme: iki fanı 6 sn bu yüzdeye alır, sonra EC otomatiğine (0xFF) döndürür.
    #[cfg(windows)]
    #[arg(long, value_parser = clap::value_parser!(u8).range(20..=100))]
    fan_dene: Option<u8>,
    /// (Windows, tanı) EC'nin verilen numaralı klavye efektini (0–15) mavi renkle BİR KEZ yazar ve çıkar.
    /// Komut 6 sn içinde dönmezse çıkış kodu 9.
    #[cfg(windows)]
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=15))]
    led_dene: Option<u8>,
}

/// Efekt denemesi. BIOS yöntemi EC'nin onayını süresiz bekler; bu yüzden yazma ayrı iş parçacığında yapılır ve
/// dönmezse süreç yine de çıkar.
#[cfg(windows)]
fn led_dene(mode: u8) -> i32 {
    let (tx, rx) = std::sync::mpsc::channel();
    let t = std::time::Instant::now();
    std::thread::spawn(move || { let _ = tx.send(hw_win::WinHw::default().led_raw(mode)); });
    match rx.recv_timeout(Duration::from_secs(6)) {
        Ok(Ok(())) => { println!("komut {} ms", t.elapsed().as_millis()); 0 }
        Ok(Err(e)) => { println!("hata: {e}"); 1 }
        Err(_) => { println!("TAKILDI: komut 6 sn icinde donmedi"); 9 }
    }
}

/// Fan denemesi: çıkışta (hata ya da panik dahil) hedefleri EC otomatiğine döndürür.
#[cfg(windows)]
fn fan_dene(pct: u8) -> Result<(), Box<dyn std::error::Error>> {
    use ec_win::*;
    struct Restore<'a>(&'a Ec);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            let a = self.0.write_fan_target(CPU_FAN_TARGET, AUTO);
            let b = self.0.write_fan_target(GPU_FAN_TARGET, AUTO);
            println!("otomatiğe dönüş: CPU {:?}, GPU {:?}", a, b);
        }
    }
    let ec = Ec::open()?;
    let mut hw = hw_win::WinHw::default();
    let show = |ec: &Ec, hw: &mut hw_win::WinHw, tag: &str| -> Option<u32> {
        let t = hw.telemetry().ok();
        println!(
            "{tag}: hedef {:?}/{:?} uygulanan {:?}/{:?} | CPU {:?} °C | devir {:?}/{:?}",
            ec.read(CPU_FAN_TARGET).ok(), ec.read(GPU_FAN_TARGET).ok(),
            ec.read(CPU_FAN_APPLIED).ok(), ec.read(GPU_FAN_APPLIED).ok(),
            t.as_ref().map(|t| t.cpu_temp_c), t.as_ref().map(|t| t.cpu_fan_rpm), t.as_ref().map(|t| t.gpu_fan_rpm)
        );
        t.map(|t| t.cpu_temp_c)
    };
    show(&ec, &mut hw, "önce");
    {
        let _guard = Restore(&ec);
        ec.write_fan_target(CPU_FAN_TARGET, pct)?;
        ec.write_fan_target(GPU_FAN_TARGET, pct)?;
        println!("yazıldı: %{pct}");
        for i in 1..=6 {
            std::thread::sleep(Duration::from_secs(1));
            let temp = show(&ec, &mut hw, &format!("{i}. sn"));
            if temp.is_none_or(|c| c >= 85) {
                println!("GÜVENLİK: sıcaklık yüksek ya da okunamadı, deneme durduruldu");
                break;
            }
        }
    }
    std::thread::sleep(Duration::from_secs(2));
    show(&ec, &mut hw, "sonra");
    Ok(())
}

#[cfg(windows)]
fn ec_oku() -> Result<(), Box<dyn std::error::Error>> {
    use ec_win::*;
    let ec = Ec::open()?;
    println!("EC sürümü: {}", ec.version().unwrap_or_else(|| "?".into()));
    for i in 1..=3 {
        println!(
            "[{i}] hedef CPU={:#04X} GPU={:#04X} | uygulanan CPU={} GPU={}",
            ec.read(CPU_FAN_TARGET)?, ec.read(GPU_FAN_TARGET)?, ec.read(CPU_FAN_APPLIED)?, ec.read(GPU_FAN_APPLIED)?
        );
        std::thread::sleep(Duration::from_millis(500));
    }
    Ok(())
}

#[cfg(windows)]
fn pl_oku() -> Result<(), Box<dyn std::error::Error>> {
    let r = rapl_win::Rapl::open()?;
    println!("MSR 0x610 ham: {:#018x}", r.raw_msr()?);
    println!("MSR  : {:?}", r.msr_limit()?);
    match r.raw_mmio() {
        Some(raw) => println!("MMIO ham: {raw:#018x}\nMMIO : {:?}", r.mmio_limit()),
        None => println!("MMIO : okunamadı (IntelMCHBAR yok ya da desteklenmiyor)"),
    }
    let (tdp, min, max) = r.power_info()?;
    println!("PKG_POWER_INFO: TDP {tdp:?} W, en az {min:?} W, en çok {max:?} W");
    let e1 = r.energy_j()?;
    std::thread::sleep(Duration::from_secs(1));
    let mut d = r.energy_j()? - e1;
    if d < 0.0 { d += r.energy_wrap_j(); }
    println!("Paket gücü (1 sn): {d:.1} W");
    Ok(())
}

/// PL denemesi: çıkışta (hata ya da panik dahil) MSR 0x610'un ilk ham değeri geri yazılır.
#[cfg(windows)]
fn pl_dene() -> Result<(), Box<dyn std::error::Error>> {
    use std::sync::atomic::AtomicBool;
    struct Restore<'a>(&'a rapl_win::Rapl, u64);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            let r = self.0.restore_raw(self.1);
            println!("eski değer geri yazıldı: {r:?} → şimdi {:#018x?}", self.0.raw_msr().ok());
        }
    }
    let r = rapl_win::Rapl::open()?;
    let orig = r.raw_msr()?;
    println!("ilk 0x610: {orig:#018x} {:?}", r.msr_limit()?);
    let watt = |r: &rapl_win::Rapl, secs: u64| -> Result<f64, String> {
        let e1 = r.energy_j()?;
        std::thread::sleep(Duration::from_secs(secs));
        let mut d = r.energy_j()? - e1;
        if d < 0.0 { d += r.energy_wrap_j(); }
        Ok(d / secs as f64)
    };

    // Tüm mantıksal işlemcilerde basit yük.
    let stop = Arc::new(AtomicBool::new(false));
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let load: Vec<_> = (0..n).map(|_| {
        let s = stop.clone();
        std::thread::spawn(move || { let mut x = 1u64; while !s.load(Ordering::Relaxed) { x = x.wrapping_mul(6364136223846793005).wrapping_add(1); std::hint::black_box(x); } })
    }).collect();

    let res = (|| -> Result<(), String> {
        std::thread::sleep(Duration::from_secs(1));
        println!("yük altında, normal limitlerle: {:.1} W", watt(&r, 4)?);
        let _guard = Restore(&r, orig);
        let set = r.set_limits(20, 25)?;
        println!("yazıldı: {set:?}");
        std::thread::sleep(Duration::from_secs(1));
        println!("yük altında, 20/25 W ile: {:.1} W", watt(&r, 4)?);
        Ok(())
    })();
    std::thread::sleep(Duration::from_secs(1));
    if res.is_ok() { println!("geri dönüşten sonra yük altında: {:.1} W", watt(&r, 3)?); }
    stop.store(true, Ordering::SeqCst);
    for t in load { let _ = t.join(); }
    res?;
    println!("son 0x610: {:#018x} (ilk ile aynı mı: {})", r.raw_msr()?, r.raw_msr()? == orig);
    Ok(())
}

/// SMBus taraması (yalnız okuma): Smart Battery (0x0B) ve şarj çipi (0x09) register'ları.
#[cfg(windows)]
fn smbus_tara() -> Result<(), String> {
    let ec = ec_win::Ec::open()?;
    let word = |a: u8, c: u8| ec.smbus_read(a, c, 0x09).map(|v| u16::from_le_bytes([v[0], v[1]]));
    let text = |a: u8, c: u8| ec.smbus_read(a, c, 0x0B).map(|v| String::from_utf8_lossy(&v).trim_matches('\0').to_string());
    let show = |name: &str, r: Result<u16, String>, f: &dyn Fn(u16) -> String| match r {
        Ok(v) => println!("  {name:<28} = {v:#06X}  {}", f(v)),
        Err(e) => println!("  {name:<28} : {e}"),
    };
    let none = |_v: u16| String::new();
    println!("== Pil (SMBus 0x0B)");
    match text(0x0B, 0x20) { Ok(s) => println!("  üretici                      = {s}"), Err(e) => println!("  üretici                      : {e}") }
    match text(0x0B, 0x21) { Ok(s) => println!("  model                        = {s}"), Err(e) => println!("  model                        : {e}") }
    show("0x0D yüzde (RSOC)", word(0x0B, 0x0D), &|v| format!("%{v}"));
    show("0x09 voltaj", word(0x0B, 0x09), &|v| format!("{v} mV"));
    show("0x0A akım", word(0x0B, 0x0A), &|v| format!("{} mA", v as i16));
    show("0x0F kalan kapasite", word(0x0B, 0x0F), &|v| format!("{v} (mAh ya da 10 mWh)"));
    show("0x10 tam şarj kapasitesi", word(0x0B, 0x10), &|v| format!("{v}"));
    show("0x18 tasarım kapasitesi", word(0x0B, 0x18), &|v| format!("{v}"));
    show("0x14 istenen şarj akımı", word(0x0B, 0x14), &|v| format!("{v} mA"));
    show("0x15 istenen şarj voltajı", word(0x0B, 0x15), &|v| format!("{v} mV"));
    show("0x16 durum (BatteryStatus)", word(0x0B, 0x16), &|v| format!("{v:016b} (bit5 dolu, bit6 boşalıyor)"));
    show("0x17 döngü sayısı", word(0x0B, 0x17), &|v| format!("{v}"));
    println!("== Şarj çipi (SMBus 0x09)");
    show("0xFE üretici kimliği", word(0x09, 0xFE), &|v| match v { 0x0040 => "Texas Instruments".into(), 0x0049 => "Intersil/Renesas".into(), _ => String::new() });
    show("0xFF çip kimliği", word(0x09, 0xFF), &none);
    show("0x12 ChargeOption", word(0x09, 0x12), &|v| format!("{v:016b} (TI'de bit0 = şarjı engelle)"));
    show("0x14 ChargeCurrent", word(0x09, 0x14), &|v| format!("{v} mA (ham)"));
    show("0x15 ChargeVoltage", word(0x09, 0x15), &|v| format!("{v} mV (ham)"));
    show("0x3F InputCurrent", word(0x09, 0x3F), &|v| format!("{v} (ham)"));
    show("0x3B ChargeOption1", word(0x09, 0x3B), &none);
    show("0x3C ChargeOption2", word(0x09, 0x3C), &none);
    Ok(())
}

/// Şarj denemesi: 0x69'un bir bitini 20 sn açar, pil akımını ve durumunu izler, sonra bitin ilk hâlini geri yazar
/// (hata ya da panikte de).
#[cfg(windows)]
fn ec_bit_dene(bit: u8) -> Result<(), String> {
    let ec = ec_win::Ec::open()?;
    let orig = ec.read(0x69)?;
    let was_on = orig & (1 << bit) != 0;
    struct Restore<'a>(&'a ec_win::Ec, u8, bool);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            let r = self.0.set_test_bit(0x69, self.1, self.2);
            println!("geri alındı: 0x69 bit{} = {} → {:?}", self.1, self.2 as u8, r.map(|v| format!("{v:#04X}")));
        }
    }
    let show = |tag: &str| {
        let cur = |r| ec.read(r).map(|v| v as u16).unwrap_or(0);
        let ma = ((cur(0x84) << 8) | cur(0x83)) as i16;
        let b = xcore::battery::read();
        println!(
            "{tag:>8}: 0x69={:#04X} 0x82={:#04X} 0xA5={:#04X} 0x34/35={:02X}/{:02X} | akım {ma} mA | Windows: {} %{}",
            cur(0x69), cur(0x82), cur(0xA5), cur(0x34), cur(0x35),
            b.as_ref().map_or("?".into(), |b| b.status.clone()), b.as_ref().and_then(|b| b.percent).map_or("?".into(), |p| p.to_string())
        );
    };
    println!("0x69 ilk değer {orig:#04X}, bit{bit} {}", if was_on { "zaten açık" } else { "kapalı" });
    show("önce");
    {
        let _g = Restore(&ec, bit, was_on);
        let v = ec.set_test_bit(0x69, bit, !was_on)?;
        println!("yazıldı: 0x69 = {v:#04X} (bit{bit} = {})", (!was_on) as u8);
        for i in 1..=10 {
            std::thread::sleep(Duration::from_secs(2));
            show(&format!("{} sn", i * 2));
        }
    }
    std::thread::sleep(Duration::from_secs(4));
    show("sonra");
    Ok(())
}

/// EC izleme (yalnız okuma): ilk dökümü, sonra değişen baytları pil durumuyla birlikte yazar.
#[cfg(windows)]
fn ec_izle(sec: u64, log_path: &std::path::Path) -> Result<(), String> {
    use std::io::Write as _;
    let ec = ec_win::Ec::open()?;
    let _ = std::fs::create_dir_all(log_path.parent().unwrap_or(std::path::Path::new(".")));
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(log_path).map_err(|e| e.to_string())?;
    let mut out = |s: String| { println!("{s}"); let _ = writeln!(f, "{s}"); };
    let now = || {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let l = (t + 3 * 3600) % 86400; // Türkiye saati (UTC+3)
        format!("{:02}:{:02}:{:02}", l / 3600, (l / 60) % 60, l % 60)
    };
    let pil = || match xcore::battery::read() {
        Some(b) => format!("pil %{} {} {:.1} W", b.percent.map_or("?".into(), |p| p.to_string()), b.status, b.power_w.unwrap_or(0.0)),
        None => "pil ?".into(),
    };
    // Windows'un EC sürücüsü de aynı portları kullanır (Access_EC kilidini almaz); tam döküm onunla çakışıp
    // bozuk değer okuyabilir. İlk dökümden sonra yalnız pil/şarj ile ilgili baytlar okunur ve her bayt iki kez
    // okunup tutarsa kabul edilir.
    const WATCH: [u8; 46] = [
        0x04, 0x08, 0x0D, 0x15, 0x17, 0x18, 0x1E, 0x23, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x34, 0x35, 0x40,
        0x41, 0x52, 0x56, 0x5D, 0x5E, 0x5F, 0x68, 0x69, 0x6C, 0x6F, 0x82, 0x83, 0x84, 0x85, 0x86, 0x88,
        0x8C, 0x96, 0x9D, 0xA3, 0xA4, 0xA5, 0xA6, 0xBA, 0xD0, 0xD7, 0xD8, 0xE6, 0xE7, 0xEA,
    ];
    let read2 = |ec: &ec_win::Ec, r: u8| -> Option<u8> {
        let a = ec.read(r).ok()?;
        let b = ec.read(r).ok()?;
        (a == b).then_some(a)
    };
    let dump = |ec: &ec_win::Ec| -> [Option<u8>; 256] {
        let mut a = [None; 256];
        for (i, v) in a.iter_mut().enumerate() { *v = read2(ec, i as u8); }
        a
    };
    let watch = |ec: &ec_win::Ec, base: &[Option<u8>; 256]| -> [Option<u8>; 256] {
        let mut a = *base;
        for r in WATCH { a[r as usize] = read2(ec, r); }
        a
    };
    let mut prev = dump(&ec);
    out(format!("== {} ilk döküm | {}", now(), pil()));
    for row in 0..16 {
        let cells: Vec<String> = (0..16).map(|c| prev[row * 16 + c].map_or("--".into(), |v| format!("{v:02X}"))).collect();
        out(format!("   {:02X}: {}", row * 16, cells.join(" ")));
    }
    out(format!("== {sec} sn'de bir izleniyor; durdurmak için Ctrl+C. Günlük: {}", log_path.display()));
    loop {
        std::thread::sleep(Duration::from_secs(sec));
        let cur = watch(&ec, &prev);
        // Sürekli oynayan sıcaklık, fan devri ve voltaj baytları günlüğü şişirmesin.
        const NOISE: [usize; 10] = [0x2C, 0x2D, 0x2E, 0x2F, 0x4A, 0x87, 0xB0, 0xB1, 0xB2, 0xB3];
        let ch: Vec<String> = (0..256)
            .filter(|&i| !NOISE.contains(&i) && cur[i].is_some() && prev[i].is_some() && cur[i] != prev[i])
            .map(|i| format!("{:02X}:{:02X}>{:02X}", i, prev[i].unwrap(), cur[i].unwrap()))
            .collect();
        if !ch.is_empty() { out(format!("{} | {} | {}", now(), pil(), ch.join(" "))); }
        prev = cur;
    }
}

fn main() {
    let args = Args::parse();
    #[cfg(windows)]
    if args.servis_kur || args.servis_kaldir {
        let r = if args.servis_kur { install_win::install() } else { install_win::remove() };
        // MSI kaldırırken servis yoksa ya da silinemezse kurulumu düşürmesin; kurulumda hata bildirilir.
        if let Err(e) = r { log(&format!("hata: {e}")); std::process::exit(if args.servis_kur { 1 } else { 0 }); }
        return;
    }
    #[cfg(windows)]
    if args.service {
        if let Err(e) = win_svc::dispatch() { log(&format!("hata: {e}")); std::process::exit(1); }
        return;
    }
    #[cfg(windows)]
    if args.pl_dene {
        if let Err(e) = pl_dene() { eprintln!("hata: {e}"); std::process::exit(1); }
        return;
    }
    #[cfg(windows)]
    if args.pl_oku {
        if let Err(e) = pl_oku() { eprintln!("hata: {e}"); std::process::exit(1); }
        return;
    }
    #[cfg(windows)]
    if let Some(m) = args.led_dene { std::process::exit(led_dene(m)); }
    #[cfg(windows)]
    if args.smbus_tara {
        if let Err(e) = smbus_tara() { eprintln!("hata: {e}"); std::process::exit(1); }
        return;
    }
    #[cfg(windows)]
    if let Some(bit) = args.ec_bit_dene {
        if let Err(e) = ec_bit_dene(bit) { eprintln!("hata: {e}"); std::process::exit(1); }
        return;
    }
    #[cfg(windows)]
    if let Some(sec) = args.ec_izle {
        if let Err(e) = ec_izle(sec.max(1), &args.ec_izle_log) { eprintln!("hata: {e}"); std::process::exit(1); }
        return;
    }
    #[cfg(windows)]
    if !args.ec_reg.is_empty() {
        let r = (|| -> Result<(), String> {
            let ec = ec_win::Ec::open()?;
            for s in &args.ec_reg {
                let reg = u8::from_str_radix(s.trim().trim_start_matches("0x"), 16).map_err(|e| format!("{s}: {e}"))?;
                let v = ec.read(reg)?;
                println!("EC[{reg:#04X}] = {v:#04X} ({v:3}) = {v:08b}");
            }
            Ok(())
        })();
        if let Err(e) = r { eprintln!("hata: {e}"); std::process::exit(1); }
        return;
    }
    #[cfg(windows)]
    if args.ec_oku {
        if let Err(e) = ec_oku() { eprintln!("hata: {e}"); std::process::exit(1); }
        return;
    }
    #[cfg(windows)]
    if let Some(p) = args.fan_dene {
        hw_win::com_init();
        if let Err(e) = fan_dene(p) { eprintln!("hata: {e}"); std::process::exit(1); }
        return;
    }
    if let Err(e) = run(args) {
        eprintln!("hata: {e}");
        std::process::exit(1);
    }
}

/// Tek istek satırı okur (en çok 64 KiB), yanıtı tek satır yazar.
fn serve_one<R: Read, W: Write>(reader: R, mut writer: W, svc: &Arc<Mutex<Service>>) {
    let mut line = String::new();
    if BufReader::new(reader.take(64 * 1024)).read_line(&mut line).is_err() { return; }
    let resp = match serde_json::from_str::<Request>(&line) {
        Ok(req) => svc.lock().unwrap().handle(req),
        Err(e) => Response::Error { message: format!("geçersiz istek: {e}") },
    };
    if let Ok(mut out) = serde_json::to_string(&resp) {
        out.push('\n');
        let _ = writer.write_all(out.as_bytes());
        let _ = writer.flush();
    }
}

#[cfg(unix)]
mod unix_srv {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};

    fn group_id(name: &str) -> Option<u32> {
        let c = std::ffi::CString::new(name).ok()?;
        let g = unsafe { libc::getgrnam(c.as_ptr()) };
        if g.is_null() { None } else { Some(unsafe { (*g).gr_gid }) }
    }

    fn bind(args: &Args) -> std::io::Result<UnixListener> {
        if let Some(d) = args.socket.parent() { std::fs::create_dir_all(d)?; }
        if args.socket.exists() {
            // Başka bir örnek çalışıyorsa çık; eski artık soketse temizle.
            if UnixStream::connect(&args.socket).is_ok() {
                return Err(std::io::Error::other("servis zaten çalışıyor"));
            }
            std::fs::remove_file(&args.socket)?;
        }
        let l = UnixListener::bind(&args.socket)?;
        let path = std::ffi::CString::new(args.socket.to_string_lossy().as_bytes()).unwrap();
        match group_id(&args.group) {
            Some(gid) => unsafe {
                libc::chown(path.as_ptr(), u32::MAX, gid);
                std::fs::set_permissions(&args.socket, std::fs::Permissions::from_mode(0o660))?;
            },
            None => {
                std::fs::set_permissions(&args.socket, std::fs::Permissions::from_mode(0o600))?;
                eprintln!("'{}' grubu yok: soket yalnızca sahibine açık.", args.group);
            }
        }
        Ok(l)
    }

    pub fn install_stop(_running: &Arc<AtomicBool>) {}

    pub fn serve(args: &Args, svc: &Arc<Mutex<Service>>, running: &Arc<AtomicBool>) -> std::io::Result<()> {
        let listener = bind(args)?;
        listener.set_nonblocking(true)?;
        eprintln!("xeliburcenterd hazır: {}{}", args.socket.display(), if args.mock { " [mock]" } else { "" });
        while running.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((s, _)) => {
                    let _ = s.set_nonblocking(false);
                    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                    let svc = svc.clone();
                    std::thread::spawn(move || {
                        if let Ok(w) = s.try_clone() { serve_one(&s, w, &svc); }
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(50)),
                Err(e) => eprintln!("accept hatası: {e}"),
            }
        }
        let _ = std::fs::remove_file(&args.socket);
        Ok(())
    }
}

#[cfg(windows)]
mod win_srv {
    use super::*;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::{FlushFileBuffers, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
        PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };

    pub const PIPE: &str = xcore::client::WINDOWS_PIPE;
    // SYSTEM ve Yöneticiler tam; o an oturum açmış (etkileşimli) kullanıcı okuyup yazabilir. Ağdan erişim kapalı.
    const SDDL: &str = "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)";

    static RUNNING: std::sync::OnceLock<Arc<AtomicBool>> = std::sync::OnceLock::new();
    /// Kapanış (fanların otomatiğe dönmesi) bitti mi.
    pub static DONE: AtomicBool = AtomicBool::new(false);

    /// Ctrl+C, pencere kapatma, oturum kapatma: döngüyü durdurur ve kapanış bitene kadar (en çok 4 sn) bekler.
    /// Windows, işleyici dönünce süreci sonlandırır; beklemezsek fanlar son yazılan hızda kalabilir.
    unsafe extern "system" fn on_console(_ctrl: u32) -> windows::core::BOOL {
        if let Some(r) = RUNNING.get() { r.store(false, Ordering::SeqCst); }
        let _ = std::fs::OpenOptions::new().read(true).write(true).open(PIPE);
        let end = std::time::Instant::now() + Duration::from_secs(4);
        while !DONE.load(Ordering::SeqCst) && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        true.into()
    }

    pub fn install_stop(running: &Arc<AtomicBool>) {
        let _ = RUNNING.set(running.clone());
        unsafe {
            let _ = windows::Win32::System::Console::SetConsoleCtrlHandler(Some(on_console), true);
        }
    }

    pub fn serve(args: &Args, svc: &Arc<Mutex<Service>>, running: &Arc<AtomicBool>) -> std::io::Result<()> {
        let mut psd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(SDDL), SDDL_REVISION_1, &mut psd, None)
                .map_err(std::io::Error::other)?;
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: psd.0,
            bInheritHandle: false.into(),
        };
        let name = HSTRING::from(PIPE);
        let mut first = true;
        eprintln!("xeliburcenterd hazır: {PIPE}{}", if args.mock { " [mock]" } else { "" });

        while running.load(Ordering::SeqCst) {
            let mode = if first { PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE } else { PIPE_ACCESS_DUPLEX };
            let h = unsafe {
                CreateNamedPipeW(
                    PCWSTR(name.as_ptr()), mode,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES, 64 * 1024, 64 * 1024, 0, Some(&sa),
                )
            };
            if h.is_invalid() {
                let err = std::io::Error::last_os_error();
                if first { return Err(std::io::Error::other(format!("boru açılamadı (servis zaten çalışıyor olabilir): {err}"))); }
                eprintln!("boru hatası: {err}");
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            first = false;
            let connected = match unsafe { ConnectNamedPipe(h, None) } {
                Ok(()) => true,
                Err(e) => e.code() == ERROR_PIPE_CONNECTED.to_hresult(),
            };
            if !running.load(Ordering::SeqCst) || !connected {
                unsafe { let _ = CloseHandle(h); }
                continue;
            }
            let file = unsafe { std::fs::File::from_raw_handle(h.0) };
            let svc = svc.clone();
            std::thread::spawn(move || {
                serve_one(&file, &file, &svc);
                let raw = HANDLE(file.as_raw_handle());
                unsafe {
                    let _ = FlushFileBuffers(raw);
                    let _ = DisconnectNamedPipe(raw);
                }
                // file düşünce tutamak kapanır.
            });
        }
        unsafe { let _ = LocalFree(Some(HLOCAL(psd.0))); }
        Ok(())
    }
}

#[cfg(unix)]
use unix_srv as srv;
#[cfg(windows)]
use win_srv as srv;

fn real_hw() -> Box<dyn Hw> {
    #[cfg(unix)]
    { Box::new(hw::RealHw::default()) }
    #[cfg(windows)]
    { hw_win::com_init(); Box::new(hw_win::WinHw::default()) }
}

/// Günlük: Windows servisinde konsol olmadığı için C:\ProgramData\xeliburcenter\servis.log dosyasına da yazılır.
pub fn log(m: &str) {
    eprintln!("{m}");
    #[cfg(windows)]
    {
        use std::io::Write as _;
        let p = r"C:\ProgramData\xeliburcenter\servis.log";
        let _ = std::fs::create_dir_all(r"C:\ProgramData\xeliburcenter");
        // 1 MB'ı geçince baştan başla.
        if std::fs::metadata(p).map(|m| m.len() > 1_000_000).unwrap_or(false) { let _ = std::fs::remove_file(p); }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let _ = writeln!(f, "[{t}] {m}");
        }
    }
}

fn run(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    run_with(args, Arc::new(AtomicBool::new(true)), true, || {})
}

/// `console`: Ctrl+C / pencere kapatma işleyicisini kur (servis kipinde SCM yönetir).
/// `on_ready`: ayarlar uygulanıp boru açılmadan hemen önce çağrılır (servis kipinde "çalışıyor" bildirimi).
pub(crate) fn run_with(args: Args, running: Arc<AtomicBool>, console: bool, on_ready: impl FnOnce()) -> Result<(), Box<dyn std::error::Error>> {
    let hw: Box<dyn Hw> = if args.mock { Box::new(MockHw::new(true)) } else { real_hw() };
    let svc = Arc::new(Mutex::new(Service::new(hw, Some(args.config.clone()))));
    svc.lock().unwrap().apply_saved();

    if console {
        #[cfg(unix)]
        {
            let r = running.clone();
            ctrlc::set_handler(move || r.store(false, Ordering::SeqCst))?;
        }
        srv::install_stop(&running);
    }
    on_ready();
    log("xeliburcenterd başladı");

    let (svc_t, run_t, tick) = (svc.clone(), running.clone(), Duration::from_millis(args.tick_ms.max(100)));
    let ticker = std::thread::spawn(move || {
        #[cfg(windows)]
        hw_win::com_init();
        while run_t.load(Ordering::SeqCst) {
            // Uykudan dönüş: EC ayarları sıfırlanmış olabilir, kayıtlı ayarları yeniden uygula.
            #[cfg(windows)]
            if win_svc::RESUMED.swap(false, Ordering::SeqCst) {
                log("uykudan dönüldü: ayarlar yeniden uygulanıyor");
                svc_t.lock().unwrap().apply_saved();
            }
            svc_t.lock().unwrap().tick();
            let mut waited = Duration::ZERO;
            while waited < tick && run_t.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(50));
                waited += Duration::from_millis(50);
            }
        }
    });

    // Döngü / gökkuşağı animasyonu: kareleri ayrı iş parçacığı çizer (kilidi her karede kısa süre tutar).
    let (svc_a, run_a) = (svc.clone(), running.clone());
    let animator = std::thread::spawn(move || {
        while run_a.load(Ordering::SeqCst) {
            let wait = svc_a.lock().unwrap().anim_step();
            std::thread::sleep(wait);
        }
    });

    srv::serve(&args, &svc, &running)?;

    log("kapanıyor: fanlar otomatiğe, CPU ilk duruma dönüyor");
    let _ = ticker.join();
    let _ = animator.join();
    svc.lock().unwrap().shutdown();
    #[cfg(windows)]
    win_srv::DONE.store(true, Ordering::SeqCst);
    Ok(())
}
