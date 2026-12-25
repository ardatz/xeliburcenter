# PawnIO (MSI paketine giren üçüncü taraf dosyalar)

Xeliburcenter, Windows'ta fan ve işlemci limitlerine PawnIO sürücüsü üzerinden yazar. MSI bu dosyaları taşır;
PawnIO bilgisayarda yoksa `xeliburcenterd --servis-kur` paketteki kurulumu sessizce çalıştırır (`-install -silent`).
Kaldırmada PawnIO silinmez (başka programlar da kullanıyor olabilir); elle: Ayarlar > Uygulamalar > PawnIO.

| Dosya | Sürüm | Kaynak | Lisans | SHA-256 |
|---|---|---|---|---|
| PawnIO_setup.exe | 2.2.0 (imzalı, namazso.eu) | github.com/namazso/PawnIO.Setup/releases/tag/2.2.0 | Resmi ikili: kapalı, yeniden dağıtımı serbest; sürücü kaynağı GPL-2.0 (IOCTL istisnalı) | 1F519A22E47187F70A1379A48CA604981C4FCF694F4E65B734AAA74A9FBA3032 |
| LpcACPIEC.bin | modüller 0.2.12 | github.com/namazso/PawnIO.Modules/releases/tag/0.2.12 | LGPL-2.1-or-later (COPYING) | C38FD116E7AFF4D1FDB0A494E296BE0A6708E5A22FC72F14587442FB7F8F7906 |
| IntelMSR.bin | modüller 0.2.12 | aynı | LGPL-2.1-or-later | 30A5A302283DE1E080DFEE99E686ECA91D7E53E911095CB91A320FB961F1CE12 |
| IntelMCHBAR.bin | modüller 0.2.12 | aynı | LGPL-2.1-or-later | 3F82B832D99B4AAC37D2A20FDB7C9BAA2A3BC0488612C9019C9484EB0E8A6EAE |
| COPYING | — | modül paketi | LGPL-2.1 metni | 1E7E6BAE5A5BDE32F1AE5A7C37A082D1AB03CF89354F7F936AC40BE9E39A6531 |

Xeliburcenter sürücüyle yalnız PawnIOLib.dll'nin IOCTL arayüzü üzerinden konuşur; modüllerin kaynak kodu
yukarıdaki depoda açıktır.
