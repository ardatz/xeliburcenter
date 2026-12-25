// Release derlemesinde ek konsol penceresi açma.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod update;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
#[cfg(not(target_os = "linux"))]
use tauri::menu::{Menu, MenuItem};
#[cfg(not(target_os = "linux"))]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, WindowEvent};
use xcore::acpi::PowerMode;
use xcore::cpu::CpuSetting;
use xcore::powersave::PowerSaveMode;
use xcore::proto::{FanSetting, HistorySample, LedSetting, Request, Response, ServiceStatus, DEFAULT_SOCKET};
use xcore::{client, info, live};

fn socket() -> PathBuf {
    std::env::var_os("XELIBURCENTER_SOCKET").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(DEFAULT_SOCKET))
}

fn call(req: Request) -> Result<Response, String> {
    client::request(&socket(), &req).map_err(|e| format!("servise bağlanılamadı ({e})"))
}

fn send(req: Request) -> Result<(), String> {
    match call(req)? {
        Response::Ok => Ok(()),
        Response::Error { message } => Err(message),
        Response::Status { .. } | Response::History { .. } => Err("beklenmeyen yanıt".into()),
    }
}

// Bloklayan soket/proc çağrıları ayrı iş parçacığında çalışır; arayüz donmaz.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn status() -> Result<ServiceStatus, String> {
    blocking(|| match call(Request::Status)? {
        Response::Status { status } => Ok(status),
        Response::Error { message } => Err(message),
        Response::Ok | Response::History { .. } => Err("beklenmeyen yanıt".into()),
    })
    .await?
}

#[tauri::command]
async fn history() -> Result<Vec<HistorySample>, String> {
    blocking(|| match call(Request::History)? {
        Response::History { samples } => Ok(samples),
        Response::Error { message } => Err(message),
        _ => Err("beklenmeyen yanıt".into()),
    })
    .await?
}

#[tauri::command]
async fn system_info() -> Result<info::SystemInfo, String> {
    blocking(info::collect).await
}

#[tauri::command]
async fn system_specs() -> Result<Vec<xcore::specs::Spec>, String> {
    blocking(xcore::specs::collect).await
}

#[tauri::command]
async fn live_stats() -> Result<live::Live, String> {
    blocking(live::collect).await
}

#[tauri::command]
async fn set_power(mode: PowerMode) -> Result<(), String> {
    blocking(move || send(Request::SetPower { mode })).await?
}

#[tauri::command]
async fn set_fan(setting: FanSetting) -> Result<(), String> {
    blocking(move || send(Request::SetFan { setting })).await?
}

#[tauri::command]
async fn set_cpu(setting: CpuSetting) -> Result<(), String> {
    blocking(move || send(Request::SetCpu { setting })).await?
}

#[tauri::command]
async fn set_powersave(mode: PowerSaveMode) -> Result<(), String> {
    blocking(move || send(Request::SetPowerSave { mode })).await?
}

#[tauri::command]
async fn set_led(setting: LedSetting) -> Result<(), String> {
    blocking(move || send(Request::SetLed { setting })).await?
}

// ───────── Pencere, kompakt mod ve sistem tepsisi ─────────
/// Kompakt pencere boyutu (mantıksal piksel).
const COMPACT_SIZE: (f64, f64) = (380.0, 640.0);
/// Geniş pencerenin en küçük boyutu: içerik 860x620 + özel başlık çubuğu (32).
const WIDE_MIN: (f64, f64) = (860.0, 652.0);
const WIDE_DEFAULT: (f64, f64) = (1000.0, 772.0);

#[derive(Default)]
struct Shell {
    /// Tepsi simgesi kurulabildi mi? Kurulamadıysa ✕ tepsiye değil görev çubuğuna küçültür (pencere kaybolmasın).
    tray_ok: AtomicBool,
    compact: AtomicBool,
    wide_size: Mutex<Option<(f64, f64)>>,
    /// Tepsi menüsündeki "Kompakt aç": yazısını arayüz seçili dilde bildirir.
    #[cfg(not(target_os = "linux"))]
    tray_compact: Mutex<Option<MenuItem<tauri::Wry>>>,
}

fn main_window(app: &AppHandle) -> Option<tauri::WebviewWindow> {
    app.get_webview_window("main")
}

/// Kompakt / geniş mod: pencere boyutunu değiştirir, arayüze `xc-mode` olayını yollar.
fn apply_mode(app: &AppHandle, compact: bool) {
    let Some(w) = main_window(app) else { return };
    let sh = app.state::<Shell>();
    let was = sh.compact.swap(compact, Ordering::SeqCst);
    let _ = w.unmaximize();
    if compact {
        if !was {
            if let (Ok(sz), Ok(sf)) = (w.inner_size(), w.scale_factor()) {
                *sh.wide_size.lock().unwrap() = Some((sz.width as f64 / sf, sz.height as f64 / sf));
            }
        }
        // En küçük boyut önce değişmeli; yoksa eski alt sınır küçülmeyi engeller.
        let _ = w.set_min_size(Some(LogicalSize::new(340.0, 480.0)));
        let _ = w.set_size(LogicalSize::new(COMPACT_SIZE.0, COMPACT_SIZE.1));
    } else {
        let _ = w.set_min_size(Some(LogicalSize::new(WIDE_MIN.0, WIDE_MIN.1)));
        let (ww, hh) = sh.wide_size.lock().unwrap().unwrap_or(WIDE_DEFAULT);
        let _ = w.set_size(LogicalSize::new(ww.max(WIDE_MIN.0), hh.max(WIDE_MIN.1)));
    }
    let _ = app.emit("xc-mode", compact);
    place_window(app);
}


/// Pencere konumu: geniş mod ekranın ortasında, kompakt mod sağ altta.
/// Wayland'de uygulama kendi penceresini yerleştiremez; KDE'de KWin'e küçük bir betik yükletip taşıtırız.
#[cfg(target_os = "linux")]
fn place_window(app: &AppHandle) {
    let sh = app.state::<Shell>();
    let compact = sh.compact.load(Ordering::SeqCst);
    let (w, h) = if compact { COMPACT_SIZE } else {
        let (ww, hh) = sh.wide_size.lock().unwrap().unwrap_or(WIDE_DEFAULT);
        (ww.max(WIDE_MIN.0), hh.max(WIDE_MIN.1))
    };
    // Boyut değişimi ve pencerenin görünmesi eşzamansız; konum iki kez uygulanır.
    std::thread::spawn(move || {
        for ms in [150u64, 450] {
            std::thread::sleep(std::time::Duration::from_millis(ms));
            let _ = run_kwin_place(compact, w, h);
        }
    });
}

/// Windows / macOS: uygulama kendi penceresini yerleştirebilir. Görev çubuğu hariç çalışma alanında
/// kompakt mod sağ altta (12 px boşluk), geniş mod ortada. Boyut değişimi eşzamansız olduğundan kısa bir
/// beklemeden sonra gerçek pencere boyutuyla hesaplanır.
#[cfg(not(target_os = "linux"))]
fn place_window(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        for ms in [60u64, 250] {
            std::thread::sleep(std::time::Duration::from_millis(ms));
            let Some(w) = main_window(&app) else { return };
            let compact = app.state::<Shell>().compact.load(Ordering::SeqCst);
            let (Ok(Some(mon)), Ok(size)) = (w.current_monitor(), w.outer_size()) else { continue };
            let area = mon.work_area();
            let m = (12.0 * mon.scale_factor()).round() as i32;
            let (aw, ah) = (area.size.width as i32, area.size.height as i32);
            let (ww, wh) = (size.width as i32, size.height as i32);
            let (x, y) = if compact {
                (area.position.x + aw - ww - m, area.position.y + ah - wh - m)
            } else {
                (area.position.x + (aw - ww) / 2, area.position.y + (ah - wh) / 2)
            };
            let _ = w.set_position(tauri::PhysicalPosition::new(x.max(area.position.x), y.max(area.position.y)));
        }
    });
}

#[cfg(target_os = "linux")]
fn run_kwin_place(compact: bool, w: f64, h: f64) -> Result<(), Box<dyn std::error::Error>> {
    const NAME: &str = "xeliburcenter-place";
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let path = dir.join("xeliburcenter-place.js");
    let script = format!(
        r#"(function () {{
  var MODE = "{mode}", W = {w}, H = {h}, M = 12;
  var list = workspace.windowList ? workspace.windowList() : workspace.clientList();
  for (var i = 0; i < list.length; i++) {{
    var c = list[i];
    var id = (c.resourceClass + " " + c.resourceName + " " + c.desktopFileName).toLowerCase();
    if (id.indexOf("xeliburcenter") < 0 || !c.normalWindow) continue;
    var a = workspace.clientArea(KWin.PlacementArea, c);
    var x = MODE === "compact" ? a.x + a.width - W - M : a.x + (a.width - W) / 2;
    var y = MODE === "compact" ? a.y + a.height - H - M : a.y + (a.height - H) / 2;
    c.frameGeometry = {{ x: Math.round(x), y: Math.round(y), width: Math.round(W), height: Math.round(H) }};
  }}
}})();
"#,
        mode = if compact { "compact" } else { "wide" }, w = w.round(), h = h.round()
    );
    std::fs::write(&path, script)?;
    let conn = zbus::blocking::Connection::session()?;
    // Önceki betiği kaldır, yenisini yükle ve çalıştır.
    let _ = conn.call_method(Some("org.kde.KWin"), "/Scripting", Some("org.kde.kwin.Scripting"), "unloadScript", &(NAME,));
    let reply = conn.call_method(Some("org.kde.KWin"), "/Scripting", Some("org.kde.kwin.Scripting"), "loadScript", &(path.to_string_lossy().as_ref(), NAME))?;
    let id: i32 = reply.body().deserialize()?;
    conn.call_method(Some("org.kde.KWin"), format!("/Scripting/Script{id}").as_str(), Some("org.kde.kwin.Script"), "run", &())?;
    Ok(())
}

fn show_window(app: &AppHandle) {
    if let Some(w) = main_window(app) {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        let _ = app.emit("xc-visible", true);
    }
    place_window(app);
}

fn hide_window(app: &AppHandle) {
    if let Some(w) = main_window(app) {
        let _ = w.hide();
        let _ = app.emit("xc-visible", false);
    }
}

/// ✕: tepsi varsa pencereyi gizler (uygulama çalışmaya devam eder), yoksa görev çubuğuna küçültür.
fn close_to_tray(app: &AppHandle) {
    if app.state::<Shell>().tray_ok.load(Ordering::SeqCst) {
        hide_window(app);
    } else if let Some(w) = main_window(app) {
        let _ = w.minimize();
    }
}

#[tauri::command]
fn win_minimize(app: AppHandle) {
    if let Some(w) = main_window(&app) { let _ = w.minimize(); }
}

#[tauri::command]
fn win_toggle_maximize(app: AppHandle) {
    if let Some(w) = main_window(&app) {
        if w.is_maximized().unwrap_or(false) { let _ = w.unmaximize(); } else { let _ = w.maximize(); }
    }
}

#[tauri::command]
fn win_is_maximized(app: AppHandle) -> bool {
    main_window(&app).map(|w| w.is_maximized().unwrap_or(false) || w.is_fullscreen().unwrap_or(false)).unwrap_or(false)
}

#[tauri::command]
fn win_close(app: AppHandle) { close_to_tray(&app); }

#[tauri::command]
fn win_set_compact(app: AppHandle, compact: bool) { apply_mode(&app, compact); }

#[tauri::command]
fn win_is_compact(app: AppHandle) -> bool { app.state::<Shell>().compact.load(Ordering::SeqCst) }

/// Tepsi menüsünün yazısı (Linux'ta menü yok).
#[tauri::command]
fn set_tray_text(app: AppHandle, compact: String) {
    #[cfg(not(target_os = "linux"))]
    if let Some(i) = app.state::<Shell>().tray_compact.lock().unwrap().as_ref() { let _ = i.set_text(compact); }
    #[cfg(target_os = "linux")]
    let _ = (app, compact);
}

#[tauri::command]
fn app_quit(app: AppHandle) { app.exit(0); }

/// Başlık çubuğu düğmelerinin nasıl çizileceği: işletim sistemi, Linux'ta masaüstü ve düğme düzeni.
#[derive(serde::Serialize)]
struct WinStyle {
    /// "windows" | "macos" | "linux"
    os: &'static str,
    /// Linux'ta "kde" | "gnome" | "other"
    wm: String,
    left: Vec<String>,
    right: Vec<String>,
    /// Pencere dekorasyonunun simge stili (Klassy ve türevlerinde: "fluent", "redmond", "breeze" …); bilinmiyorsa boş.
    icons: String,
}

/// KDE ayarını `kreadconfig6` ile okur (kademeli yapılandırmayı ve varsayılanları da görür); yoksa None.
fn kread(file: &str, group: &str, key: &str) -> Option<String> {
    let out = std::process::Command::new("kreadconfig6").args(["--file", file, "--group", group, "--key", key]).output().ok()?;
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !v.is_empty()).then_some(v)
}

/// Klassy tabanlı dekorasyonun (kwin'de breeze dışında bir kitaplık + klassyrc) simge stilini okur.
fn klassy_icons() -> String {
    let Some(home) = std::env::var_os("HOME") else { return String::new() };
    let home = PathBuf::from(home);
    let lib = kread("kwinrc", "org.kde.kdecoration2", "library").unwrap_or_default();
    if lib == "org.kde.xsenkie" { return "xsenkie".into(); }
    if lib.is_empty() || lib == "org.kde.breeze" { return String::new(); }
    let rc = std::fs::read_to_string(home.join(".config/klassy/klassyrc")).unwrap_or_default();
    rc.lines().find_map(|l| l.trim().strip_prefix("ButtonIconStyle="))
        .map(|v| v.trim().trim_start_matches("Style").to_lowercase())
        .unwrap_or_default()
}

/// KDE'nin kwinrc dosyasındaki harfli düzeni (I=küçült, A=büyüt, X=kapat) okur.
fn kde_layout() -> Option<(Vec<String>, Vec<String>)> {
    let map = |s: &str| s.chars().filter_map(|c| match c { 'I' => Some("minimize"), 'A' => Some("maximize"), 'X' => Some("close"), _ => None }).map(String::from).collect::<Vec<_>>();
    if let (Some(l), Some(r)) = (kread("kwinrc", "org.kde.kdecoration2", "ButtonsOnLeft"), kread("kwinrc", "org.kde.kdecoration2", "ButtonsOnRight")) {
        return Some((map(&l), map(&r)));
    }
    let home = std::env::var_os("HOME")?;
    let text = std::fs::read_to_string(PathBuf::from(home).join(".config/kwinrc")).ok()?;
    let (mut in_sec, mut left, mut right) = (false, None, None);
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') { in_sec = l == "[org.kde.kdecoration2]"; continue; }
        if !in_sec { continue; }
        if let Some(v) = l.strip_prefix("ButtonsOnLeft=") { left = Some(v.to_string()); }
        if let Some(v) = l.strip_prefix("ButtonsOnRight=") { right = Some(v.to_string()); }
    }
    // Ayar yoksa Breeze varsayılanı: sağda küçült, büyüt, kapat.
    Some((map(&left.unwrap_or_else(|| "MS".into())), map(&right.unwrap_or_else(|| "HIAX".into()))))
}

/// GNOME'un button-layout ayarı, ör. "appmenu:minimize,maximize,close".
fn gnome_layout() -> Option<(Vec<String>, Vec<String>)> {
    let out = std::process::Command::new("gsettings").args(["get", "org.gnome.desktop.wm.preferences", "button-layout"]).output().ok()?;
    if !out.status.success() { return None; }
    let raw = String::from_utf8_lossy(&out.stdout).trim().trim_matches('\'').to_string();
    let (l, r) = raw.split_once(':')?;
    let pick = |s: &str| s.split(',').filter(|n| matches!(*n, "minimize" | "maximize" | "close")).map(String::from).collect::<Vec<_>>();
    Some((pick(l), pick(r)))
}

#[tauri::command]
fn win_style() -> WinStyle {
    let all = || vec!["minimize".to_string(), "maximize".to_string(), "close".to_string()];
    if cfg!(target_os = "windows") {
        return WinStyle { os: "windows", wm: String::new(), left: vec![], right: all(), icons: String::new() };
    }
    if cfg!(target_os = "macos") {
        return WinStyle { os: "macos", wm: String::new(), left: vec!["close".into(), "minimize".into(), "maximize".into()], right: vec![], icons: String::new() };
    }
    let desk = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
    let (wm, layout) = if desk.contains("kde") { ("kde", kde_layout()) }
        else if desk.contains("gnome") || desk.contains("unity") || desk.contains("budgie") { ("gnome", gnome_layout()) }
        else { ("other", None) };
    let (left, right) = match layout {
        Some((l, r)) if !(l.is_empty() && r.is_empty()) => (l, r),
        _ => (vec![], all()),
    };
    let icons = if wm == "kde" { klassy_icons() } else { String::new() };
    WinStyle { os: "linux", wm: wm.into(), left, right, icons }
}

#[cfg(not(target_os = "linux"))]
fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    // Linux'ta (libappindicator) tıklama olayı gelmez; her tık bu menüyü açar. Tek madde: kompakt aç.
    let compact = MenuItem::with_id(app, "compact", "Kompakt aç", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&compact])?;
    *app.state::<Shell>().tray_compact.lock().unwrap() = Some(compact.clone());
    let mut b = TrayIconBuilder::with_id("main")
        .tooltip("Xeliburcenter")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "compact" => { apply_mode(app, true); show_window(app); }
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            // Sol tık: pencere açıksa gizle, değilse kompakt modda aç.
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                let app = tray.app_handle();
                let visible = main_window(app).map(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false)).unwrap_or(false);
                if visible { hide_window(app); } else { apply_mode(app, true); show_window(app); }
            }
        });
    if let Some(icon) = app.default_window_icon() { b = b.icon(icon.clone()); }
    b.build(app)?;
    Ok(())
}


/// Linux: libappindicator tıklama olayı vermediği için StatusNotifierItem'ı (KDE tepsisi) doğrudan D-Bus'ta sunarız.
/// Sol tık (Activate) ve sağ tık (ContextMenu) menü açmadan doğrudan kompakt modu açar.
#[cfg(target_os = "linux")]
mod sni {
    use super::*;

    pub struct Item { app: AppHandle, icon: (i32, i32, Vec<u8>) }

    fn open_compact(app: &AppHandle) { apply_mode(app, true); show_window(app); }

    #[zbus::interface(name = "org.kde.StatusNotifierItem")]
    impl Item {
        fn activate(&self, _x: i32, _y: i32) {
            // Sol tık: pencere açıksa gizle, değilse kompakt aç.
            let visible = main_window(&self.app).map(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false)).unwrap_or(false);
            if visible { hide_window(&self.app); } else { open_compact(&self.app); }
        }
        fn context_menu(&self, _x: i32, _y: i32) { open_compact(&self.app); }
        fn secondary_activate(&self, _x: i32, _y: i32) { open_compact(&self.app); }
        fn scroll(&self, _delta: i32, _orientation: &str) {}

        #[zbus(property)] fn category(&self) -> String { "ApplicationStatus".into() }
        #[zbus(property)] fn id(&self) -> String { "xeliburcenter".into() }
        #[zbus(property)] fn title(&self) -> String { "Xeliburcenter".into() }
        #[zbus(property)] fn status(&self) -> String { "Active".into() }
        #[zbus(property)] fn window_id(&self) -> u32 { 0 }
        #[zbus(property)] fn item_is_menu(&self) -> bool { false }
        #[zbus(property)] fn icon_name(&self) -> String { String::new() }
        #[zbus(property)] fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> { vec![self.icon.clone()] }
        #[zbus(property)] fn tool_tip(&self) -> (String, Vec<(i32, i32, Vec<u8>)>, String, String) {
            (String::new(), vec![], "Xeliburcenter".into(), String::new())
        }
    }

    pub fn build(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
        let img = app.default_window_icon().ok_or("uygulama simgesi yok")?;
        // RGBA → ARGB32 (ağ bayt sırası)
        let mut data = Vec::with_capacity(img.rgba().len());
        for px in img.rgba().chunks_exact(4) { data.extend_from_slice(&[px[3], px[0], px[1], px[2]]); }
        let item = Item { app: app.handle().clone(), icon: (img.width() as i32, img.height() as i32, data) };
        let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
        let conn = zbus::blocking::connection::Builder::session()?
            .name(name.as_str())?
            .serve_at("/StatusNotifierItem", item)?
            .build()?;
        conn.call_method(
            Some("org.kde.StatusNotifierWatcher"), "/StatusNotifierWatcher", Some("org.kde.StatusNotifierWatcher"),
            "RegisterStatusNotifierItem", &name.as_str(),
        )?;
        // Bağlantı uygulama boyunca açık kalmalı.
        std::mem::forget(conn);
        Ok(())
    }
}

/// Tek örnek (Windows): ilk açılan, adlı bir kilit ve "göster" olayı oluşturur. İkinci açılan kilidi
/// dolu bulursa olayı tetikleyip hemen çıkar; ilk örnek pencereyi (tepsideyse de) öne getirir.
#[cfg(windows)]
mod single {
    use windows::core::w;
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE,
    };

    /// İlk örnekse "göster" olayının tutamacını döndürür; değilse ilk örneği uyandırıp `None`.
    pub fn acquire() -> Option<usize> {
        unsafe {
            let mutex = CreateMutexW(None, false, w!("Local\\xeliburcenter-ui")).ok()?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, w!("Local\\xeliburcenter-ui-goster")) {
                    let _ = SetEvent(ev);
                }
                return None;
            }
            let _ = mutex; // HANDLE kapanmaz: kilit süreç boyunca tutulur
            let ev = CreateEventW(None, false, false, w!("Local\\xeliburcenter-ui-goster")).ok()?;
            Some(ev.0 as usize)
        }
    }

    /// Olay her tetiklendiğinde `f` çağrılır.
    pub fn listen(ev: usize, f: impl Fn() + Send + 'static) {
        std::thread::spawn(move || loop {
            if unsafe { WaitForSingleObject(HANDLE(ev as _), INFINITE) } != WAIT_OBJECT_0 { return }
            f();
        });
    }
}

fn main() {
    #[cfg(windows)]
    let show_event = match single::acquire() {
        Some(ev) => Some(ev),
        None => return, // zaten açık: o pencere öne geldi
    };
    let builder = tauri::Builder::default();
    #[cfg(windows)]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    builder
        .manage(Shell::default())
        .setup(move |app| {
            #[cfg(target_os = "linux")]
            let tray = sni::build(app).map_err(|e| e.to_string());
            #[cfg(not(target_os = "linux"))]
            let tray = build_tray(app).map_err(|e| e.to_string());
            match tray {
                Ok(()) => app.state::<Shell>().tray_ok.store(true, Ordering::SeqCst),
                Err(e) => eprintln!("sistem tepsisi kurulamadı ({e}); ✕ görev çubuğuna küçültür"),
            }
            place_window(app.handle());
            #[cfg(windows)]
            if let Some(ev) = show_event {
                let h = app.handle().clone();
                single::listen(ev, move || {
                    let h2 = h.clone();
                    let _ = h.run_on_main_thread(move || show_window(&h2));
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                // Alt+F4 / sistem kapatma isteği de tepsiye küçültür.
                api.prevent_close();
                close_to_tray(window.app_handle());
            }
        })
        .invoke_handler(tauri::generate_handler![
            status, history, system_info, system_specs, live_stats, update::update_enabled, update::update_check, update::update_install,
            set_power, set_fan, set_led, set_cpu, set_powersave,
            win_minimize, win_toggle_maximize, win_close, win_set_compact, win_is_compact, win_is_maximized, win_style, set_tray_text, app_quit
        ])
        .run(tauri::generate_context!())
        .expect("Tauri uygulaması başlatılamadı");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win_style_dump() {
        let s = win_style();
        println!("os={} wm={} left={:?} right={:?} icons={:?}", s.os, s.wm, s.left, s.right, s.icons);
    }
}
