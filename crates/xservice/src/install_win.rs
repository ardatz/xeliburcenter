//! Kurulum yardımcıları (GPL-3.0-or-later): MSI bunları yönetici olarak çağırır.
//!   xeliburcenterd --servis-kur    PawnIO yoksa yanındaki pawnio\PawnIO_setup.exe ile sessizce kurar,
//!                                  servisi kaydeder (otomatik başlar, çökerse yeniden başlar) ve başlatır.
//!   xeliburcenterd --servis-kaldir Servisi durdurur (fanlar otomatiğe, CPU ilk duruma döner) ve kaydı siler.
//! PawnIO kaldırılmaz: başka programlar (ör. FanControl) da kullanıyor olabilir.
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PWSTR};
use windows::Win32::System::Services::{
    ChangeServiceConfig2W, CloseServiceHandle, ControlService, CreateServiceW, DeleteService, OpenSCManagerW, OpenServiceW,
    QueryServiceStatus, StartServiceW, SC_ACTION, SC_ACTION_NONE, SC_ACTION_RESTART, SC_HANDLE, SC_MANAGER_ALL_ACCESS,
    SERVICE_ALL_ACCESS, SERVICE_AUTO_START, SERVICE_CONFIG_DESCRIPTION, SERVICE_CONFIG_FAILURE_ACTIONS,
    SERVICE_CONTROL_STOP, SERVICE_DESCRIPTIONW, SERVICE_ERROR_NORMAL, SERVICE_FAILURE_ACTIONSW, SERVICE_STATUS,
    SERVICE_STOPPED, SERVICE_WIN32_OWN_PROCESS,
};

const NAME: &str = crate::win_svc::NAME;
const PAWNIO_LIB: &str = r"C:\Program Files\PawnIO\PawnIOLib.dll";

struct Sc(SC_HANDLE);
impl Drop for Sc {
    fn drop(&mut self) { unsafe { let _ = CloseServiceHandle(self.0); } }
}

fn scm() -> Result<Sc, String> {
    unsafe { OpenSCManagerW(None, None, SC_MANAGER_ALL_ACCESS) }.map(Sc).map_err(|e| format!("servis yöneticisi açılamadı (yönetici hakkı gerekir): {e}"))
}

fn open(m: &Sc) -> Option<Sc> { unsafe { OpenServiceW(m.0, &HSTRING::from(NAME), SERVICE_ALL_ACCESS) }.ok().map(Sc) }

/// PawnIO kurulu değilse paketteki kurulumu sessizce çalıştırır.
fn ensure_pawnio() -> Result<(), String> {
    if std::path::Path::new(PAWNIO_LIB).exists() {
        crate::log("PawnIO zaten kurulu");
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let setup = exe.parent().unwrap().join(r"pawnio\PawnIO_setup.exe");
    if !setup.exists() { return Err(format!("PawnIO kurulumu bulunamadı: {}", setup.display())); }
    crate::log("PawnIO kuruluyor (sessiz)");
    use std::os::windows::process::CommandExt;
    let st = std::process::Command::new(&setup).args(["-install", "-silent"]).creation_flags(0x0800_0000).status().map_err(|e| e.to_string())?;
    match st.code() {
        Some(0) => Ok(()),
        Some(3010) => { crate::log("PawnIO kuruldu; Windows yeniden başlatma istiyor"); Ok(()) }
        c => Err(format!("PawnIO kurulumu başarısız (çıkış {c:?})")),
    }
}

pub fn remove() -> Result<(), String> {
    let m = scm()?;
    let Some(s) = open(&m) else { crate::log("servis kayıtlı değil"); return Ok(()) };
    unsafe {
        let mut st = SERVICE_STATUS::default();
        let _ = ControlService(s.0, SERVICE_CONTROL_STOP, &mut st);
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            if QueryServiceStatus(s.0, &mut st).is_err() || st.dwCurrentState == SERVICE_STOPPED { break; }
            std::thread::sleep(Duration::from_millis(250));
        }
        DeleteService(s.0).map_err(|e| format!("servis silinemedi: {e}"))?;
    }
    crate::log("servis kaldırıldı");
    Ok(())
}

pub fn install() -> Result<(), String> {
    // PawnIO olmadan servis yine çalışır (okuma, RGB, güç modu); yalnız fan ve PL yazma kapalı kalır.
    if let Err(e) = ensure_pawnio() { crate::log(&format!("UYARI: {e}")); }
    remove()?; // eski kayıt varsa (yükseltme) temizle
    let m = scm()?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bin = HSTRING::from(format!("\"{}\" --service", exe.display()));
    let s = unsafe {
        CreateServiceW(
            m.0, &HSTRING::from(NAME), w!("Xeliburcenter"), SERVICE_ALL_ACCESS, SERVICE_WIN32_OWN_PROCESS,
            SERVICE_AUTO_START, SERVICE_ERROR_NORMAL, &bin, None, None, None, None, None,
        )
    }
    .map(Sc)
    .map_err(|e| format!("servis oluşturulamadı: {e}"))?;
    unsafe {
        let mut desc: Vec<u16> = "Casper Excalibur fan, RGB, güç modu ve işlemci limitleri (Xeliburcenter)."
            .encode_utf16().chain(Some(0)).collect();
        let d = SERVICE_DESCRIPTIONW { lpDescription: PWSTR(desc.as_mut_ptr()) };
        let _ = ChangeServiceConfig2W(s.0, SERVICE_CONFIG_DESCRIPTION, Some(&d as *const _ as *const _));
        // Çökerse 5 sn, 5 sn, 30 sn sonra yeniden başlat; sayaç günde bir sıfırlanır.
        let mut acts = [
            SC_ACTION { Type: SC_ACTION_RESTART, Delay: 5000 },
            SC_ACTION { Type: SC_ACTION_RESTART, Delay: 5000 },
            SC_ACTION { Type: SC_ACTION_RESTART, Delay: 30000 },
        ];
        let _ = SC_ACTION_NONE;
        let f = SERVICE_FAILURE_ACTIONSW {
            dwResetPeriod: 86400, lpRebootMsg: PWSTR::null(), lpCommand: PWSTR::null(),
            cActions: acts.len() as u32, lpsaActions: acts.as_mut_ptr(),
        };
        let _ = ChangeServiceConfig2W(s.0, SERVICE_CONFIG_FAILURE_ACTIONS, Some(&f as *const _ as *const _));
        StartServiceW(s.0, None).map_err(|e| format!("servis başlatılamadı: {e}"))?;
    }
    crate::log("servis kuruldu ve başlatıldı");
    Ok(())
}
