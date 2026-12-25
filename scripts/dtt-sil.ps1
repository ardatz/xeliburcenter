# Intel Dynamic Tuning Technology (DTT / DPTF) sürücülerini kaldırır. YÖNETİCİ olarak çalıştır, sonra yeniden başlat.
# Neden: DTT işlemcinin MMIO güç limitini (PL1) düşük tutuyor (G870'te 35 W); kaldırınca BIOS değeri (65 W) geçerli olur.
# Dikkat: Windows'un ısı/güç politikası devreden çıkar. İşlemcinin kendi aşırı ısı koruması ve EC fan kontrolü çalışmaya devam eder.
# Geri almak için: Casper destek sayfasından modelinin "DPTF" sürücüsünü indirip kur.
#
# Çalıştırma (yönetici PowerShell):
#   powershell -ExecutionPolicy Bypass -File dtt-sil.ps1
$ErrorActionPreference = 'Stop'
if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrators')) {
    throw 'Bu betiği yönetici olarak çalıştır.'
}

# 1) Servisleri durdur ve devre dışı bırak
foreach ($s in 'ipfsvc', 'dptftcs', 'esifsvc') {
    if (Get-Service $s -ErrorAction SilentlyContinue) {
        Stop-Service $s -Force -ErrorAction SilentlyContinue
        Set-Service $s -StartupType Disabled
        "servis kapatıldı: $s"
    }
}

# 2) DTT sürücü paketlerini adlarıyla bul ve kaldır.
#    Intel ME'nin 'manageability_security_ipf_*' paketlerine DOKUNULMAZ.
$hedef = '^(dtt_sw|dtt_ext|ipf_cpu|ipf_acpi|dptf_cpu|dptf_acpi|esif_.*)\.inf$'
$paketler = Get-WindowsDriver -Online | Where-Object { (Split-Path $_.OriginalFileName -Leaf) -match $hedef }
if (-not $paketler) { 'DTT sürücüsü bulunamadı (zaten kaldırılmış olabilir).' }
foreach ($p in $paketler) {
    $ad = Split-Path $p.OriginalFileName -Leaf
    "kaldırılıyor: $($p.Driver) ($ad)"
    pnputil /delete-driver $p.Driver /uninstall /force | Out-Null
    "   çıkış kodu: $LASTEXITCODE"
}

# 3) Windows Update sürücüyü geri kurmasın (tüm sürücü güncellemelerini kapatır; ekran kartı vb. elle güncellenir)
$k = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate'
New-Item -Path $k -Force | Out-Null
Set-ItemProperty -Path $k -Name ExcludeWUDriversInQualityUpdate -Value 1 -Type DWord
'Windows Update sürücü güncellemeleri kapatıldı.'

'Bitti. Bilgisayarı YENİDEN BAŞLAT; sonra Xeliburcenter > İşlemci sayfasında PL1 tavanı yükselmiş olmalı.'
