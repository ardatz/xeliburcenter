//! Windows güç planı: işlemci enerji/performans tercihi (EPP) ve turbo (boost) modu (GPL-3.0-or-later).
//! Linux'taki EPP ve intel_pstate turbo karşılığı. Etkin plana AC ve DC için yazılır, plan yeniden etkinleştirilir.
//! Ayarlar planda gizli olduğu için Denetim Masası'nda görünmez; PowerRead/Write API'leriyle erişilir.
use windows::core::GUID;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::System::Power::{
    PowerGetActiveScheme, PowerReadACValueIndex, PowerReadDCValueIndex, PowerSetActiveScheme, PowerWriteACValueIndex,
    PowerWriteDCValueIndex,
};

const SUB_PROCESSOR: GUID = GUID::from_u128(0x54533251_82be_4824_96c1_47b60b740d00);
/// Enerji/performans tercihi (0 = performans … 100 = tasarruf). PERFEPP1: hibritte ikinci çekirdek sınıfı.
const PERFEPP: GUID = GUID::from_u128(0x36687f9e_e3a5_4dbf_b1dc_15eb381c6863);
const PERFEPP1: GUID = GUID::from_u128(0x36687f9e_e3a5_4dbf_b1dc_15eb381c6864);
/// Turbo (boost) modu: 0 kapalı, 1 etkin, 2 agresif …
const PERFBOOSTMODE: GUID = GUID::from_u128(0xbe337238_0d82_4146_a960_4f3749d470c7);

/// Linux'taki EPP adları ve Windows karşılıkları.
pub const EPP_NAMES: [(&str, u32); 4] = [("performance", 0), ("balance_performance", 33), ("balance_power", 66), ("power", 100)];

pub fn epp_value(name: &str) -> Option<u32> { EPP_NAMES.iter().find(|x| x.0 == name).map(|x| x.1) }
pub fn epp_name(v: u32) -> &'static str {
    EPP_NAMES.iter().min_by_key(|x| (x.1 as i32 - v as i32).unsigned_abs()).map(|x| x.0).unwrap()
}

/// Planın ilk değerleri: (ayar, AC, DC).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PlanSnapshot { pub values: Vec<(String, u32, u32)> }

fn settings() -> [(&'static str, GUID); 3] { [("perfepp", PERFEPP), ("perfepp1", PERFEPP1), ("perfboostmode", PERFBOOSTMODE)] }

fn active() -> Result<GUID, String> {
    unsafe {
        let mut p: *mut GUID = std::ptr::null_mut();
        let r = PowerGetActiveScheme(None, &mut p);
        if r.0 != 0 || p.is_null() { return Err(format!("etkin güç planı okunamadı ({})", r.0)); }
        let g = *p;
        let _ = LocalFree(Some(HLOCAL(p as *mut _)));
        Ok(g)
    }
}

fn read(scheme: &GUID, s: &GUID) -> Option<(u32, u32)> {
    unsafe {
        let (mut ac, mut dc) = (0u32, 0u32);
        if PowerReadACValueIndex(None, Some(scheme), Some(&SUB_PROCESSOR), Some(s), &mut ac).0 != 0 { return None; }
        if PowerReadDCValueIndex(None, Some(scheme), Some(&SUB_PROCESSOR), Some(s), &mut dc) != 0 { return None; }
        Some((ac, dc))
    }
}

fn write(scheme: &GUID, s: &GUID, ac: u32, dc: u32) -> Result<(), String> {
    unsafe {
        let a = PowerWriteACValueIndex(None, scheme, Some(&SUB_PROCESSOR), Some(s), ac).0;
        let d = PowerWriteDCValueIndex(None, scheme, Some(&SUB_PROCESSOR), Some(s), dc);
        if a != 0 || d != 0 { return Err(format!("güç planı ayarı yazılamadı ({a}/{d})")); }
    }
    Ok(())
}

fn apply_scheme(scheme: &GUID) -> Result<(), String> {
    let r = unsafe { PowerSetActiveScheme(None, Some(scheme)) };
    if r.0 != 0 { return Err(format!("güç planı etkinleştirilemedi ({})", r.0)); }
    Ok(())
}

pub fn snapshot() -> Result<PlanSnapshot, String> {
    let g = active()?;
    Ok(PlanSnapshot { values: settings().iter().filter_map(|(n, s)| read(&g, s).map(|(a, d)| (n.to_string(), a, d))).collect() })
}

pub fn restore(snap: &PlanSnapshot) -> Result<(), String> {
    let g = active()?;
    for (n, s) in settings() {
        if let Some((_, ac, dc)) = snap.values.iter().find(|v| v.0 == n) { write(&g, &s, *ac, *dc)?; }
    }
    apply_scheme(&g)
}

/// Şu anki EPP (AC değeri) ve turbo durumu (AC).
pub fn current() -> (Option<&'static str>, Option<bool>) {
    let Ok(g) = active() else { return (None, None) };
    (read(&g, &PERFEPP).map(|v| epp_name(v.0)), read(&g, &PERFBOOSTMODE).map(|v| v.0 != 0))
}

/// `turbo_on_value`: turbo açılırken yazılacak boost modu (ilk değer; kapalıysa 2 = agresif).
pub fn set(epp: Option<&str>, turbo: Option<bool>, turbo_on_value: u32) -> Result<(), String> {
    let g = active()?;
    if let Some(e) = epp {
        let v = epp_value(e).ok_or(format!("geçersiz EPP: {e}"))?;
        write(&g, &PERFEPP, v, v)?;
        let _ = write(&g, &PERFEPP1, v, v); // tek sınıflı işlemcilerde olmayabilir
    }
    if let Some(on) = turbo {
        let v = if on { turbo_on_value } else { 0 };
        write(&g, &PERFBOOSTMODE, v, v)?;
    }
    apply_scheme(&g)
}
