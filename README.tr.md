# Xeliburcenter

[English](README.md)

Casper Excalibur dizüstü bilgisayarlar için Windows ve Linux kontrol merkezi: fan eğrileri, klavye RGB, güç modu, işlemci güç profilleri (PL1/PL2), pil tasarrufu ve canlı donanım bilgisi. Rust ve Tauri ile yazıldı.

> Bağımsız bir topluluk projesidir. Casper Bilgisayar Sistemleri A.Ş. ile bağlantısı yoktur ve onun tarafından desteklenmez. *Casper*, *Excalibur* ve *NVIDIA* ilgili sahiplerinin ticari markalarıdır; yalnızca uyumluluğu belirtmek için kullanılmıştır.
> Donanıma doğrudan yazar. Kullanım tamamen kendi sorumluluğundadır, hiçbir garanti verilmez.

Test edilen cihaz: Casper Excalibur G870 (i5-12450H, RTX 4060), CachyOS / KDE Plasma (Wayland).

## Özellikler

- **Fanlar:** otomatik, hazır eğriler (Sessiz / Dengeli / Turbo), sürükleyerek düzenlenen özel eğri, sabit hız. Her zaman geçerli güvenlik: en düşük %20, 90 °C'de %100 (85 °C altına inene kadar sürer), sıcaklık okunamazsa %100.
- **Güç modu:** Sessiz / Dengeli / Turbo (EC, ACPI/WMI üzerinden).
- **İşlemci:** RAPL PL1/PL2, enerji tercihi (EPP) ve turbo. Hazır profiller üretici sınırını aşmaz; "Özel" profilde PL1 en çok 115 W, PL2 en çok 140 W.
- **Kayıtlı özel profiller:** İşlemci, fan eğrisi ve RGB için "Özel 1, Özel 2 …" gibi adlandırılmış profiller; metin olarak dışa/içe aktarma.
- **RGB klavye:** tek renk efektleri, 3 bölge, parlaklık, kapatma.
- **Pil tasarrufu:** Kapalı / Otomatik (pilde aç, prizde kapat) / Açık. İşlemciyi 15 W'a ve turbosuz tutar, ekran kartı saatlerini sınırlar, PCIe/Wi-Fi/USB güç tasarrufunu açar (klavye ve fare gibi giriş aygıtlarına dokunmaz), klavye ışığını kapatır. Kapanınca yalnızca değiştirdiklerini geri alır.
- **Canlı bilgi:** çekirdek bazında frekans, işlemci paket gücü (W), ekran kartı, bellek, pil sağlığı; son 2 saatin güç ve sıcaklık grafiği.
- **Arayüz:** çerçevesiz pencere, sistem tepsisi (✕ tepsiye küçültür), tepsiden açılan kompakt mod, 10 renk teması.

## Mimari

| Parça | Görev |
|---|---|
| `crates/xcore` | Ortak kütüphane: ACPI/WMI, EC, fan mantığı, RAPL, pil, pil tasarrufu, protokol |
| `crates/xservice` | `xeliburcenterd`: root servis (systemd). Donanıma yazan tek parça; fanları ve limitleri denetler |
| `crates/xcli` | `xeliburcenter`: komut satırı (`ctl` alt komutları servisle konuşur) |
| `ui/` | Tauri 2 arayüzü (`ui/src` düz HTML/CSS/JS, paketleyici yok) |

Arayüz ve komut satırı root gerektirmez; `/run/xeliburcenter/daemon.sock` üzerinden servisle konuşur. Soket `xeliburcenter` grubuna açıktır.

## Windows

[Son sürümün](https://github.com/ardatz/xeliburcenter/releases/latest) MSI dosyasını indirip kur. Servis ve donanım erişimi için gereken PawnIO sürücüsü paketin içindedir. Yeni sürümler uygulamada Ayarlar > Güncelleme bölümünden kurulur.

Arayüz dilleri: Türkçe, English, Deutsch, Español, Français, Italiano, Português, Русский.

Denenen cihaz: Casper Excalibur G870, Windows 11. Başka modelde deneme yapılmadı.

Kaynaktan derleme: `scripts/msi-derle.ps1`

## Kurulum (Linux)

Gereken çekirdek modülleri: `ec_sys` (yazma desteğiyle) ve `acpi_call`.

Arch / CachyOS (paket):

```bash
cd packaging && makepkg -si
sudo usermod -aG xeliburcenter $USER   # sonra oturumu yeniden aç
sudo systemctl enable --now xeliburcenterd
```

Kaynaktan (herhangi bir dağıtım):

```bash
cargo build --release --workspace
sudo ./scripts/install-service.sh      # servisi kurar, kullanıcıyı gruba ekler
cd ui && npm install && npm run tauri dev   # arayüz
```

Debian/Ubuntu paketi: `cd ui && npm run tauri build -- --bundles deb` (`target/release/bundle/deb/`). AppImage denenmedi.

## Komut satırı

```bash
xeliburcenter ctl status
xeliburcenter ctl power turbo                 # turbo | balanced | silent
xeliburcenter ctl fan-preset balanced
xeliburcenter ctl cpu-custom 45 90 --epp balance_performance --turbo on
xeliburcenter ctl powersave auto              # off | on | auto
xeliburcenter ctl led-set --mode static --color ff6000 --brightness 2
```

## Kullanım notları

- Pencerenin ✕ düğmesi uygulamayı kapatmaz, sistem tepsisine küçültür. Tepsi simgesine tıklayınca kompakt görünüm açılır, sol üstteki düğme geniş ekrana geçirir. Gerçek çıkış için tepsi menüsünde "Çıkış".
- Tepsi gizliyken arayüz veri toplamaz; geçmiş grafiği servisten gelir, bu yüzden arayüz kapalıyken de dolar (servis son ≈2 saati bellekte tutar).
- Pil tasarrufu açıkken işlemci ayarı kilitlidir.
- Servis kapanınca fanlar EC otomatiğine, işlemci limitleri ilk durumuna döner.

## Lisans ve atıflar

Proje **GPL-3.0-or-later** lisansı altındadır ([LICENSE](LICENSE)).

Bu proje, bu çalışmalardan fikir ve donanım bilgisi alarak Rust ile yeniden yazıldı:

- **[E-Helper](https://github.com/berkevnl/e-helper)** (GPL-3.0): fan eğrisi/denetleyicisi mantığı, EC fan kayıt düzeni, ACPI/WMI çağrı biçimi ve LED veri paketleme. İlgili dosyaların başında belirtilmiştir (`crates/xcore/src/fan.rs`, `crates/xcore/src/acpi.rs`).
- **ExcaliburReimagined** (MIT): EC fan kayıtlarının düzeni.
