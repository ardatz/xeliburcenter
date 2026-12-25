# Xeliburcenter

[English](README.md)

Casper Excalibur dizüstü bilgisayarlar için Windows ve Linux kontrol merkezi: fan eğrileri, klavye RGB, güç modu, işlemci güç profilleri (PL1/PL2) ve canlı donanım bilgisi. Rust ve Tauri ile yazıldı.

> Bağımsız bir topluluk projesidir. Casper Bilgisayar Sistemleri A.Ş. ile bağlantısı yoktur ve onun tarafından desteklenmez. *Casper*, *Excalibur* ve *NVIDIA* ilgili sahiplerinin ticari markalarıdır; yalnızca uyumluluğu belirtmek için kullanılmıştır.
> Donanıma doğrudan yazar. Kullanım tamamen kendi sorumluluğundadır, hiçbir garanti verilmez.

Test edilen cihazlar:

- Casper Excalibur G870 (i5-12450H, RTX 4060): Windows 11 ve CachyOS / KDE Plasma (Wayland)
- Casper Excalibur G770 (i5-12450H, RTX 3050): Windows 11
 Ubuntu/Debian ve Fedora paketleri yalnız derlenir, donanımda denenmedi.

## Ekran görüntüleri

*Arayüz önizlemesinden, örnek verilerle.*

| | |
|---|---|
| ![Ana sayfa](docs/screenshots/home.jpg) | ![İşlemci](docs/screenshots/processor.jpg) |
| ![Fanlar](docs/screenshots/fans.jpg) | ![RGB klavye](docs/screenshots/keyboard.jpg) |
| ![Ekran kartı](docs/screenshots/graphics.jpg) | ![Geçmiş](docs/screenshots/history.jpg) |
| ![Ayarlar](docs/screenshots/settings.jpg) | |

## Özellikler

- **Fanlar:** otomatik, hazır eğriler (Sessiz / Dengeli / Turbo), sürükleyerek düzenlenen özel eğri, sabit hız. Her zaman geçerli güvenlik: en düşük %20, 90 °C'de %100 (85 °C altına inene kadar sürer), sıcaklık okunamazsa %100.
- **Güç modu:** Sessiz / Dengeli / Turbo (EC, ACPI/WMI üzerinden).
- **İşlemci:** RAPL PL1/PL2, enerji tercihi (EPP) ve turbo. Hazır profiller üretici sınırını aşmaz; "Özel" profilde PL1 en çok 115 W, PL2 en çok 140 W.
- **Kayıtlı özel profiller:** İşlemci, fan eğrisi ve RGB için "Özel 1, Özel 2 …" gibi adlandırılmış profiller; metin olarak dışa/içe aktarma.
- **RGB klavye:** tek renk efektleri, 3 bölge, parlaklık, kapatma.
- **Canlı bilgi:** çekirdek bazında frekans, işlemci paket gücü (W), ekran kartı, bellek, pil sağlığı; son 2 saatin güç ve sıcaklık grafiği.
- **Arayüz:** çerçevesiz pencere, sistem tepsisi (✕ tepsiye küçültür), tepsiden açılan kompakt mod, 10 renk teması.

## Mimari

| Parça | Görev |
|---|---|
| `crates/xcore` | Ortak kütüphane: ACPI/WMI, EC, fan mantığı, RAPL, pil, protokol |
| `crates/xservice` | `xeliburcenterd`: root servis (systemd). Donanıma yazan tek parça; fanları ve limitleri denetler |
| `crates/xcli` | `xeliburcenter`: komut satırı (`ctl` alt komutları servisle konuşur) |
| `ui/` | Tauri 2 arayüzü (`ui/src` düz HTML/CSS/JS, paketleyici yok) |

Arayüz ve komut satırı root gerektirmez; `/run/xeliburcenter/daemon.sock` üzerinden servisle konuşur. Soket `xeliburcenter` grubuna açıktır.

## Windows

[Son sürümün](https://github.com/ardatz/xeliburcenter/releases/latest) MSI dosyasını indirip kur. Servis ve donanım erişimi için gereken PawnIO sürücüsü paketin içindedir. Yeni sürümler uygulamada Ayarlar > Güncelleme bölümünden kurulur.

Arayüz dilleri: Türkçe, English, Deutsch, Español, Français, Italiano, Português, Русский.

Denenen cihaz: Casper Excalibur G870, Windows 11. Başka modelde deneme yapılmadı.

Kaynaktan derleme: `scripts/msi-derle.ps1`

## Linux'a kurulum

Dağıtımına uyan paketi [son yayından](https://github.com/ardatz/xeliburcenter/releases/latest) indir. Tek pakette uygulama, arka plan servisi ve komut satırı aracı birlikte gelir; kurulum servisi kendisi hazırlar ve seni `xeliburcenter` grubuna ekler. İlk kurulumdan sonra bir kez oturumu kapatıp aç.

| Dağıtım | Dosya | Kurulum |
|---|---|---|
| Arch / CachyOS | `.pkg.tar.zst` | `sudo pacman -U ./xeliburcenter-*.pkg.tar.zst` |
| Ubuntu / Debian | `.deb` | `sudo apt install ./Xeliburcenter_*.deb` |
| Fedora | `.rpm` | `sudo dnf install ./Xeliburcenter-*.rpm` |

Uygulamadaki Ayarlar > Güncelleme, kurulum biçimine uyan paketi seçer, imzasını doğrular ve kurmadan önce parolanı sorar.

Donanım erişimi iki çekirdek modülü ister. Paketler bunları kendisi halleder:

| | Fan kontrolü | RGB, güç modu, fan devri |
|---|---|---|
| Arch / CachyOS | `ec_sys` (çekirdekte var) | `acpi_call-dkms` (bağımlılık) |
| Ubuntu / Debian | `xeliburcenter_ec` (paket derler) | `acpi-call-dkms` (bağımlılık) |
| Fedora | `xeliburcenter_ec` (paket derler) | `acpi_call` (paketin içinde, paket derler) |

`xeliburcenter_ec`, `packaging/kmod/ec` içindeki küçük bir modül: yalnız iki fan hedef kaydına yazmaya izin verir.

### Fedora

**Fedora kurulu donanımda denenmedi.** Kurulum ve modül derlemesi kapsayıcıda kontrol edildi.

1. Paketi kur: `sudo dnf install ./Xeliburcenter-*.rpm`
2. Bilgisayarı yeniden başlat.
3. Kontrol et: `lsmod | grep -E "xeliburcenter_ec|acpi_call"` ikisini de göstermeli, sonra `xeliburcenter ctl status` sıcaklık ve fan devirlerini yazmalı.

`dnf` paketle birlikte yeni bir çekirdek kurduysa önce onunla yeniden başlat. Modüller yoksa `sudo sh /usr/lib/xeliburcenter/kmod-setup` çalıştır.

### Secure Boot

Secure Boot açıkken bilgisayarında derlenen modüller, DKMS anahtarını bir kez kaydettikten sonra yüklenir:

1. `sudo mokutil --import /var/lib/dkms/mok.pub` ve tek kullanımlık bir parola belirle.
2. Yeniden başlat. Mavi ekranda **Enroll MOK** seç, devam et, o parolayı gir, yeniden başlat.

Bu, DKMS'in bilgisayarında derlediği modüllerin yüklenmesine izin verir; `acpi_call` de bunlardan biri ve root'un ACPI yöntemlerini çağırmasını sağlar. Bunu istemiyorsan Secure Boot açık sistemde paketi kurma. `ec_sys` ile fan kontrolü (Arch), Secure Boot çekirdeği kilitlediği sürece çalışmaz.

Paketleri derlemek için: `cd packaging && makepkg -f` (Arch), `scripts/linux-paketle.sh deb` ya da `rpm` (Docker gerekir).

## Komut satırı

```bash
xeliburcenter ctl status
xeliburcenter ctl power turbo                 # turbo | balanced | silent
xeliburcenter ctl fan-preset balanced
xeliburcenter ctl cpu-custom 45 90 --epp balance_performance --turbo on
xeliburcenter ctl led-set --mode static --color ff6000 --brightness 2
```

## Kullanım notları

- Pencerenin ✕ düğmesi uygulamayı kapatmaz, sistem tepsisine küçültür. Tepsi simgesine tıklayınca kompakt görünüm açılır, sol üstteki düğme geniş ekrana geçirir. Gerçek çıkış için tepsi menüsünde "Çıkış".
- Tepsi gizliyken arayüz veri toplamaz; geçmiş grafiği servisten gelir, bu yüzden arayüz kapalıyken de dolar (servis son ≈2 saati bellekte tutar).
- Servis kapanınca fanlar EC otomatiğine, işlemci limitleri ilk durumuna döner.

## Lisans ve atıflar

Proje **GPL-3.0-or-later** lisansı altındadır ([LICENSE](LICENSE)).

Bu proje, bu çalışmalardan fikir ve donanım bilgisi alarak Rust ile yeniden yazıldı:

- **[E-Helper](https://github.com/berkevnl/e-helper)** (GPL-3.0): fan eğrisi/denetleyicisi mantığı, EC fan kayıt düzeni, ACPI/WMI çağrı biçimi ve LED veri paketleme. İlgili dosyaların başında belirtilmiştir (`crates/xcore/src/fan.rs`, `crates/xcore/src/acpi.rs`).
- **ExcaliburReimagined** (MIT): EC fan kayıtlarının düzeni.
