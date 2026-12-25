//! Windows karşılıkları (GPL-3.0-or-later): bellek, disk, DMI, işlemci kullanımı/frekansı, pil, NVIDIA güç durumu.
//! Hepsi salt okunur ve yönetici hakkı istemez.
use crate::battery::Battery;
use crate::live::{Core, CpuLive};
use std::process::Command;
use std::sync::Mutex;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInstanceIdW, SetupDiGetDeviceInterfaceDetailW, SetupDiGetDevicePropertyW, DIGCF_DEVICEINTERFACE,
    DIGCF_PRESENT, GUID_DEVCLASS_BATTERY, GUID_DEVCLASS_DISPLAY, SP_DEVICE_INTERFACE_DATA,
    SP_DEVICE_INTERFACE_DETAIL_DATA_W, SP_DEVINFO_DATA,
};
use windows::Win32::Devices::Properties::{DEVPKEY_Device_PowerData, DEVPROPTYPE};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDiskFreeSpaceExW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW, PDH_FMT,
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
};
use windows::Win32::System::Power::{
    BatteryInformation, BATTERY_CHARGING, BATTERY_DISCHARGING, BATTERY_INFORMATION, BATTERY_POWER_ON_LINE,
    BATTERY_QUERY_INFORMATION, BATTERY_STATUS, BATTERY_WAIT_STATUS, IOCTL_BATTERY_QUERY_INFORMATION,
    IOCTL_BATTERY_QUERY_STATUS, IOCTL_BATTERY_QUERY_TAG,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_ANY, RRF_RT_REG_SZ};
use windows::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS};
use windows::Win32::System::SystemInformation::{
    GetSystemCpuSetInformation, GetSystemFirmwareTable, GlobalMemoryStatusEx, FIRMWARE_TABLE_PROVIDER, MEMORYSTATUSEX,
    SYSTEM_CPU_SET_INFORMATION,
};
use windows::Win32::System::IO::DeviceIoControl;

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// Arayüz gibi pencereli programlardan çağrılınca konsol penceresi açılmasın.
pub fn hidden(cmd: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
}

// ---- Bellek, disk, kayıt defteri ------------------------------------------------------------

pub fn ram() -> (f64, f64) {
    let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_err() { return (0.0, 0.0); }
    let total = m.ullTotalPhys as f64 / GB;
    (total - m.ullAvailPhys as f64 / GB, total)
}

/// Sistem sürücüsü (genellikle C:).
pub fn disk() -> (f64, f64) {
    let root = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()) + "\\";
    let (mut total, mut free) = (0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(&HSTRING::from(root), None, Some(&mut total), Some(&mut free)) };
    if ok.is_err() || total == 0 { return (0.0, 0.0); }
    ((total - free) as f64 / GB, total as f64 / GB)
}

fn reg_str(sub: &str, val: &str) -> String {
    let mut buf = [0u16; 256];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, &HSTRING::from(sub), &HSTRING::from(val), RRF_RT_REG_SZ, None,
            Some(buf.as_mut_ptr().cast()), Some(&mut len))
    };
    if r.is_err() { return String::new(); }
    let n = (len as usize / 2).saturating_sub(1).min(buf.len());
    String::from_utf16_lossy(&buf[..n]).trim().to_string()
}

/// (üretici, model, anakart)
pub fn dmi() -> (String, String, String) {
    let k = r"HARDWARE\DESCRIPTION\System\BIOS";
    (reg_str(k, "SystemManufacturer"), reg_str(k, "SystemProductName"), reg_str(k, "BaseBoardProduct"))
}

pub fn cpu_name() -> String {
    reg_str(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString")
}

// ---- İşlemci: PDH sayaçları ------------------------------------------------------------------

struct Pdh { q: PDH_HQUERY, util: PDH_HCOUNTER, perf: PDH_HCOUNTER, base: PDH_HCOUNTER, peak: u32 }
// PDH tutamakları süreç geneli; erişim Mutex arkasında.
unsafe impl Send for Pdh {}
static PDH: Mutex<Option<Pdh>> = Mutex::new(None);

fn pdh_open() -> Option<Pdh> {
    unsafe {
        let mut q = PDH_HQUERY::default();
        if PdhOpenQueryW(PCWSTR::null(), 0, &mut q) != 0 { return None; }
        let add = |path: &str| {
            let mut c = PDH_HCOUNTER::default();
            (PdhAddEnglishCounterW(q, &HSTRING::from(path), 0, &mut c) == 0).then_some(c)
        };
        let p = Pdh {
            q,
            util: add(r"\Processor Information(*)\% Processor Utility")?,
            perf: add(r"\Processor Information(*)\% Processor Performance")?,
            // Taban frekansı çekirdek başına: hibritte P ve E çekirdeklerin tabanı farklı.
            base: add(r"\Processor Information(*)\Processor Frequency")?,
            peak: 0,
        };
        PdhCollectQueryData(q);
        // Oran sayaçları iki ölçüm ister: ilk çağrıda kısa bekle.
        std::thread::sleep(std::time::Duration::from_millis(200));
        Some(p)
    }
}

/// Sayaç dizisi: (örnek adı, değer). PDH_FMT_NOCAP100: %100'ü aşan (turbo) değerler kırpılmasın.
fn pdh_array(c: PDH_HCOUNTER) -> Vec<(String, f64)> {
    unsafe {
        let fmt = PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000);
        let (mut size, mut n) = (0u32, 0u32);
        if PdhGetFormattedCounterArrayW(c, fmt, &mut size, &mut n, None) != PDH_MORE_DATA { return Vec::new(); }
        let mut buf = vec![0u64; size as usize / 8 + 1];
        let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        if PdhGetFormattedCounterArrayW(c, fmt, &mut size, &mut n, Some(items)) != 0 { return Vec::new(); }
        std::slice::from_raw_parts(items, n as usize)
            .iter()
            .filter(|it| it.FmtValue.CStatus == 0)
            .map(|it| (it.szName.to_string().unwrap_or_default(), it.FmtValue.Anonymous.doubleValue))
            .collect()
    }
}

/// Mantıksal işlemci → verimlilik sınıfı (hibritte P çekirdekler daha yüksek).
fn efficiency_classes() -> Vec<(u32, u8)> { cpu_sets().into_iter().map(|c| (c.0, c.2)).collect() }

/// (mantıksal işlemci, çekirdek, verimlilik sınıfı)
fn cpu_sets() -> Vec<(u32, u8, u8)> {
    unsafe {
        let mut len = 0u32;
        let _ = GetSystemCpuSetInformation(None, 0, &mut len, None, None);
        if len == 0 { return Vec::new(); }
        let mut buf = vec![0u64; len as usize / 8 + 1];
        let base = buf.as_mut_ptr() as *mut u8;
        if !GetSystemCpuSetInformation(Some(base.cast()), len, &mut len, None, None).as_bool() { return Vec::new(); }
        let mut out = Vec::new();
        let mut off = 0usize;
        while off < len as usize {
            let it = &*(base.add(off) as *const SYSTEM_CPU_SET_INFORMATION);
            if it.Size == 0 { break; }
            let c = &it.Anonymous.CpuSet;
            out.push((c.LogicalProcessorIndex as u32, c.CoreIndex, c.EfficiencyClass));
            off += it.Size as usize;
        }
        out
    }
}

pub fn cpu_live() -> CpuLive {
    let mut g = PDH.lock().unwrap();
    if g.is_none() { *g = pdh_open(); }
    let Some(p) = g.as_mut() else { return CpuLive::default() };
    unsafe { PdhCollectQueryData(p.q); }

    let util = pdh_array(p.util);
    let perf = pdh_array(p.perf);
    let bases = pdh_array(p.base);
    let base_of = |name: &str| bases.iter().find(|x| x.0 == name).map(|x| x.1).unwrap_or(0.0);
    let base = bases.iter().map(|x| x.1).fold(0.0, f64::max);
    // Örnek adları "0,5" (grup,çekirdek), "0,_Total", "_Total".
    let core_id = |name: &str| name.split(',').nth(1).and_then(|n| n.parse::<u32>().ok());

    let classes = efficiency_classes();
    let hybrid = classes.iter().map(|c| c.1).max() != classes.iter().map(|c| c.1).min();
    let top = classes.iter().map(|c| c.1).max();

    let mut cores: Vec<Core> = util.iter().filter_map(|(name, u)| {
        let id = core_id(name)?;
        let kind = if hybrid {
            match classes.iter().find(|c| c.0 == id) { Some(c) if Some(c.1) == top => "P", Some(_) => "E", None => "" }
        } else { "" };
        // "% Processor Performance" her çekirdeğin kendi taban frekansına göre; Windows ise tüm çekirdeklere
        // P tabanını bildiriyor (PDH, CallNtPowerInformation, kayıt defteri; HVCI açıkken CPUID 0x16 = 0).
        // E çekirdeğin gerçek tabanı bilinmediği için frekansı uydurmak yerine boş bırak.
        let f = if kind == "E" { None } else {
            perf.iter().find(|x| x.0 == *name).map(|x| (base_of(name) * x.1 / 100.0).round() as u32).filter(|f| *f > 0)
        };
        Some(Core { id, kind: kind.into(), freq_mhz: f, usage: Some(u.clamp(0.0, 100.0) as f32) })
    }).collect();
    cores.sort_by_key(|c| c.id);

    let total = util.iter().find(|x| x.0 == "_Total").map(|x| x.1.clamp(0.0, 100.0) as f32);
    let freqs: Vec<u32> = cores.iter().filter_map(|c| c.freq_mhz).collect();
    let avg = if freqs.is_empty() { None } else { Some(freqs.iter().sum::<u32>() / freqs.len() as u32) };
    // Windows en yüksek turbo frekansını vermiyor: görülen en yüksek değer (taban frekansından az değil).
    p.peak = p.peak.max(freqs.iter().copied().max().unwrap_or(0)).max(base as u32);
    CpuLive { usage: total, freq_mhz: avg, max_mhz: (p.peak > 0).then_some(p.peak), cores }
}

// ---- NVIDIA güç durumu -----------------------------------------------------------------------

/// NVIDIA ekran kartı D0'daysa "active", D1–D3'teyse "suspended"; kart yoksa None.
pub fn nvidia_state() -> Option<String> {
    unsafe {
        let set = SetupDiGetClassDevsW(Some(&GUID_DEVCLASS_DISPLAY), PCWSTR::null(), None, DIGCF_PRESENT).ok()?;
        let mut found = None;
        for i in 0.. {
            let mut d = SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInfo(set, i, &mut d).is_err() { break; }
            let mut id = [0u16; 512];
            if SetupDiGetDeviceInstanceIdW(set, &d, Some(&mut id), None).is_err() { continue; }
            if !String::from_utf16_lossy(&id).to_uppercase().contains("VEN_10DE") { continue; }
            let mut ty = DEVPROPTYPE::default();
            let mut pd = [0u8; 64];
            if SetupDiGetDevicePropertyW(set, &d, &DEVPKEY_Device_PowerData, &mut ty, Some(&mut pd), None, 0).is_ok() {
                // CM_POWER_DATA: cbSize u32, PD_MostRecentPowerState u32 (1 = D0)
                let state = u32::from_le_bytes([pd[4], pd[5], pd[6], pd[7]]);
                found = Some(if state == 1 { "active" } else { "suspended" }.to_string());
            } else {
                found = Some("active".to_string());
            }
            break;
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
        found
    }
}

// ---- Pil -------------------------------------------------------------------------------------

fn battery_handle() -> Option<HANDLE> {
    unsafe {
        let set = SetupDiGetClassDevsW(Some(&GUID_DEVCLASS_BATTERY), PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE).ok()?;
        let mut did = SP_DEVICE_INTERFACE_DATA { cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
        let r = (|| {
            SetupDiEnumDeviceInterfaces(set, None, &GUID_DEVCLASS_BATTERY, 0, &mut did).ok()?;
            let mut need = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(set, &did, None, 0, Some(&mut need), None);
            if need == 0 { return None; }
            let mut buf = vec![0u64; need as usize / 8 + 1];
            let det = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*det).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            SetupDiGetDeviceInterfaceDetailW(set, &did, Some(det), need, None, None).ok()?;
            CreateFileW(
                PCWSTR((*det).DevicePath.as_ptr()), 0xC000_0000, FILE_SHARE_READ | FILE_SHARE_WRITE, None,
                OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None,
            ).ok()
        })();
        let _ = SetupDiDestroyDeviceInfoList(set);
        r
    }
}

unsafe fn ioctl<I, O: Default>(h: HANDLE, code: u32, input: &I) -> Option<O> {
    let mut out = O::default();
    let mut ret = 0u32;
    DeviceIoControl(
        h, code, Some(input as *const I as *const _), std::mem::size_of::<I>() as u32,
        Some(&mut out as *mut O as *mut _), std::mem::size_of::<O>() as u32, Some(&mut ret), None,
    ).ok()?;
    Some(out)
}

pub fn battery() -> Option<Battery> {
    let h = battery_handle()?;
    let r = unsafe {
        (|| {
            let tag: u32 = ioctl(h, IOCTL_BATTERY_QUERY_TAG, &0u32)?;
            if tag == 0 { return None; }
            let q = BATTERY_QUERY_INFORMATION { BatteryTag: tag, InformationLevel: BatteryInformation, AtRate: 0 };
            let info: BATTERY_INFORMATION = ioctl(h, IOCTL_BATTERY_QUERY_INFORMATION, &q)?;
            let w = BATTERY_WAIT_STATUS { BatteryTag: tag, ..Default::default() };
            let st: BATTERY_STATUS = ioctl(h, IOCTL_BATTERY_QUERY_STATUS, &w)?;

            let full = info.FullChargedCapacity;
            let percent = (full > 0 && st.Capacity != u32::MAX).then(|| (st.Capacity as u64 * 100 / full as u64).min(100) as u32);
            let status = if st.PowerState & BATTERY_CHARGING != 0 { "Charging" }
                else if st.PowerState & BATTERY_DISCHARGING != 0 { "Discharging" }
                else if st.PowerState & BATTERY_POWER_ON_LINE != 0 && percent.is_some_and(|p| p >= 99) { "Full" }
                else { "Not charging" };
            let health = (info.DesignedCapacity > 0 && full > 0)
                .then(|| (full as f64 / info.DesignedCapacity as f64 * 100.0).min(100.0));
            // Rate mW (işaretli); 0x80000000 = bilinmiyor.
            let power_w = (st.Rate != i32::MIN && st.Rate != 0).then(|| st.Rate.unsigned_abs() as f64 / 1000.0);
            let voltage_v = (st.Voltage != u32::MAX && st.Voltage > 0).then(|| st.Voltage as f64 / 1000.0);
            Some(Battery {
                status: status.into(),
                percent,
                health_percent: health,
                // Windows kapasiteyi mWh verir; mAh'a çevirmek için tasarım voltajı bilinmiyor.
                full_mah: None,
                design_mah: None,
                power_w,
                voltage_v,
                cycles: (info.CycleCount > 0).then_some(info.CycleCount),
            })
        })()
    };
    unsafe { let _ = CloseHandle(h); }
    r
}

// ---- Sabit sistem özellikleri (specs.rs) -----------------------------------------------------

/// Kayıt defterinden sayı (REG_DWORD, REG_QWORD ya da küçük REG_BINARY).
fn reg_num(sub: &str, val: &str) -> Option<u64> {
    let mut buf = [0u8; 8];
    let mut len = 8u32;
    let r = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, &HSTRING::from(sub), &HSTRING::from(val), RRF_RT_ANY, None,
            Some(buf.as_mut_ptr().cast()), Some(&mut len))
    };
    r.is_ok().then(|| u64::from_le_bytes(buf))
}

/// (P ya da tek tür çekirdek, E çekirdek, iş parçacığı)
pub fn core_counts() -> (usize, usize, usize) {
    let v = cpu_sets();
    let top = v.iter().map(|c| c.2).max().unwrap_or(0);
    let count = |big: bool| {
        let mut ids: Vec<u8> = v.iter().filter(|c| (c.2 == top) == big).map(|c| c.1).collect();
        ids.sort_unstable();
        ids.dedup();
        ids.len()
    };
    (count(true), count(false), v.len())
}

/// SMBIOS yapıları (8 baytlık başlık atılmış).
pub fn smbios() -> Vec<u8> {
    let rsmb = FIRMWARE_TABLE_PROVIDER(0x5253_4D42);
    unsafe {
        let n = GetSystemFirmwareTable(rsmb, 0, None) as usize;
        let mut buf = vec![0u8; n];
        let got = GetSystemFirmwareTable(rsmb, 0, Some(&mut buf)) as usize;
        if n <= 8 || got != n { return Vec::new(); }
        buf.split_off(8)
    }
}

pub struct GpuInfo { pub name: String, pub driver: String, pub vram: u64 }

pub fn gpus() -> Vec<GpuInfo> {
    let mut out: Vec<GpuInfo> = Vec::new();
    for i in 0..10 {
        let k = format!(r"SYSTEM\CurrentControlSet\Control\Class\{{4d36e968-e325-11ce-bfc1-08002be10318}}\{i:04}");
        let name = reg_str(&k, "DriverDesc");
        if name.is_empty() || name.contains("Microsoft") || out.iter().any(|g| g.name == name) { continue; }
        let vram = reg_num(&k, "HardwareInformation.qwMemorySize").unwrap_or(0);
        out.push(GpuInfo { name, driver: reg_str(&k, "DriverVersion"), vram });
    }
    out
}

/// Takılı iç diskler: "KINGSTON … · 1 TB NVMe". Diski okumak için açmaz (erişim hakkı 0).
pub fn disks() -> Vec<String> {
    let mut out = Vec::new();
    for i in 0..8 {
        let path = HSTRING::from(format!(r"\\.\PhysicalDrive{i}"));
        let Ok(h) = (unsafe {
            CreateFileW(&path, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None)
        }) else { continue };
        let query = |code: u32, input: &[u32]| -> Option<[u8; 1024]> {
            let mut buf = [0u8; 1024];
            let mut ret = 0u32;
            let inp = (!input.is_empty()).then_some(input.as_ptr().cast());
            unsafe { DeviceIoControl(h, code, inp, (input.len() * 4) as u32, Some(buf.as_mut_ptr().cast()), 1024, Some(&mut ret), None) }.ok()?;
            Some(buf)
        };
        let desc = query(0x002D_1400, &[0, 0, 0]); // IOCTL_STORAGE_QUERY_PROPERTY, StorageDeviceProperty
        let geo = query(0x0007_00A0, &[]); // IOCTL_DISK_GET_DRIVE_GEOMETRY_EX
        unsafe { let _ = CloseHandle(h); }
        let Some(d) = desc else { continue };
        let u = |o: usize| u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]) as usize;
        let bus = match u(28) { 17 => "NVMe", 11 => "SATA", 8 => "RAID", 7 | 12 | 13 => continue, _ => "" }; // USB ve kart okuyucu atlanır
        let text = |o: usize| if o == 0 || o >= d.len() { String::new() } else {
            String::from_utf8_lossy(d[o..].split(|b| *b == 0).next().unwrap_or(&[])).trim().to_string()
        };
        let bytes = geo.map(|g| u64::from_le_bytes(g[24..32].try_into().unwrap())).unwrap_or(0) as f64;
        let size = if bytes >= 9.5e11 { format!("{:.1} TB", bytes / 1e12).replace(".0 ", " ").replace('.', ",") } else { format!("{:.0} GB", bytes / 1e9) };
        out.push(format!("{} {} · {size} {bus}", text(u(12)), text(u(16))));
    }
    out
}

/// Ana ekran: "1920 × 1080, 180 Hz"
pub fn display() -> String {
    let mut m = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
    if !unsafe { EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut m) }.as_bool() { return String::new(); }
    format!("{} × {}, {} Hz", m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency)
}

pub fn bios() -> String {
    let k = r"HARDWARE\DESCRIPTION\System\BIOS";
    let d = reg_str(k, "BIOSReleaseDate"); // AA/GG/YYYY
    let p: Vec<&str> = d.split('/').collect();
    let date = if p.len() == 3 { format!(" ({}.{}.{})", p[1], p[0], p[2]) } else { String::new() };
    format!("{}{date}", reg_str(k, "BIOSVersion"))
}

pub fn os() -> String {
    let k = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build = reg_str(k, "CurrentBuild");
    let mut name = reg_str(k, "ProductName");
    // Windows 11 de kayıt defterinde "Windows 10" yazar.
    if build.parse::<u32>().is_ok_and(|b| b >= 22000) { name = name.replace("Windows 10", "Windows 11"); }
    let ubr = reg_num(k, "UBR").map(|u| format!(".{u}")).unwrap_or_default();
    format!("{name} {} ({build}{ubr})", reg_str(k, "DisplayVersion"))
}
