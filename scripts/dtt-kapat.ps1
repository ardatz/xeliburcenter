# Intel Dynamic Tuning (Innovation Platform Framework) kapatma. Yönetici olarak çalıştır.
# Geri almak için: dtt-geri-al.ps1
# Önceki durum dtt-onceki-durum.json dosyasına yazılır.
$ErrorActionPreference = 'Stop'
$dir = Split-Path -Parent $MyInvocation.MyCommand.Path
$devices = @(
    'ACPI\INTC1041\IETM',                                            # Innovation Platform Framework Manager (politika motoru)
    'PCI\VEN_8086&DEV_461D&SUBSYS_1513152D&REV_02\3&11583659&0&20'   # Processor Participant (işlemci güç limitleri)
)
$services = @('ipfsvc', 'dptftcs')

$state = [ordered]@{
    tarih    = (Get-Date).ToString('s')
    aygitlar = @($devices | ForEach-Object { $d = Get-PnpDevice -InstanceId $_; [ordered]@{ id = $_; ad = $d.FriendlyName; durum = "$($d.Status)" } })
    servisler = @($services | ForEach-Object { $s = Get-CimInstance Win32_Service -Filter "Name='$_'"; [ordered]@{ ad = $_; baslangic = $s.StartMode; calisiyor = $s.State } })
}
$state | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $dir 'dtt-onceki-durum.json') -Encoding utf8
"Önceki durum kaydedildi."

foreach ($s in $services) {
    Set-Service -Name $s -StartupType Disabled
    Stop-Service -Name $s -Force -ErrorAction SilentlyContinue
    "servis kapatıldı: $s"
}
foreach ($d in $devices) {
    pnputil /disable-device "$d" | Out-Null
    "aygıt devre dışı: $d (çıkış $LASTEXITCODE)"
}
Get-PnpDevice -InstanceId $devices | Select-Object FriendlyName, Status | Format-Table -AutoSize | Out-String
"Bitti. Etkin limitin BIOS varsayılanına dönmesi için yeniden başlatma gerekebilir."
