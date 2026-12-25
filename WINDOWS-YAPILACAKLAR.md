# Xeliburcenter: Windows'a geçiş notları

Bu klasör Linux'ta (CachyOS / KDE Plasma, Wayland) çalışan Xeliburcenter'in kaynağıdır. Hedef cihaz: Casper Excalibur G870 (i5-12450H, RTX 4060). Aşağıdakiler Linux oturumunda öğrendiklerimin ve yapılmamış işlerin özeti. "Denemedim" yazan yerler gerçekten denenmemiş tahminlerdir.

## 1. Neyin Windows'ta olduğu gibi çalışacağı

| Parça | Durum |
|---|---|
| `ui/src` (HTML/CSS/JS arayüz) | Taşınabilir. Tauri 2, paketleyici yok, `withGlobalTauri: true`. Pencere düğmeleri için `win_style` komutunun Windows kolu hazır (Windows 11 görünümü). |
| `ui/src-tauri` | Rust/Tauri. Windows'ta sistem tepsisi için Tauri'nin `tray-icon` özelliği kullanılır (`#[cfg(not(target_os = "linux"))] build_tray`). Linux'a özel olanlar: `sni` modülü (zbus ile StatusNotifierItem), `place_window` / `run_kwin_place` (KWin betiği), `kde_layout`, `klassy_icons`. Hepsi `cfg(target_os = "linux")` ile ayrılmış. `Cargo.toml`'da `zbus` yalnızca Linux bağımlılığı. |
| `crates/xcore` | Çoğu Linux'a özel: ACPI çağrısı (`acpi_call`), RAPL (`/sys/class/powercap`), cpufreq, `/sys` pil, `nvidia-smi`. Windows karşılıkları yazılmalı. |
| `crates/xservice` | Linux'ta root systemd servisi, Unix soketi (`/run/xeliburcenter/daemon.sock`). Windows'ta Windows servisi + adlandırılmış boru (named pipe) gerekir. |
| `crates/xcli` | Komut satırı, servisle soket üzerinden konuşur. |

Taşınabilir mantık (donanımdan bağımsız): `xcore/src/fan.rs` (fan güvenlik kuralları ve eğri), `proto.rs` (istek/yanıt şeması), profil mantığı ve arayüz.

## 2. Donanım bilgisi (bu cihazda bulunanlar)

- Fan, RGB, güç modu (Sessiz / Dengeli / Turbo) EC/WMI üzerinden yönetiliyor. Linux'ta `\_SB.GWMI.WSAA` / `WQAA` ACPI yöntemleri `acpi_call` ile çağrılıyor (`crates/xcore/src/acpi.rs`, `docs/acpi-notes.md`, `dsdt.dsl`).
- RGB bölge eşlemesi (E-Helper ile aynı): SMI bölge 5 fiziksel olarak sol (WASD), bölge 4 orta, bölge 3 sağ (numpad).
- RGB `Cycle` ve `Rainbow` donanım efekti olarak düzgün çalışmıyor. E-Helper bunları yazılımla çiziyor (HSV tonu döndürüp bölgelere sabit renk yazıyor). Servisimiz de aynısını yapıyor; hız zamana göre (45 / 130 / 300 °/sn). `Breathing` ve `ColorfulCycle` donanım modu olarak çalışıyor.
- Fan güvenliği: en düşük %20, 90 °C ve üstünde %100 (85 °C altına inene kadar sürer), sıcaklık okunamazsa %100.
- MUX anahtarını yazmayacağız (kullanıcı kararı: hep açık kalacak).
- Pil şarj sınırı: kayıt defteri/EC'de bulunamadı, uygulanmadı.
- **Voltaj (undervolt) kilitli.** MSR 0x150 okuma isteği 0 döndü; -10 mV yazma denemesi de etkisiz (kilitli) çıktı. Bu işlemcide undervolt yok. Watt sınırı yeterli bulundu.
- Linux'ta ölçülen: Turbo + PL1/PL2 115/140 W ile 12 çekirdek yükte ~3,5 GHz'de 97 °C'ye ulaşıyor (fan ~5400 RPM). Güvenli kullanım için PL1 çok yüksek tutulmamalı.

## 3. Windows'ta işlemci güç sınırı (PL1/PL2): araştırma sonucu

- E-Helper'ın kaynağında (`e-helper-src/src/EHelper`) **PL1/PL2 kodu yok**. Güç modu yalnızca EC'ye WMI ile (`RW_GMWMI`, alt kod 0x0300) ve Windows güç planı için `powercfg /setactive` ile değişiyor.
- ThrottleStop kapalı kaynaklı bir ücretsiz yazılım, koduna bakılamaz.
- Denenmesi planlanan yol: **PawnIO** sürücüsü (imzalı, kullanıcı alanından IOCTL ile kullanılır).
  - Sürücü lisansı: GPL-2.0-or-later, IOCTL ile iletişim kuran programlar için özel istisna var. Modüller (`IntelMSR.p`, `IntelMCHBAR.p` vb.): LGPL-2.1. `PawnIOLib` lisansını ve pawnio.eu ikili dosya koşullarını **kontrol etmedim**.
  - Hedef yazmaçlar: MSR 0x610 (paket güç sınırı); DSDT'deki `SPL1` yöntemi MCHBAR+0x5000'e (PPL1) yazıyor, `IntelMCHBAR.p` bunun için ilgili.
  - Önerilen ilk adım: **salt okunur** bir test programı yazıp MSR 0x610 ve MCHBAR PPL1 değerlerini okumak. Okuma güvenli olduğunu doğrulamadan yazma eklenmemeli.
- Alternatif/ek (denemedim): Windows güç planı ayarları. `powercfg -attributes SUB_PROCESSOR 75b0ae3f-bce0-45a7-8c89-c9611c25e100 -ATTRIB_HIDE` ile gizli "Maximum processor frequency" ayarı açılıp `powercfg /setacvalueindex` ile MHz üst sınırı konabilir. Üretici yazılımı ya da sürücü bunu yok sayabilir. Alt frekans sınırı MHz olarak yok, yalnızca "minimum işlemci durumu" yüzdesi var.
- Sabit frekans özelliğini Linux tarafına eklemedik (kullanıcı kararı: watt sınırı yeterli).

## 4. Yapılacaklar (önerilen sıra)

1. Windows'ta Rust + Node + WebView2 ile `ui` projesinin derlendiğini doğrula (`cd ui && npm install && npm run tauri dev`). Servis olmadığı için arayüz "servis yok" gösterir; `ui/src/mock.js` ile tarayıcıda da denenebilir.
2. `xcore` içindeki Linux'a özel parçaları ayır (`cfg` ile) ve Windows karşılıklarını yaz:
   - ACPI/WMI: `ExcaliburBridge` karşılığı. E-Helper'ın `Hardware/Casper/ExcaliburBridge.cs` ve `ExcaliburSmiHelper` dosyaları referans (`e-helper-src/`, GPL-3.0; kopyalarken lisans yükümlülüğü var).
   - Sıcaklık/RPM/pil/bellek: Windows API'leri veya WMI.
   - Fan eğrisi denetleyicisi (`fan.rs`) olduğu gibi kullanılabilir.
3. Servis: Windows servisi + `xservice`'in soket kısmını named pipe'a uyarla. İstemci (`client.rs`) aynı protokolü kullanıyor.
4. PawnIO salt okunur testi (bölüm 3), sonra PL1/PL2.
5. GPU saat sınırı: `nvidia-smi -lgc` Windows'ta da çalışıyor (yönetici yetkisi ister).
6. Paketleme: `tauri build` ile MSI/NSIS. `packaging/` içeriği Linux'a özel (PKGBUILD, deb).

## 5. Linux'ta bitmiş ama Windows'ta yeniden bakılacaklar

- Tepsi: Linux'ta sol/sağ tık doğrudan kompakt modu açıyor. Windows'ta `tray-icon` ile tıklama olayları normal geldiği için sol tık / sağ tık ayrılabilir (menüyle).
- Pencere konumu (geniş mod ortada, kompakt sağ altta): Linux'ta KWin betiğiyle yapılıyor. Windows'ta `Monitor::work_area()` ve `set_position` doğrudan çalışır, henüz yazılmadı.
- Çıkış: başlık çubuğunda güç düğmesi ve kompakt modda "Uygulamadan çık"; onay penceresi var. Windows'ta çıkış arayüzü kapatır, servis çalışmaya devam eder.
- Başlık çubuğu: Windows 11 stili düğmeler (`body[data-wc="windows"]`).

## 6. Linux tarafında bekleyenler (Windows'u ilgilendirmez)

AppImage paketi (indirme gerekir), `makepkg` ile PKGBUILD denemesi, telefondan uzak erişim (WireGuard/Tailscale + KDE RDP).

## 7. Logo ve simgeler

- `logo/xeliburcenter-logo.svg` (koyu yuvarlak kare zeminli uygulama simgesi) ve `logo/xeliburcenter-mark.svg` (zemin yok, yalnızca amblem). Kadran + ibre olarak çizilmiş kılıç.
- `ui/src-tauri/icons/` Tauri CLI ile bu logodan üretildi (`icon.ico` Windows, `icon.icns` macOS, PNG'ler). `tauri.conf.json` içindeki `bundle.icon` listesine eklendi. Logoyu değiştirirsen: `cd ui && npx tauri icon ../logo/xeliburcenter-logo.svg`.

## 8. Hızlı komutlar (Linux)

```
cargo test --workspace
cargo build --release --workspace
cd ui && npm run tauri dev
```

Lisans: GPL-3.0 (`LICENSE`). Bu proje E-Helper'dan (GPL-3.0) ve ExcaliburReimagined'dan (MIT) esinlenmiştir/türetilmiştir; ayrıntı `README.md`.
