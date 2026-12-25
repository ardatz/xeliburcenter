//! Linux güncellemesi: sistemin paket biçimine uyan paket (`latest.json` içinde "linux-x86_64-pacman/deb/rpm")
//! indirilir, imzası doğrulanır ve `pkexec` ile paket yöneticisine kurdurulur (sistem parola sorar).
//! Servisi paketin kurulum betiği yeniler.
use super::{Update, PUBKEY, REPO};
use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Uygulamayı kuran paket yöneticisi.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Format { Pacman, Deb, Rpm }

impl Format {
    fn platform(self) -> &'static str {
        match self { Self::Pacman => "linux-x86_64-pacman", Self::Deb => "linux-x86_64-deb", Self::Rpm => "linux-x86_64-rpm" }
    }
    fn file(self) -> &'static str {
        match self { Self::Pacman => "xeliburcenter.pkg.tar.zst", Self::Deb => "xeliburcenter.deb", Self::Rpm => "xeliburcenter.rpm" }
    }
    fn install_cmd(self) -> &'static [&'static str] {
        match self {
            Self::Pacman => &["/usr/bin/pacman", "-U", "--noconfirm"],
            Self::Deb => &["/usr/bin/apt-get", "install", "-y"],
            Self::Rpm => &["/usr/bin/dnf", "install", "-y"],
        }
    }
    /// Paket dosyasındaki "ad sürüm".
    fn query(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::Pacman => ("/usr/bin/pacman", &["-Qp"]),
            Self::Deb => ("/usr/bin/dpkg-deb", &["--show", "--showformat=${Package} ${Version}"]),
            Self::Rpm => ("/usr/bin/rpm", &["-qp", "--qf", "%{NAME} %{VERSION}"]),
        }
    }
    /// Kurulu dosyanın sahibi olan paket yöneticisi; elle kopyalanmışsa None.
    fn detect(exe: &Path) -> Option<Self> {
        [(Self::Pacman, "/usr/bin/pacman", "-Qo"), (Self::Deb, "/usr/bin/dpkg", "-S"), (Self::Rpm, "/usr/bin/rpm", "-qf")]
            .into_iter()
            .find(|(_, tool, q)| Command::new(tool).arg(q).arg(exe).output().is_ok_and(|o| o.status.success()))
            .map(|x| x.0)
    }
}

fn format() -> Option<Format> {
    static F: std::sync::OnceLock<Option<Format>> = std::sync::OnceLock::new();
    *F.get_or_init(|| std::env::current_exe().ok().filter(|p| p.starts_with("/usr/bin")).and_then(|p| Format::detect(&p)))
}

/// Yalnız paketle kurulmuş kopya kendini güncelleyebilir.
pub fn supported() -> bool {
    ["/usr/bin/pkexec", "/usr/bin/curl"].iter().all(|p| Path::new(p).exists()) && format().is_some()
}

#[derive(Debug, PartialEq)]
struct Release { version: String, notes: String, url: String, signature: String }

/// "0.1.7" ya da "0.1.7-2" → (0, 1, 7); paket numarası sayılmaz.
fn version(v: &str) -> Option<(u32, u32, u32)> {
    let mut p = v.split('-').next()?.split('.').map(|x| x.parse().ok());
    Some((p.next()??, p.next()??, p.next()??))
}

fn newer(v: &str) -> bool { version(v) > version(env!("CARGO_PKG_VERSION")) }

/// Bu sistem için daha yeni bir paket varsa döner.
fn parse(json: &[u8], platform: &str) -> Result<Option<Release>, String> {
    let j: serde_json::Value = serde_json::from_slice(json).map_err(|e| format!("latest.json okunamadı: {e}"))?;
    let v = j["version"].as_str().ok_or("latest.json içinde sürüm yok")?;
    let p = &j["platforms"][platform];
    let (Some(url), Some(sig)) = (p["url"].as_str(), p["signature"].as_str()) else { return Ok(None) };
    if !newer(v) { return Ok(None); }
    // Paket yalnız bu deponun yayınlarından indirilir.
    if !url.starts_with(&format!("https://github.com/{REPO}/releases/download/")) { return Err("güncelleme adresi beklenmedik".into()); }
    Ok(Some(Release { version: v.into(), notes: j["notes"].as_str().unwrap_or_default().into(), url: url.into(), signature: sig.into() }))
}

fn curl(url: &str, out: Option<&Path>) -> Result<Vec<u8>, String> {
    let mut c = Command::new("/usr/bin/curl");
    c.args(["-fsSL", "--proto", "=https", "--max-time", "300", "--max-filesize", "104857600"]);
    if let Some(o) = out { c.arg("-o").arg(o); }
    let r = c.arg("--").arg(url).output().map_err(|e| format!("curl çalıştırılamadı: {e}"))?;
    match r.status.code() {
        Some(0) => Ok(r.stdout),
        Some(22) => Err("Yayınlanmış sürüm bulunamadı.".into()),
        Some(6 | 7 | 28) => Err("İnternete ulaşılamadı.".into()),
        _ => Err(format!("indirilemedi: {}", String::from_utf8_lossy(&r.stderr).trim())),
    }
}

fn find() -> Result<Option<Release>, String> {
    let f = format().ok_or("paket biçimi tanınmadı")?;
    parse(&curl(&format!("https://github.com/{REPO}/releases/latest/download/latest.json"), None)?, f.platform())
}

pub fn check() -> Result<Option<Update>, String> {
    Ok(find()?.map(|r| Update { version: r.version, notes: r.notes }))
}

fn verify(data: &[u8], signature: &str) -> Result<(), String> {
    let text = |b: &str| STANDARD.decode(b.trim()).ok().and_then(|v| String::from_utf8(v).ok()).ok_or("imza biçimi hatalı");
    let key = PublicKey::decode(&text(PUBKEY)?).map_err(|e| e.to_string())?;
    let sig = Signature::decode(&text(signature)?).map_err(|e| e.to_string())?;
    key.verify(data, &sig, true).map_err(|_| "Paketin imzası doğrulanamadı, kurulmadı.".to_string())
}

/// Yalnız bu kullanıcının erişebildiği, her seferinde sıfırdan açılan klasör.
fn workdir() -> Result<PathBuf, String> {
    let base = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR tanımlı değil")?;
    let d = PathBuf::from(base).join("xeliburcenter-update");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::DirBuilder::new().mode(0o700).create(&d).map_err(|e| e.to_string())?;
    Ok(d)
}

pub fn install(progress: impl Fn(u64)) -> Result<(), String> {
    let r = find()?.ok_or("yeni sürüm yok")?;
    let f = format().ok_or("paket biçimi tanınmadı")?;
    let dir = workdir()?;
    let pkg = dir.join(f.file());
    progress(0);
    curl(&r.url, Some(&pkg))?;
    verify(&std::fs::read(&pkg).map_err(|e| e.to_string())?, &r.signature)?;
    // İmzalı ama eski ya da başka bir paket sunulursa kurma.
    let (tool, args) = f.query();
    let q = Command::new(tool).args(args).arg(&pkg).output().map_err(|e| e.to_string())?;
    let q = String::from_utf8_lossy(&q.stdout);
    match q.split_whitespace().collect::<Vec<_>>()[..] {
        ["xeliburcenter", v] if newer(v) => {}
        _ => return Err("indirilen paket beklenen sürüm değil, kurulmadı".into()),
    }
    progress(100);
    let st = Command::new("/usr/bin/pkexec").args(f.install_cmd()).arg(&pkg).status().map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&dir);
    match st.code() {
        Some(0) => Ok(()),
        Some(126 | 127) => Err("Kurulum iznini onaylamadın.".into()),
        _ => Err("paket kurulumu başarısız oldu".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: &str = "linux-x86_64-deb";

    fn json(v: &str, url: &str) -> Vec<u8> {
        serde_json::json!({ "version": v, "platforms": { "linux-x86_64-deb": { "url": url, "signature": "x" } } }).to_string().into_bytes()
    }

    #[test]
    fn only_newer_packages_from_our_releases() {
        let ok = format!("https://github.com/{REPO}/releases/download/v9.0.0/x.pkg.tar.zst");
        assert_eq!(parse(&json("9.0.0", &ok), D).unwrap().unwrap().version, "9.0.0");
        assert_eq!(parse(&json("0.0.1", &ok), D).unwrap(), None);
        assert_eq!(parse(&json(env!("CARGO_PKG_VERSION"), &ok), D).unwrap(), None);
        assert!(parse(&json("9.0.0", "https://example.com/x"), D).is_err());
        // Yayında yalnız Windows paketi varsa Linux için güncelleme yoktur.
        assert_eq!(parse(br#"{"version":"9.0.0","platforms":{"windows-x86_64":{"url":"a","signature":"b"}}}"#, D).unwrap(), None);
        // Başka biçimin paketi alınmaz.
        assert_eq!(parse(&json("9.0.0", &ok), Format::Rpm.platform()).unwrap(), None);
    }

    #[test]
    fn unsigned_data_is_rejected() {
        assert!(verify(b"paket", "eA==").is_err());
    }

    #[test]
    fn versions_compare_numerically() {
        assert!(version("0.1.10") > version("0.1.9-3"));
        assert_eq!(version("abc"), None);
    }
}
