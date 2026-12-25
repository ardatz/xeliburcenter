//! GitHub Releases üzerinden imzalı güncelleme. Yayındaki `latest.json` okunur; paket ancak PUBKEY ile
//! imzalanmışsa kurulur. Windows'ta MSI, Arch tabanlı Linux'ta pacman paketi (bkz. `update_linux.rs`).
use serde::Serialize;

/// "kullanıcı/depo". Boşken güncelleme kapalıdır.
const REPO: &str = "ardatz/xeliburcenter";
/// İmza açık anahtarı (`npx tauri signer generate`). Gizli anahtar depoya girmez.
const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDU2OThGRUMwRjhFRjJDOTUKUldTVkxPLzR3UDZZVnJSNG4rYWZQNUpqV3VXaHJLVDlXRzBWQ29JVk1zZ0c5V292RFhaM0xBUkYK";

#[derive(Serialize)]
pub struct Update { version: String, notes: String }

#[cfg(target_os = "linux")]
#[path = "update_linux.rs"]
mod linux;

pub fn enabled() -> bool {
    if REPO.is_empty() || PUBKEY.is_empty() { return false; }
    #[cfg(target_os = "linux")]
    return linux::supported();
    #[cfg(not(target_os = "linux"))]
    cfg!(windows)
}

#[cfg(windows)]
async fn find(app: &tauri::AppHandle) -> Result<Option<tauri_plugin_updater::Update>, String> {
    use tauri_plugin_updater::UpdaterExt;
    let url = format!("https://github.com/{REPO}/releases/latest/download/latest.json");
    app.updater_builder()
        .endpoints(vec![url.parse().map_err(|e| format!("adres hatalı: {e}"))?]).map_err(|e| e.to_string())?
        .pubkey(PUBKEY)
        .timeout(std::time::Duration::from_secs(300))
        .build().map_err(|e| e.to_string())?
        .check().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_enabled() -> bool { enabled() }

/// Yeni sürüm varsa döner. Hiçbir şey indirmez.
#[tauri::command]
pub async fn update_check(app: tauri::AppHandle) -> Result<Option<Update>, String> {
    if !enabled() { return Ok(None); }
    #[cfg(windows)]
    return Ok(find(&app).await?.map(|u| Update { version: u.version.clone(), notes: u.body.clone().unwrap_or_default() }));
    #[cfg(target_os = "linux")]
    {
        let _ = app;
        return tauri::async_runtime::spawn_blocking(linux::check).await.map_err(|e| e.to_string())?;
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    { let _ = app; Ok(None) }
}

/// İndirir, imzayı doğrular, kurulumu başlatır. Başarılıysa program kapanır, kurulum bitince yeniden açılır.
#[tauri::command]
pub async fn update_install(app: tauri::AppHandle) -> Result<(), String> {
    if !enabled() { return Err("güncelleme kapalı".into()); }
    #[cfg(windows)]
    {
        use tauri::Emitter;
        let u = find(&app).await?.ok_or("yeni sürüm yok")?;
        let (h, mut got, mut last) = (app.clone(), 0u64, u64::MAX);
        u.download_and_install(move |n, total| {
            got += n as u64;
            let p = total.filter(|t| *t > 0).map(|t| (got * 100 / t).min(100)).unwrap_or(0);
            if p != last { last = p; let _ = h.emit("update-progress", p); }
        }, || {}).await.map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "linux")]
    {
        use tauri::Emitter;
        let h = app.clone();
        tauri::async_runtime::spawn_blocking(move || linux::install(|p| { let _ = h.emit("update-progress", p); }))
            .await.map_err(|e| e.to_string())??;
        app.restart();
    }
    #[allow(unreachable_code)]
    {
        let _ = app;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use minisign_verify::{PublicKey, Signature};

    fn text(b64: &str) -> String { String::from_utf8(STANDARD.decode(b64.trim()).unwrap()).unwrap() }

    /// Yayından önce: `XC_YAYIN=target/yayin` klasöründeki MSI, PUBKEY ile doğrulanmalı; bozuk dosya reddedilmeli.
    #[test]
    fn release_signature_matches_pubkey() {
        let key = PublicKey::decode(&text(super::PUBKEY)).expect("açık anahtar okunmalı");
        let Ok(dir) = std::env::var("XC_YAYIN") else { return };
        let dir = std::path::Path::new(&dir);
        let j: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("latest.json")).unwrap()).unwrap();
        let p = &j["platforms"]["windows-x86_64"];
        let sig = Signature::decode(&text(p["signature"].as_str().unwrap())).unwrap();
        let mut msi = std::fs::read(dir.join(p["url"].as_str().unwrap().rsplit('/').next().unwrap())).unwrap();
        key.verify(&msi, &sig, true).expect("imza tutmalı");
        msi[1000] ^= 1;
        assert!(key.verify(&msi, &sig, true).is_err());
        println!("imza dogrulandi: v{}", j["version"]);
    }
}
