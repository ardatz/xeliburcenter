//! Windows donanım katmanı: root\wmi RW_GMWMI üzerinden EC'ye SMI isteği (GPL-3.0-or-later).
//! Tampon biçimi E-Helper'dan (GPL-3.0, Hardware/Casper/ExcaliburSmi.cs): a0 u16, a1 u16, a2..a6 u32, 2 ayrılmış u32.
//!
//! WMI tarafı YALNIZ OKUR: `smi()` yalnız 0xFA00 (okuma) komutunu kabul eder; RGB, güç modu ve işlemci yazma
//! istekleri hata döndürür. Fanlar WMI ile değil, EC'ye PawnIO ile yazılır (ec_win.rs).
use crate::hw::Hw;
use xcore::acpi::{self, EcTelemetry, LedMode, PowerMode, Rgb};
use xcore::cpu::{self, CpuSetting, CpuStatus};

use std::time::{Duration, Instant};
use windows::core::{w, BSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoInitializeSecurity, CoSetProxyBlanket, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE, SAFEARRAY,
};
use windows::Win32::System::Ole::{SafeArrayAccessData, SafeArrayCreateVector, SafeArrayGetUBound, SafeArrayUnaccessData};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Variant::{VariantClear, VARENUM, VARIANT, VT_ARRAY, VT_UI1};
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY,
    WBEM_FLAG_UPDATE_ONLY, WBEM_GENERIC_FLAG_TYPE,
};

const CMD_READ: u16 = 0xFA00;
const SUB_TELEMETRY: u16 = 0x0200;
const SMI_LEN: usize = 32;
const TELEMETRY_TTL: Duration = Duration::from_millis(1500);
const MODE_TTL: Duration = Duration::from_secs(15);
/// Değişmeyen fan hedefi en çok bu aralıkla yeniden yazılır.
const FAN_REFRESH: Duration = Duration::from_secs(60);
const READ_ONLY: &str = "Windows sürümü şimdilik yalnız okuyor; bu ayar henüz kapalı.";

/// COM'u bu iş parçacığı için çok iş parçacıklı (MTA) başlatır. Zaten başlatılmışsa sorun değil.
pub fn com_init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = CoInitializeSecurity(
            None, -1, None, None, RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE, None,
        );
    }
}

#[derive(Default)]
pub struct WinHw {
    svc: Option<IWbemServices>,
    ec: Option<crate::ec_win::Ec>,
    /// Fanlara en az bir kez yazdık mı (otomatiğe dönüş gerekli mi).
    fans_written: bool,
    rapl: Option<crate::rapl_win::Rapl>,
    /// Paket gücü için son enerji okuması (zaman, J).
    energy_last: Option<(std::time::Instant, f64)>,
    power_w: Option<f32>,
    /// Son yazılan fan hedefleri ve zamanı (aynı değer için EC'ye gereksiz yazmamak için).
    fans_last: Option<(u8, u8, std::time::Instant)>,
    /// Kısa süreli önbellek: her WMI okuması BIOS'ta birkaç EC erişimi demek.
    telemetry_last: Option<(EcTelemetry, std::time::Instant)>,
    mode_last: Option<(Option<PowerMode>, std::time::Instant)>,
}

/// MSR 0x610'un sistemdeki ilk ham değeri: "Varsayılan" buna aynen geri döner.
const CPU_DEFAULTS_FILE: &str = r"C:\ProgramData\xeliburcenter\cpu_defaults_win.json";

#[derive(serde::Serialize, serde::Deserialize)]
struct WinCpuDefaults {
    msr_0x610: u64,
    pl1_w: u32,
    pl2_w: u32,
    /// Güç planındaki ilk EPP/turbo değerleri (eski kayıtlarda yok; ilk okumada eklenir).
    #[serde(default)]
    plan: Option<crate::powerplan_win::PlanSnapshot>,
}

impl WinCpuDefaults {
    /// Turbo açılırken yazılacak boost modu: ilk değer kapalıysa 2 (agresif, Windows varsayılanı).
    fn boost_on(&self) -> u32 {
        self.plan.as_ref().and_then(|p| p.values.iter().find(|v| v.0 == "perfboostmode")).map(|v| v.1).filter(|v| *v != 0).unwrap_or(2)
    }
}

// IWbemServices MTA'da oluşturuluyor ve Service'in Mutex'i arkasında tek seferde tek iş parçacığı kullanıyor.
unsafe impl Send for WinHw {}

fn e(x: windows::core::Error) -> String { format!("WMI: {}", x.message()) }

impl WinHw {
    fn rapl(&mut self) -> Result<&crate::rapl_win::Rapl, String> {
        if self.rapl.is_none() { self.rapl = Some(crate::rapl_win::Rapl::open()?); }
        Ok(self.rapl.as_ref().unwrap())
    }

    /// İlk değerler: dosya varsa ondan, yoksa şu anki MSR'dan okunup kaydedilir (ilk yazmadan önce çağrılır).
    fn cpu_defaults(&mut self) -> Result<WinCpuDefaults, String> {
        let save = |d: &WinCpuDefaults| -> Result<(), String> {
            let _ = std::fs::create_dir_all(r"C:\ProgramData\xeliburcenter");
            std::fs::write(CPU_DEFAULTS_FILE, serde_json::to_string_pretty(d).unwrap()).map_err(|e| e.to_string())
        };
        if let Some(mut d) = std::fs::read_to_string(CPU_DEFAULTS_FILE).ok().and_then(|s| serde_json::from_str::<WinCpuDefaults>(&s).ok()) {
            // Eski kayıtta güç planı yoksa şimdi ekle (plana henüz hiç yazılmadı).
            if d.plan.is_none() {
                d.plan = crate::powerplan_win::snapshot().ok();
                save(&d)?;
            }
            return Ok(d);
        }
        let r = self.rapl()?;
        let raw = r.raw_msr()?;
        let l = r.msr_limit()?;
        if (l.pl1_w as u32) < cpu::MIN_PL1_W { return Err(format!("mevcut PL1 ({} W) olağan dışı; ilk değer kaydedilmedi", l.pl1_w)); }
        let d = WinCpuDefaults {
            msr_0x610: raw, pl1_w: l.pl1_w.round() as u32, pl2_w: l.pl2_w.round() as u32,
            plan: crate::powerplan_win::snapshot().ok(),
        };
        save(&d)?;
        Ok(d)
    }

    /// Ayarı hedefe çevirir (Linux'taki resolve ile aynı kurallar). EPP ve turbo Windows güç planına yazılır.
    fn cpu_target(&mut self, s: &CpuSetting) -> Result<(WinCpuDefaults, cpu::CpuTarget), String> {
        let d = self.cpu_defaults()?;
        let lin = cpu::Defaults { limits: cpu::Limits { pl1_w: d.pl1_w, pl2_w: d.pl2_w }, epp: None, turbo: None };
        let mut t = cpu::resolve(s, &lin);
        // PL1, BIOS'un MMIO kopyasından yükseğe yazılmaz (işlemci küçük olanı uygular; üstü etkisiz olurdu).
        if let Some(cap) = self.rapl().ok().and_then(|r| r.mmio_limit()).map(|m| m.pl1_w.round() as u32) {
            if t.limits.pl1_w > cap { t.limits.pl1_w = cap; t.limits.pl2_w = t.limits.pl2_w.max(cap); }
        }
        Ok((d, t))
    }

    fn ec(&mut self) -> Result<&crate::ec_win::Ec, String> {
        if self.ec.is_none() { self.ec = Some(crate::ec_win::Ec::open()?); }
        Ok(self.ec.as_ref().unwrap())
    }

    fn services(&mut self) -> Result<&IWbemServices, String> {
        if self.svc.is_none() {
            com_init();
            unsafe {
                let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).map_err(e)?;
                let empty = BSTR::new();
                let svc = loc
                    .ConnectServer(&BSTR::from(r"root\wmi"), &empty, &empty, &empty, 0, &empty, None)
                    .map_err(e)?;
                CoSetProxyBlanket(&svc, 10, 0, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)
                    .map_err(e)?;
                self.svc = Some(svc);
            }
        }
        Ok(self.svc.as_ref().unwrap())
    }

    fn instance(&mut self) -> Result<IWbemClassObject, String> {
        let svc = self.services()?;
        unsafe {
            let en = svc
                .ExecQuery(
                    &BSTR::from("WQL"),
                    &BSTR::from("SELECT * FROM RW_GMWMI"),
                    WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                    None,
                )
                .map_err(e)?;
            let mut objs = [None];
            let mut n = 0u32;
            en.Next(2000, &mut objs, &mut n).ok().map_err(e)?;
            objs[0].take().ok_or_else(|| "RW_GMWMI örneği yok (yönetici hakkı gerekir)".to_string())
        }
    }

    /// RW_GMWMI tamponunu yazar (BIOS'taki WSAA çalışır).
    fn put_buffer(&mut self, buf: &[u8]) -> Result<(), String> {
        let obj = self.instance()?;
        unsafe {
            let mut v = bytes_to_variant(buf)?;
            let r = obj.Put(w!("BufferBytes"), 0, &v, 0);
            let _ = VariantClear(&mut v);
            r.map_err(e)?;
            self.services()?.PutInstance(&obj, WBEM_GENERIC_FLAG_TYPE(WBEM_FLAG_UPDATE_ONLY.0), None, None).map_err(e)?;
        }
        Ok(())
    }

    /// WMI yazma komutu. Yalnız klavye ışığı (0xFB00 / 0x0100) ve güç modu (0xFB00 / 0x0300, değer 0–2) izinli;
    /// ekran anahtarı (MUX, 0x0203) gibi diğer yazma komutları burada reddedilir.
    fn wmi_write(&mut self, cmds: Vec<xcore::acpi::Smi>) -> Result<(), String> {
        for s in &cmds {
            let ok = s.a0 == 0xFB00 && (s.a1 == 0x0100 || (s.a1 == 0x0300 && s.a2 <= 2));
            if !ok { return Err(format!("izinsiz WMI yazma komutu {:#06x}/{:#06x}", s.a0, s.a1)); }
        }
        for s in cmds { self.put_buffer(&s.pack())?; }
        Ok(())
    }

    /// Yalnız tanı (`--led-dene`): adı bilinmeyen EC efekt numarasını (0–15) tüm klavyeye %100 parlaklık ve mavi yazar.
    pub fn led_raw(&mut self, mode: u8) -> Result<(), String> {
        if mode > 15 { return Err("efekt 0–15 olmalı".into()); }
        let a3 = |m: u32| ((m << 4 | 2) << 24) | 0x0000FF;
        let smi = |zone: u32, m: u32| xcore::acpi::Smi { a0: 0xFB00, a1: 0x0100, a2: zone, a3: a3(m), ..Default::default() };
        // Diğer animasyonlardaki sıra: önce sabit renkle uyandır, sonra efekti bütün bölgelere yaz.
        let mut v = vec![smi(0, 1), smi(6, 1)];
        v.extend([0, 6, 3, 4, 5].map(|z| smi(z, mode as u32)));
        self.wmi_write(v)
    }

    /// Tek SMI isteği: tamponu yazar, EC yanıtını okur. Yalnız okuma komutu.
    fn smi(&mut self, sub: u16) -> Result<[u32; 5], String> {
        let mut buf = [0u8; SMI_LEN];
        buf[0..2].copy_from_slice(&CMD_READ.to_le_bytes());
        buf[2..4].copy_from_slice(&sub.to_le_bytes());
        assert_eq!(u16::from_le_bytes([buf[0], buf[1]]), CMD_READ, "yalnız okuma komutu");

        self.put_buffer(&buf)?;
        let fresh = self.instance()?;
        let out = unsafe {
            let mut v = VARIANT::default();
            fresh.Get(w!("BufferBytes"), 0, &mut v, None, None).map_err(e)?;
            let b = variant_to_bytes(&v);
            let _ = VariantClear(&mut v);
            b?
        };
        if out.len() < 24 { return Err(format!("kısa EC yanıtı ({} bayt)", out.len())); }
        let u = |i: usize| u32::from_le_bytes([out[i], out[i + 1], out[i + 2], out[i + 3]]);
        Ok([u(4), u(8), u(12), u(16), u(20)])
    }
}

unsafe fn bytes_to_variant(b: &[u8]) -> Result<VARIANT, String> {
    let psa = SafeArrayCreateVector(VT_UI1, 0, b.len() as u32);
    if psa.is_null() { return Err("SafeArray oluşturulamadı".into()); }
    let mut p = std::ptr::null_mut();
    SafeArrayAccessData(psa, &mut p).map_err(e)?;
    std::ptr::copy_nonoverlapping(b.as_ptr(), p as *mut u8, b.len());
    SafeArrayUnaccessData(psa).map_err(e)?;
    let mut v = VARIANT::default();
    (*v.Anonymous.Anonymous).vt = VARENUM(VT_ARRAY.0 | VT_UI1.0);
    (*v.Anonymous.Anonymous).Anonymous.parray = psa;
    Ok(v)
}

unsafe fn variant_to_bytes(v: &VARIANT) -> Result<Vec<u8>, String> {
    let inner = &*v.Anonymous.Anonymous;
    if inner.vt.0 != (VT_ARRAY.0 | VT_UI1.0) { return Err(format!("beklenmeyen tampon türü {}", inner.vt.0)); }
    let psa: *mut SAFEARRAY = inner.Anonymous.parray;
    let len = (SafeArrayGetUBound(psa, 1).map_err(e)? + 1) as usize;
    let mut p = std::ptr::null_mut();
    SafeArrayAccessData(psa, &mut p).map_err(e)?;
    let out = std::slice::from_raw_parts(p as *const u8, len).to_vec();
    SafeArrayUnaccessData(psa).map_err(e)?;
    Ok(out)
}

impl Hw for WinHw {
    fn telemetry(&mut self) -> Result<EcTelemetry, String> {
        if let Some((t, at)) = &self.telemetry_last { if at.elapsed() < TELEMETRY_TTL { return Ok(t.clone()); } }
        let a = self.smi(SUB_TELEMETRY)?;
        let t = EcTelemetry {
            cpu_temp_c: a[0] & 0xFF,
            gpu_temp_c: a[1] & 0xFF,
            cpu_fan_rpm: a[2] & 0xFFFF,
            gpu_fan_rpm: a[3] & 0xFFFF,
        };
        self.telemetry_last = Some((t.clone(), Instant::now()));
        Ok(t)
    }
    /// DSDT: 0x0300 okuması EC'deki APMD'yi döndürür (0 Turbo, 1 Dengeli, 2 Sessiz).
    fn power_mode(&mut self) -> Result<Option<PowerMode>, String> {
        if let Some((m, at)) = self.mode_last { if at.elapsed() < MODE_TTL { return Ok(m); } }
        let m = PowerMode::from_raw(self.smi(0x0300)?[0]);
        self.mode_last = Some((m, Instant::now()));
        Ok(m)
    }
    /// EC güç modu + NVIDIA güç limitleri (NPCF). Yazıp geri okuyarak doğrular.
    fn set_power_mode(&mut self, m: PowerMode) -> Result<(), String> {
        self.mode_last = None; // geri okuma önbellekten gelmesin
        self.wmi_write(vec![xcore::acpi::Smi { a0: 0xFB00, a1: 0x0300, a2: m as u32, ..Default::default() }])?;
        match self.power_mode()? {
            Some(r) if r == m => Ok(()),
            other => Err(format!("güç modu yazıldı ama geri okuma {other:?}, beklenen {m:?}")),
        }
    }
    fn set_keyboard(&mut self, m: LedMode, b: u8, c: Rgb) -> Result<(), String> {
        let cmds = acpi::led_keyboard(m, b, c)?;
        self.wmi_write(cmds)
    }
    fn set_zones(&mut self, m: LedMode, b: u8, l: Rgb, c: Rgb, r: Rgb) -> Result<(), String> {
        let cmds = acpi::led_zones(m, b, l, c, r)?;
        self.wmi_write(cmds)
    }
    fn set_frame(&mut self, b: u8, c: Rgb) -> Result<(), String> { self.wmi_write(vec![acpi::led_frame(b, c)]) }
    fn lights_off(&mut self) -> Result<(), String> { self.wmi_write(acpi::led_off()) }
    /// Fan hedeflerini EC'ye PawnIO ile yazar (0–100). Güvenlik kuralları (en az %20, aşırı ısıda %100) service.rs'de.
    fn set_fans(&mut self, cpu: u8, gpu: u8) -> Result<(), String> {
        use crate::ec_win::{CPU_FAN_TARGET, GPU_FAN_TARGET};
        if cpu > 100 || gpu > 100 { return Err(format!("geçersiz fan yüzdesi {cpu}/{gpu}")); }
        if self.fans_last.is_some_and(|(c, g, at)| (c, g) == (cpu, gpu) && at.elapsed() < FAN_REFRESH) { return Ok(()); }
        self.fans_written = true;
        let r = self.ec().and_then(|ec| {
            ec.write_fan_target(CPU_FAN_TARGET, cpu)?;
            ec.write_fan_target(GPU_FAN_TARGET, gpu)
        });
        self.fans_last = r.is_ok().then(|| (cpu, gpu, Instant::now()));
        if r.is_err() { self.ec = None; } // sonraki denemede yeniden aç
        r
    }
    fn fans_auto(&mut self) -> Result<(), String> {
        use crate::ec_win::{AUTO, CPU_FAN_TARGET, GPU_FAN_TARGET};
        self.fans_last = None;
        let r = self.ec().and_then(|ec| {
            ec.write_fan_target(CPU_FAN_TARGET, AUTO)?;
            ec.write_fan_target(GPU_FAN_TARGET, AUTO)
        });
        match r {
            Ok(()) => { self.fans_written = false; Ok(()) }
            // PawnIO yoksa ve hiç yazmadıysak fanlar zaten EC otomatiğinde.
            Err(_) if !self.fans_written => { self.ec = None; Ok(()) }
            Err(e) => { self.ec = None; Err(e) }
        }
    }
    /// Paket gücü: iki çağrı arasındaki enerji farkı (MSR 0x611, en az 0,4 sn arayla). EC'ye dokunmaz.
    fn package_power(&mut self) -> Option<f32> {
        let (e, wrap) = { let r = self.rapl().ok()?; (r.energy_j().ok(), r.energy_wrap_j()) };
        if let Some(e) = e {
            let now = std::time::Instant::now();
            match self.energy_last {
                Some((t, e0)) if now.duration_since(t).as_secs_f64() >= 0.4 => {
                    let mut d = e - e0;
                    if d < 0.0 { d += wrap; }
                    let w = d / now.duration_since(t).as_secs_f64();
                    self.power_w = (0.0..400.0).contains(&w).then_some(w as f32);
                    self.energy_last = Some((now, e));
                }
                None => self.energy_last = Some((now, e)),
                _ => {}
            }
        }
        self.power_w
    }
    /// limits: etkin limit = MSR ve MCHBAR kopyasının küçüğü (işlemci ikisinin küçüğünü uygular).
    fn cpu_status(&mut self) -> CpuStatus {
        let mut st = CpuStatus::default();
        let defaults = std::fs::read_to_string(CPU_DEFAULTS_FILE).ok().and_then(|s| serde_json::from_str::<WinCpuDefaults>(&s).ok());
        let Ok(r) = self.rapl() else { return st };
        let msr = r.msr_limit().ok();
        let mmio = r.mmio_limit();
        let eff = |a: f64, b: Option<f64>| b.map_or(a, |b| a.min(b)).round() as u32;
        st.limits = msr.map(|m| cpu::Limits {
            pl1_w: eff(m.pl1_w, mmio.map(|x| x.pl1_w)),
            pl2_w: eff(m.pl2_w, mmio.map(|x| x.pl2_w)),
        });
        st.pl1_ceiling_w = mmio.map(|m| m.pl1_w.round() as u32);
        st.tdp_w = r.power_info().ok().and_then(|p| p.0).map(|w| w.round() as u32);
        st.default_limits = defaults.map(|d| cpu::Limits { pl1_w: d.pl1_w, pl2_w: d.pl2_w });
        st.power_w = self.package_power();
        // EPP ve turbo: Windows güç planından.
        let (epp, turbo) = crate::powerplan_win::current();
        st.epp = epp.map(String::from);
        st.epp_available = crate::powerplan_win::EPP_NAMES.iter().map(|x| x.0.to_string()).collect();
        st.turbo = turbo;
        st
    }
    fn cpu_apply(&mut self, s: &CpuSetting) -> Result<(), String> {
        let (d, t) = self.cpu_target(s)?;
        if *s == CpuSetting::Default {
            self.rapl()?.restore_raw(d.msr_0x610)?;
            if let Some(p) = &d.plan { crate::powerplan_win::restore(p)?; }
            return Ok(());
        }
        // Önce EPP adını doğrula: geçersizse limitler yazılıp yarım kalmasın.
        if let Some(e) = &t.epp {
            if crate::powerplan_win::epp_value(e).is_none() { return Err(format!("geçersiz EPP: {e}")); }
        }
        self.rapl()?.set_limits(t.limits.pl1_w, t.limits.pl2_w)?;
        crate::powerplan_win::set(t.epp.as_deref(), t.turbo, d.boost_on())
    }
    fn cpu_in_effect(&mut self, s: &CpuSetting) -> bool {
        let Ok((d, t)) = self.cpu_target(s) else { return true };
        let Ok(r) = self.rapl() else { return true };
        if *s == CpuSetting::Default { return r.raw_msr().map_or(true, |v| v & !(1 << 63) == d.msr_0x610 & !(1 << 63)); }
        let lim_ok = r.msr_limit().map_or(true, |m| m.pl1_w.round() as u32 == t.limits.pl1_w && m.pl2_w.round() as u32 == t.limits.pl2_w);
        let (epp, turbo) = crate::powerplan_win::current();
        lim_ok
            && t.epp.as_deref().map_or(true, |e| epp.map_or(true, |c| c == e))
            && t.turbo.map_or(true, |on| turbo.map_or(true, |c| c == on))
    }
    fn ac_online(&mut self) -> Option<bool> {
        let mut st = SYSTEM_POWER_STATUS::default();
        unsafe { GetSystemPowerStatus(&mut st).ok()?; }
        match st.ACLineStatus { 0 => Some(false), 1 => Some(true), _ => None }
    }
    fn powersave_engage(&mut self) -> Vec<String> { vec![READ_ONLY.into()] }
    fn powersave_restore(&mut self) -> Vec<String> { Vec::new() }
    fn powersave_refresh_gpu(&mut self) -> Vec<String> { Vec::new() }

    // Pil döngü sayısı bilerek yok: EC'nin SMBus posta kutusundan okunuyordu. O kutuyu EC'nin kendi pil/şarj
    // yönetimi de kullanır; 10 dakikada bir okumak ACPI EC hatalarıyla (olay 13/15) aynı anlara denk geldi.
}
