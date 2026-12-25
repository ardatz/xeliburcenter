# Intel Dynamic Tuning'i geri açar (dtt-kapat.ps1'in tersi). Yönetici olarak çalıştır.
$ErrorActionPreference = 'Continue'
$dir = Split-Path -Parent $MyInvocation.MyCommand.Path
$stateFile = Join-Path $dir 'dtt-onceki-durum.json'
$devices = @('ACPI\INTC1041\IETM', 'PCI\VEN_8086&DEV_461D&SUBSYS_1513152D&REV_02\3&11583659&0&20')
$services = @{ ipfsvc = 'Automatic'; dptftcs = 'Automatic' }
if (Test-Path $stateFile) {
    $st = Get-Content $stateFile -Raw | ConvertFrom-Json
    $devices = @($st.aygitlar | ForEach-Object { $_.id })
    $services = @{}
    foreach ($s in $st.servisler) { $services[$s.ad] = if ($s.baslangic -eq 'Auto') { 'Automatic' } elseif ($s.baslangic -eq 'Disabled') { 'Disabled' } else { $s.baslangic } }
}
foreach ($d in $devices) {
    pnputil /enable-device "$d" | Out-Null
    "aygıt etkin: $d (çıkış $LASTEXITCODE)"
}
foreach ($k in $services.Keys) {
    Set-Service -Name $k -StartupType $services[$k]
    Start-Service -Name $k -ErrorAction SilentlyContinue
    "servis: $k → $($services[$k])"
}
Get-PnpDevice -InstanceId $devices | Select-Object FriendlyName, Status | Format-Table -AutoSize | Out-String
