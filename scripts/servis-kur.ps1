# Xeliburcenter servisini Windows servisi olarak kurar. Yönetici olarak çalıştır.
# Kaldırmak için: servis-kaldir.ps1
#   - target\release\xeliburcenterd.exe ve PawnIO modüllerini (LpcACPIEC, IntelMSR, IntelMCHBAR + COPYING)
#     C:\Program Files\Xeliburcenter\ altına kopyalar
#   - "xeliburcenterd" servisini LocalSystem olarak, açılışta otomatik başlayacak şekilde kaydeder
#   - Çökerse 5 sn sonra yeniden başlatır (açılışta önce fanları EC otomatiğine alır)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$src = Join-Path $root 'target\release\xeliburcenterd.exe'
$mods = Join-Path $root 'target\debug\pawnio'
$dest = 'C:\Program Files\Xeliburcenter'
$name = 'xeliburcenterd'

if (-not (Test-Path $src)) { throw "Önce derle: cargo build --release -p xservice ($src yok)" }
foreach ($m in 'LpcACPIEC.bin', 'IntelMSR.bin', 'IntelMCHBAR.bin', 'COPYING') {
    if (-not (Test-Path (Join-Path $mods $m))) { throw "PawnIO modülü eksik: $m ($mods)" }
}

# Konsolda çalışan eski kopyayı düzgün kapat (pencereye kapanma mesajı → fanlar/CPU geri döner).
Get-CimInstance Win32_Process -Filter "Name='xeliburcenterd.exe'" | ForEach-Object {
    $parent = Get-CimInstance Win32_Process -Filter "ProcessId=$($_.ParentProcessId)"
    if ($parent -and $parent.Name -eq 'cmd.exe') { taskkill /PID $parent.ProcessId | Out-Null }
}
Start-Sleep -Seconds 4
if (Get-Service $name -ErrorAction SilentlyContinue) {
    Stop-Service $name -ErrorAction SilentlyContinue
    sc.exe delete $name | Out-Null
    Start-Sleep -Seconds 2
}

New-Item -ItemType Directory -Force (Join-Path $dest 'pawnio') | Out-Null
Copy-Item $src $dest -Force
Copy-Item (Join-Path $mods '*') (Join-Path $dest 'pawnio') -Force
"kopyalandı: $dest"

$bin = "`"$dest\xeliburcenterd.exe`" --service"
New-Service -Name $name -BinaryPathName $bin -DisplayName 'Xeliburcenter' -StartupType Automatic `
    -Description 'Casper Excalibur fan, RGB, güç modu ve işlemci limitleri (Xeliburcenter).' | Out-Null
sc.exe failure $name reset= 86400 actions= restart/5000/restart/5000/restart/30000 | Out-Null
Start-Service $name
Start-Sleep -Seconds 2
Get-Service $name | Select-Object Name, Status, StartType | Format-Table -AutoSize | Out-String
