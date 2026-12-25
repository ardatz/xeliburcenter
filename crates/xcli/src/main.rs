use clap::{Parser, Subcommand};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use xcore::fan::{self, Controller, FanCurve, Preset};
use xcore::proto::{self, FanSetting, LedSetting, Request, Response};
use xcore::{acpi, client, cpu, ec, info, live};

#[derive(Parser)]
#[command(name = "xeliburcenter", version, about = "Casper Excalibur için Linux kontrol aracı")]
struct Cli {
    /// Çıktıyı JSON olarak ver
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Donanım bilgileri (CPU, GPU, RAM, disk)
    Info,
    /// EC durumu: sıcaklık, fan RPM, güç modu, ekran modu (root + acpi_call gerekir)
    Status,
    /// Root servisi üzerinden kontrol (root gerekmez; servis çalışıyor olmalı)
    Ctl {
        /// Servis soketi
        #[arg(long, default_value = proto::DEFAULT_SOCKET)]
        socket: std::path::PathBuf,
        #[command(subcommand)]
        action: CtlCmd,
    },
    /// Canlı ölçümler: çekirdek frekansı/kullanımı, GPU motorları (root gerekmez)
    Live,
    /// CPU güç ayarları: PL1/PL2, EPP, turbo (yazma için root gerekir)
    Cpu {
        #[command(subcommand)]
        action: CpuCmd,
    },
    /// RGB klavye (root + acpi_call gerekir)
    Led {
        #[command(subcommand)]
        action: LedCmd,
    },
    /// Güç modu (root + acpi_call gerekir)
    Power {
        #[command(subcommand)]
        action: PowerCmd,
    },
    /// Fan kontrolü (EC; root + ec_sys write_support=1 gerekir)
    Fan {
        #[command(subcommand)]
        action: FanCmd,
    },
}

#[derive(Subcommand)]
enum CpuCmd {
    /// Mevcut CPU güç durumu (root gerekmez)
    Status,
    /// PL1 ve PL2 (watt). Firmware'in başlangıç değerlerini aşamaz.
    Limits {
        pl1: u32,
        pl2: u32,
        /// Yazdıktan sonra kaç saniye bekleyip yeniden doğrulansın
        #[arg(long, default_value_t = 3)]
        recheck: u64,
        /// RİSKLİ: firmware başlangıç değerlerinin üstüne çıkmaya izin ver (PL1 ≤ 115 W, PL2 ≤ 140 W)
        #[arg(long)]
        allow_above_default: bool,
    },
    /// PL1/PL2'yi firmware'in başlangıç değerlerine döndür
    Restore,
    /// EPP: default | performance | balance_performance | balance_power | power
    Epp { preference: String },
    /// Turbo boost aç/kapat
    Turbo { state: OnOff },
}

#[derive(Clone, clap::ValueEnum)]
enum OnOff { On, Off }

#[derive(Subcommand)]
enum CtlCmd {
    /// Servis durumu
    Status,
    /// Güç modu: turbo | balanced | silent
    Power { mode: acpi::PowerMode },
    /// Fanlar EC otomatiğinde
    FanAuto,
    /// Sabit fan hızı (%20–100)
    FanManual { cpu: u8, gpu: u8 },
    /// Hazır fan eğrisi: silent | balanced | turbo
    FanPreset { preset: Preset },
    /// Özel fan eğrisi (JSON dosyası)
    FanCurve { file: std::path::PathBuf },
    /// CPU profili: silent | balanced | turbo
    CpuPreset { preset: Preset },
    /// CPU özel ayar: PL1/PL2 (W), isteğe bağlı --epp ve --turbo
    CpuCustom {
        pl1: u32,
        pl2: u32,
        #[arg(long)]
        epp: Option<String>,
        #[arg(long)]
        turbo: Option<OnOff>,
    },
    /// CPU ayarını sistemin ilk durumuna döndür
    CpuDefault,
    /// Pil tasarrufu: off | on | auto (auto = pilde aç, prizde kapat)
    Powersave { mode: xcore::powersave::PowerSaveMode },
    /// Tüm klavye
    LedSet {
        #[arg(long, default_value = "static")]
        mode: acpi::LedMode,
        #[arg(long, default_value = "ffffff")]
        color: acpi::Rgb,
        #[arg(long, default_value_t = 2)]
        brightness: u8,
    },
    /// Üç bölge
    LedZones { left: acpi::Rgb, center: acpi::Rgb, right: acpi::Rgb, #[arg(long, default_value_t = 2)] brightness: u8, #[arg(long, default_value = "static")] mode: acpi::LedMode },
    LedOff,
}

#[derive(Subcommand)]
enum LedCmd {
    /// Tüm klavye: --mode static|cycle|breathing|colorful|rainbow
    Set {
        #[arg(long, default_value = "static")]
        mode: acpi::LedMode,
        /// RRGGBB
        #[arg(long, default_value = "ffffff")]
        color: acpi::Rgb,
        /// 0 = kapalı, 1 = %50, 2 = %100
        #[arg(long, default_value_t = 2)]
        brightness: u8,
    },
    /// Üç bölge: sol (WASD), orta, sağ (numpad)
    Zones {
        left: acpi::Rgb,
        center: acpi::Rgb,
        right: acpi::Rgb,
        #[arg(long, default_value_t = 2)]
        brightness: u8,
        #[arg(long, default_value = "static")]
        mode: acpi::LedMode,
    },
    /// Işıkları kapat
    Off,
}

#[derive(Subcommand)]
enum PowerCmd {
    /// Mevcut güç modunu göster
    Get,
    /// Güç modunu ayarla: turbo | balanced | silent
    Set { mode: acpi::PowerMode },
}

#[derive(Subcommand)]
enum FanCmd {
    /// EC fan register'larını oku
    Status,
    /// CPU ve GPU fan hızını yüzde olarak ayarla (0–100)
    Set { cpu: u8, gpu: u8 },
    /// Fanları EC otomatik moduna döndür
    Auto,
    /// Sıcaklığa bağlı fan eğrisi
    Curve {
        #[command(subcommand)]
        action: CurveCmd,
    },
}

#[derive(Subcommand)]
enum CurveCmd {
    /// Bir modun ya da dosyanın eğrisini göster
    Show {
        #[arg(long, default_value = "balanced")]
        mode: Preset,
        #[arg(long)]
        file: Option<std::path::PathBuf>,
    },
    /// Eğriyi çalıştır (Ctrl+C ya da SIGTERM'de fanlar otomatiğe döner)
    Run {
        /// silent | balanced | turbo
        #[arg(long, default_value = "balanced")]
        mode: Preset,
        /// Özel eğri JSON dosyası (--mode'u geçersiz kılar)
        #[arg(long)]
        file: Option<std::path::PathBuf>,
        /// Ölçüm aralığı (saniye)
        #[arg(long, default_value_t = 3)]
        interval: u64,
        /// Donanıma yazma; yalnızca ne yapılacağını göster (root gerekmez)
        #[arg(long)]
        dry_run: bool,
    },
}

fn main() {
    let cli = Cli::parse();
    if let Err(e) = run(cli) {
        eprintln!("hata: {e}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    match cli.cmd {
        Cmd::Info => {
            let i = info::collect();
            if cli.json { println!("{}", serde_json::to_string_pretty(&i)?); return Ok(()); }
            println!("Model     : {} {} ({})", i.vendor, i.model, i.board);
            println!("Excalibur : {}", if i.is_casper_excalibur { "evet" } else { "hayır" });
            println!("CPU       : {}", i.cpu_name);
            println!("  sıcaklık: {}", i.cpu_temp_c.map_or("--".into(), |t| format!("{t:.0} °C")));
            println!("  kullanım: {}", i.cpu_usage_percent.map_or("--".into(), |u| format!("%{u}")));
            if let Some(g) = &i.gpu {
                println!("GPU       : {}", g.name);
                println!("  sıcaklık: {}", g.temp_c.map_or("--".into(), |t| format!("{t:.0} °C")));
                println!("  kullanım: {}", g.usage_percent.map_or("--".into(), |u| format!("%{u}")));
                println!("  fan     : {}", g.fan_percent.map_or("--".into(), |u| format!("%{u}")));
            } else {
                println!("GPU       : bulunamadı (nvidia-smi yok)");
            }
            println!("RAM       : {:.1} / {:.1} GB", i.ram_used_gb, i.ram_total_gb);
            println!("Disk (/)  : {:.0} / {:.0} GB", i.disk_used_gb, i.disk_total_gb);
        }
        Cmd::Status => {
            let t = acpi::telemetry()?;
            let pm = acpi::power_mode()?;
            let dm = acpi::display_mode()?;
            if cli.json {
                println!("{}", serde_json::json!({ "telemetry": t, "power_mode": pm, "display_mode": dm }));
                return Ok(());
            }
            println!("CPU     : {} °C, fan {} RPM", t.cpu_temp_c, t.cpu_fan_rpm);
            println!("GPU     : {} °C, fan {} RPM", t.gpu_temp_c, t.gpu_fan_rpm);
            println!("Güç modu: {}", pm.map_or("bilinmiyor".into(), |m| format!("{m:?}")));
            println!("Ekran   : ham değer {} (gpio {}), anlamı doğrulanmadı", dm.raw_mode, dm.gpio);
        }
        Cmd::Live => { println!("{}", serde_json::to_string_pretty(&live::collect())?); }
        Cmd::Cpu { action } => match action {
            CpuCmd::Status => {
                let st = cpu::read_status();
                if cli.json { println!("{}", serde_json::to_string_pretty(&st)?); return Ok(()); }
                match st.limits {
                    Some(l) => println!("Güç limitleri : PL1 {} W / PL2 {} W", l.pl1_w, l.pl2_w),
                    None => println!("Güç limitleri : RAPL arayüzü yok"),
                }
                if let Some(t) = st.tdp_w { println!("TDP           : {t} W"); }
                println!("EPP           : {} (seçenekler: {})", st.epp.as_deref().unwrap_or("--"), st.epp_available.join(", "));
                println!("Governor      : {}", st.governor.as_deref().unwrap_or("--"));
                println!("Turbo         : {}", st.turbo.map_or("--", |t| if t { "açık" } else { "kapalı" }));
                println!("power-profiles: {}", st.ppd_profile.as_deref().unwrap_or("yok"));
            }
            CpuCmd::Limits { pl1, pl2, recheck, allow_above_default } => {
                let defaults = cpu::ensure_defaults(std::path::Path::new(cpu::DEFAULTS_FILE))?;
                let before = cpu::read_limits();
                let new = cpu::Limits { pl1_w: pl1, pl2_w: pl2 };
                let ceiling = cpu::ceiling(defaults.limits, allow_above_default);
                if new.pl1_w > defaults.limits.pl1_w || new.pl2_w > defaults.limits.pl2_w {
                    eprintln!("UYARI: firmware başlangıç değerlerinin ({}/{} W) üstüne çıkılıyor; sıcaklığı izleyin.",
                        defaults.limits.pl1_w, defaults.limits.pl2_w);
                }
                let back = cpu::set_limits(new, ceiling)?;
                println!("Yazıldı  : PL1 {} W / PL2 {} W (önce: {})", back.pl1_w, back.pl2_w,
                    before.map_or("--".into(), |b| format!("{}/{} W", b.pl1_w, b.pl2_w)));
                if recheck > 0 {
                    std::thread::sleep(Duration::from_secs(recheck));
                    match cpu::read_limits() {
                        Some(l) if l == new => println!("Doğrulama: {recheck} sn sonra da geçerli (firmware geri almadı)."),
                        Some(l) => return Err(format!("{recheck} sn sonra değer değişti: {}/{} W (firmware geri aldı)", l.pl1_w, l.pl2_w).into()),
                        None => return Err("doğrulama için okunamadı".into()),
                    }
                }
                println!("Başlangıç değerlerine dönmek için: sudo xeliburcenter cpu restore");
            }
            CpuCmd::Restore => {
                let defaults = cpu::ensure_defaults(std::path::Path::new(cpu::DEFAULTS_FILE))?;
                let t = cpu::resolve(&cpu::CpuSetting::Default, &defaults);
                cpu::apply_target(&t, defaults.limits)?;
                println!("Geri yüklendi: PL1 {} W / PL2 {} W{}{}", t.limits.pl1_w, t.limits.pl2_w,
                    t.epp.as_ref().map_or(String::new(), |e| format!(", EPP {e}")),
                    t.turbo.map_or(String::new(), |b| format!(", turbo {}", if b { "açık" } else { "kapalı" })));
            }
            CpuCmd::Epp { preference } => { cpu::set_epp(&preference)?; println!("EPP: {preference}"); }
            CpuCmd::Turbo { state } => {
                let on = matches!(state, OnOff::On);
                cpu::set_turbo(on)?;
                println!("Turbo: {}", if on { "açık" } else { "kapalı" });
            }
        },
        Cmd::Ctl { socket, action } => {
            let req = match action {
                CtlCmd::Status => Request::Status,
                CtlCmd::Power { mode } => Request::SetPower { mode },
                CtlCmd::FanAuto => Request::SetFan { setting: FanSetting::Auto },
                CtlCmd::FanManual { cpu, gpu } => Request::SetFan { setting: FanSetting::Manual { cpu, gpu } },
                CtlCmd::FanPreset { preset } => Request::SetFan { setting: FanSetting::Preset { preset } },
                CtlCmd::FanCurve { file } => {
                    let curve: FanCurve = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
                    Request::SetFan { setting: FanSetting::Curve { curve } }
                }
                CtlCmd::CpuPreset { preset } => Request::SetCpu { setting: cpu::CpuSetting::Preset { preset } },
                CtlCmd::CpuCustom { pl1, pl2, epp, turbo } => Request::SetCpu {
                    setting: cpu::CpuSetting::Custom { pl1_w: pl1, pl2_w: pl2, epp, turbo: turbo.map(|t| matches!(t, OnOff::On)) },
                },
                CtlCmd::CpuDefault => Request::SetCpu { setting: cpu::CpuSetting::Default },
                CtlCmd::Powersave { mode } => Request::SetPowerSave { mode },
                CtlCmd::LedSet { mode, color, brightness } => Request::SetLed { setting: LedSetting::Keyboard { mode, color, brightness, speed: 1 } },
                CtlCmd::LedZones { left, center, right, brightness, mode } => Request::SetLed { setting: LedSetting::Zones { left, center, right, brightness, mode, speed: 1 } },
                CtlCmd::LedOff => Request::SetLed { setting: LedSetting::Off },
            };
            let resp = client::request(&socket, &req)
                .map_err(|e| format!("servise bağlanılamadı ({}): {e}", socket.display()))?;
            if cli.json { println!("{}", serde_json::to_string_pretty(&resp)?); }
            match resp {
                Response::Ok => if !cli.json { println!("Tamam."); },
                Response::Error { message } => return Err(message.into()),
                Response::Status { status: st } if !cli.json => {
                    if let Some(t) = &st.telemetry {
                        println!("CPU     : {} °C, fan {} RPM", t.cpu_temp_c, t.cpu_fan_rpm);
                        println!("GPU     : {} °C, fan {} RPM", t.gpu_temp_c, t.gpu_fan_rpm);
                    }
                    println!("Güç modu: {}", st.power_mode.map_or("bilinmiyor".into(), |m| format!("{m:?}")));
                    println!("Fan     : {} (CPU {} / GPU {}){}", st.fan.mode,
                        st.fan.cpu_percent.map_or("--".into(), |v| format!("%{v}")),
                        st.fan.gpu_percent.map_or("--".into(), |v| format!("%{v}")),
                        if st.fan.emergency { "  ACİL DURUM" } else { "" });
                    if let Some(c) = &st.cpu {
                        let l = c.limits.map_or("--".into(), |l| format!("PL1 {} W / PL2 {} W", l.pl1_w, l.pl2_w));
                        println!("CPU güç : {l}, EPP {}, turbo {}", c.epp.as_deref().unwrap_or("--"),
                            c.turbo.map_or("--", |t| if t { "açık" } else { "kapalı" }));
                    }
                    if let Some(p) = &st.powersave {
                        println!("Pil tas.: {:?} ({}){}", p.mode, if p.active { "etkin" } else { "pasif" },
                            p.ac.map_or(String::new(), |a| format!(", adaptör {}", if a { "takılı" } else { "yok" })));
                    }
                    if let Some(e) = &st.last_error { println!("Son hata: {e}"); }
                }
                Response::Status { .. } | Response::History { .. } => {}
            }
        }
        Cmd::Led { action } => {
            match action {
                LedCmd::Set { mode, color, brightness } => acpi::set_keyboard(mode, brightness, color)?,
                LedCmd::Zones { left, center, right, brightness, mode } => acpi::set_keyboard_zones(mode, brightness, left, center, right)?,
                LedCmd::Off => acpi::lights_off()?,
            }
            println!("Klavye ışıkları ayarlandı.");
        }
        Cmd::Power { action } => match action {
            PowerCmd::Get => {
                let pm = acpi::power_mode()?;
                if cli.json { println!("{}", serde_json::to_string(&pm)?); return Ok(()); }
                println!("Güç modu: {}", pm.map_or("bilinmiyor".into(), |m| format!("{m:?}")));
            }
            PowerCmd::Set { mode } => {
                acpi::set_power_mode(mode)?;
                println!("Güç modu {mode:?} olarak ayarlandı (geri okuma ile doğrulandı).");
            }
        },
        Cmd::Fan { action } => match action {
            FanCmd::Status => {
                let r = ec::read_fan_registers()?;
                if cli.json { println!("{}", serde_json::to_string_pretty(&r)?); return Ok(()); }
                let fmt = |v: u8| if v == ec::AUTO { "otomatik".to_string() } else { format!("%{v}") };
                println!("EC sürümü      : {}", r.ec_version.as_deref().unwrap_or("?"));
                println!("Hedef   CPU/GPU: {} / {}", fmt(r.cpu_target), fmt(r.gpu_target));
                println!("Uygulanan CPU/GPU: {} / {}", fmt(r.cpu_applied), fmt(r.gpu_applied));
            }
            FanCmd::Set { cpu, gpu } => {
                if cpu < fan::MIN_PERCENT || gpu < fan::MIN_PERCENT || cpu > 100 || gpu > 100 {
                    return Err(format!("fan hızı {}–100 arasında olmalı (fanları kapatmak güvenli değil)", fan::MIN_PERCENT).into());
                }
                ec::Ec::open_write()?.set_fans(cpu, gpu)?;
                println!("Fan hedefi: CPU %{cpu}, GPU %{gpu}");
            }
            FanCmd::Auto => {
                ec::Ec::open_write()?.reset_fans_auto()?;
                println!("Fanlar otomatik moda döndü.");
            }
            FanCmd::Curve { action } => match action {
                CurveCmd::Show { mode, file } => {
                    let curve = load_curve(mode, file)?;
                    if cli.json { println!("{}", serde_json::to_string_pretty(&curve)?); return Ok(()); }
                    println!("Ortak sıcaklık: {}", curve.shared_temp);
                    println!("{:>6} {:>6} {:>6}", "°C", "CPU%", "GPU%");
                    for (c, g) in curve.cpu.iter().zip(&curve.gpu) {
                        println!("{:>6} {:>6} {:>6}", c.0, c.1, g.1);
                    }
                }
                CurveCmd::Run { mode, file, interval, dry_run } => {
                    run_curve(load_curve(mode, file)?, interval.max(1), dry_run)?;
                }
            },
        },
    }
    Ok(())
}

fn load_curve(mode: Preset, file: Option<std::path::PathBuf>) -> Result<FanCurve, Box<dyn std::error::Error>> {
    let curve = match file {
        Some(f) => serde_json::from_str::<FanCurve>(&std::fs::read_to_string(&f)?)
            .map_err(|e| format!("{}: {e}", f.display()))?,
        None => FanCurve::preset(mode),
    };
    curve.validate()?;
    Ok(curve)
}

/// Çıkışta (normal, hata, panik) fanları EC otomatiğine döndürür.
struct AutoOnDrop(bool);
impl Drop for AutoOnDrop {
    fn drop(&mut self) {
        if !self.0 { return; }
        match ec::Ec::open_write().and_then(|mut e| e.reset_fans_auto()) {
            Ok(()) => eprintln!("Fanlar otomatik moda döndü."),
            Err(e) => eprintln!("UYARI: fanlar otomatiğe döndürülemedi: {e}. `fan auto` komutunu elle çalıştırın."),
        }
    }
}

fn run_curve(curve: FanCurve, interval: u64, dry_run: bool) -> Result<(), Box<dyn std::error::Error>> {
    let running = Arc::new(AtomicBool::new(true));
    let r = running.clone();
    ctrlc::set_handler(move || r.store(false, Ordering::SeqCst))?;

    let mut ec = if dry_run { None } else { Some(ec::Ec::open_write()?) };
    let _guard = AutoOnDrop(!dry_run);
    let mut ctl = Controller::new(curve)?;
    eprintln!("Fan eğrisi çalışıyor{} (Ctrl+C ile durdur).", if dry_run { " [dry-run]" } else { "" });

    let mut sensor_fails = 0u32;
    while running.load(Ordering::SeqCst) {
        let cpu_t = info::cpu_temp().map(|t| t.round() as i32);
        let gpu_t = info::gpu().and_then(|g| g.temp_c).map(|t| t.round() as i32);
        let d = ctl.step(cpu_t, gpu_t);

        sensor_fails = if cpu_t.is_none() && gpu_t.is_none() { sensor_fails + 1 } else { 0 };
        let tag = if d.emergency { " ACİL" } else { "" };
        println!("cpu={}°C gpu={}°C -> CPU %{} GPU %{}{}{}",
            cpu_t.map_or("--".into(), |t| t.to_string()), gpu_t.map_or("--".into(), |t| t.to_string()),
            d.cpu, d.gpu, tag, if d.write { "" } else { " (değişmedi)" });

        if d.write {
            if let Some(ec) = ec.as_mut() {
                if let Err(e) = ec.set_fans(d.cpu, d.gpu) {
                    return Err(format!("EC yazma hatası, otomatiğe dönülüyor: {e}").into());
                }
            }
        }
        if sensor_fails >= 3 {
            eprintln!("UYARI: sıcaklık sensörleri okunamıyor, fanlar %100'de tutuluyor.");
        }
        for _ in 0..interval * 10 {
            if !running.load(Ordering::SeqCst) { break; }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(())
}
