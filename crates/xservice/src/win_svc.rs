//! Windows servisi olarak çalışma (GPL-3.0-or-later). `xeliburcenterd --service` servis yöneticisi (SCM) tarafından başlatılır.
//! Durdurma ve sistem kapanışında döngü durur, `Service::shutdown` fanları otomatiğe, CPU'yu ilk duruma döndürür.
//! Uykudan dönüşte (PBT_APMRESUMEAUTOMATIC) kayıtlı ayarlar yeniden uygulanır (EC ayarları sıfırlanmış olabilir).
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, OnceLock};
use windows::core::{w, PWSTR};
use windows::Win32::System::Services::{
    RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW, SERVICE_ACCEPT_POWEREVENT,
    SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_POWEREVENT,
    SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STATUS,
    SERVICE_STATUS_CURRENT_STATE, SERVICE_STATUS_HANDLE, SERVICE_STOPPED, SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW,
    SERVICE_WIN32_OWN_PROCESS,
};

pub const NAME: &str = "xeliburcenterd";
const PBT_APMRESUMEAUTOMATIC: u32 = 0x12;
const NO_ERROR: u32 = 0;
const ERROR_CALL_NOT_IMPLEMENTED: u32 = 120;

static RUNNING: OnceLock<Arc<AtomicBool>> = OnceLock::new();
static HANDLE: AtomicIsize = AtomicIsize::new(0);
/// Uykudan dönüldü: ana döngü kayıtlı ayarları yeniden uygulasın.
pub static RESUMED: AtomicBool = AtomicBool::new(false);

fn set_state(state: SERVICE_STATUS_CURRENT_STATE, exit: u32, wait_ms: u32) {
    let h = SERVICE_STATUS_HANDLE(HANDLE.load(Ordering::SeqCst) as *mut _);
    if h.0.is_null() { return; }
    let accept = if state == SERVICE_RUNNING { SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_POWEREVENT } else { 0 };
    let st = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: accept,
        dwWin32ExitCode: exit,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: wait_ms,
    };
    unsafe { let _ = SetServiceStatus(h, &st); }
}

fn stop() {
    set_state(SERVICE_STOP_PENDING, NO_ERROR, 10_000);
    if let Some(r) = RUNNING.get() { r.store(false, Ordering::SeqCst); }
    // Bekleyen ConnectNamedPipe'ı uyandır.
    let _ = std::fs::OpenOptions::new().read(true).write(true).open(xcore::client::WINDOWS_PIPE);
}

unsafe extern "system" fn handler(ctrl: u32, event: u32, _data: *mut core::ffi::c_void, _ctx: *mut core::ffi::c_void) -> u32 {
    match ctrl {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => { stop(); NO_ERROR }
        SERVICE_CONTROL_POWEREVENT => {
            if event == PBT_APMRESUMEAUTOMATIC { RESUMED.store(true, Ordering::SeqCst); }
            NO_ERROR
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR,
        _ => ERROR_CALL_NOT_IMPLEMENTED,
    }
}

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut PWSTR) {
    let Ok(h) = RegisterServiceCtrlHandlerExW(w!("xeliburcenterd"), Some(handler), None) else { return };
    HANDLE.store(h.0 as isize, Ordering::SeqCst);
    set_state(SERVICE_START_PENDING, NO_ERROR, 10_000);
    let running = Arc::new(AtomicBool::new(true));
    let _ = RUNNING.set(running.clone());
    let args = <crate::Args as clap::Parser>::parse_from([NAME]);
    let r = crate::run_with(args, running, false, || set_state(SERVICE_RUNNING, NO_ERROR, 0));
    if let Err(e) = &r { crate::log(&format!("servis hatası: {e}")); }
    set_state(SERVICE_STOPPED, if r.is_ok() { NO_ERROR } else { 1 }, 0);
}

/// SCM'ye bağlanır; servis bitene kadar döner.
pub fn dispatch() -> Result<(), String> {
    let mut name: Vec<u16> = NAME.encode_utf16().chain(Some(0)).collect();
    let table = [
        SERVICE_TABLE_ENTRYW { lpServiceName: PWSTR(name.as_mut_ptr()), lpServiceProc: Some(service_main) },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }.map_err(|e| format!("servis yöneticisine bağlanılamadı ({e}); bu kip yalnız servis olarak çalışır"))
}
