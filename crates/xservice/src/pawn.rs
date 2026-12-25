//! PawnIO modül yükleyici (GPL-3.0-or-later). Sürücüyle yalnız PawnIOLib.dll'nin IOCTL arayüzü üzerinden konuşur.
//! Modüller (LGPL-2.1-or-later, namazso/PawnIO.Modules) servisin yanındaki `pawnio\` klasöründen ya da
//! C:\ProgramData\xeliburcenter\pawnio\ altından okunur.
use windows::core::{s, HRESULT, HSTRING, PCSTR};
use windows::Win32::Foundation::{FreeLibrary, HANDLE, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

const PAWNIO_LIB: &str = r"C:\Program Files\PawnIO\PawnIOLib.dll";

type OpenFn = unsafe extern "system" fn(*mut HANDLE) -> HRESULT;
type LoadFn = unsafe extern "system" fn(HANDLE, *const u8, usize) -> HRESULT;
type ExecFn = unsafe extern "system" fn(HANDLE, PCSTR, *const u64, usize, *mut u64, usize, *mut usize) -> HRESULT;
type CloseFn = unsafe extern "system" fn(HANDLE) -> HRESULT;

pub struct Pawn {
    lib: HMODULE,
    h: HANDLE,
    exec: ExecFn,
    close: CloseFn,
}

// Tutamaklar süreç geneli; kullanan yapılar Service'in Mutex'i arkasında.
unsafe impl Send for Pawn {}

fn module_path(name: &str) -> Option<std::path::PathBuf> {
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    [exe_dir.join("pawnio").join(name), std::path::PathBuf::from(r"C:\ProgramData\xeliburcenter\pawnio").join(name)]
        .into_iter()
        .find(|p| p.exists())
}

impl Pawn {
    /// `module`: örn. "LpcACPIEC.bin", "IntelMSR.bin".
    pub fn open(module: &str) -> Result<Self, String> {
        if !std::path::Path::new(PAWNIO_LIB).exists() { return Err("PawnIO kurulu değil".into()); }
        let blob = std::fs::read(module_path(module).ok_or(format!("{module} bulunamadı"))?).map_err(|e| e.to_string())?;
        unsafe {
            let lib = LoadLibraryW(&HSTRING::from(PAWNIO_LIB)).map_err(|e| format!("PawnIOLib: {e}"))?;
            let get = |n: PCSTR| GetProcAddress(lib, n);
            let (Some(o), Some(l), Some(x), Some(c)) =
                (get(s!("pawnio_open")), get(s!("pawnio_load")), get(s!("pawnio_execute")), get(s!("pawnio_close")))
            else {
                let _ = FreeLibrary(lib);
                return Err("PawnIOLib işlevleri bulunamadı".into());
            };
            let (open, load): (OpenFn, LoadFn) = (std::mem::transmute(o), std::mem::transmute(l));
            let (exec, close): (ExecFn, CloseFn) = (std::mem::transmute(x), std::mem::transmute(c));
            let mut h = HANDLE::default();
            if open(&mut h).is_err() {
                let _ = FreeLibrary(lib);
                return Err("PawnIO açılamadı (yönetici hakkı gerekir)".into());
            }
            if load(h, blob.as_ptr(), blob.len()).is_err() {
                let _ = close(h);
                let _ = FreeLibrary(lib);
                return Err(format!("{module} yüklenemedi"));
            }
            Ok(Self { lib, h, exec, close })
        }
    }

    /// Modül işlevini çağırır; en çok `out_n` çıktı hücresi döner.
    pub fn exec(&self, f: PCSTR, input: &[u64], out_n: usize) -> Result<Vec<u64>, String> {
        let mut out = vec![0u64; out_n.max(1)];
        let mut got = 0usize;
        let hr = unsafe { (self.exec)(self.h, f, input.as_ptr(), input.len(), out.as_mut_ptr(), out_n, &mut got) };
        if hr.is_err() { return Err(format!("PawnIO çağrısı başarısız ({:#010X})", hr.0)); }
        out.truncate(got.min(out_n));
        Ok(out)
    }
}

impl Drop for Pawn {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.close)(self.h);
            let _ = FreeLibrary(self.lib);
        }
    }
}
