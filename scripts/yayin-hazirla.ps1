# Yayın dosyalarını hazırlar: imzalı MSI + latest.json (önce msi-derle.ps1 çalışmış olmalı).
# Kullanım: .\scripts\yayin-hazirla.ps1 -Depo kullanici/depo -Not "Bu sürümde ne değişti"
# Çıktı: target\yayin\  ->  GitHub'da v<sürüm> etiketli Release'e iki dosya da yüklenir.
param([Parameter(Mandatory)][string]$Depo, [string]$Not = '', [string]$Anahtar = "$env:USERPROFILE\.xeliburcenter\imza.key")
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$ver = (Get-Content (Join-Path $root 'ui\src-tauri\tauri.conf.json') -Raw -Encoding UTF8 | ConvertFrom-Json).version
$ad = "Xeliburcenter_${ver}_x64_tr-TR.msi"
$msi = Join-Path $root "target\release\bundle\msi\$ad"
if (-not (Test-Path $msi)) { throw "MSI yok: $msi" }
if (-not (Test-Path $Anahtar)) { throw "İmza anahtarı yok: $Anahtar" }
$out = Join-Path $root 'target\yayin'
New-Item -ItemType Directory -Force $out | Out-Null
$hedef = Join-Path $out $ad
Copy-Item $msi $hedef -Force
Push-Location (Join-Path $root 'ui')
try {
    npx tauri signer sign -f $Anahtar -p '""' $hedef | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'MSI imzalanamadı' }
} finally { Pop-Location }
# Linux'ta derlenen paketler target\yayin içine konduysa aynı anahtarla imzalanıp latest.json'a eklenir.
$platformlar = [ordered]@{ 'windows-x86_64' = [ordered]@{
    signature = (Get-Content "$hedef.sig" -Raw).Trim()
    url = "https://github.com/$Depo/releases/download/v$ver/$ad" } }
$linux = [ordered]@{
    'linux-x86_64-pacman' = "xeliburcenter-$ver-*-x86_64.pkg.tar.zst"
    'linux-x86_64-deb' = "Xeliburcenter_${ver}_amd64.deb"
    'linux-x86_64-rpm' = "Xeliburcenter-$ver-*.x86_64.rpm" }
foreach ($p in $linux.Keys) {
    $dosya = Get-ChildItem $out -Filter $linux[$p] | Sort-Object Name | Select-Object -Last 1
    if (-not $dosya) { continue }
    Push-Location (Join-Path $root 'ui')
    try {
        npx tauri signer sign -f $Anahtar -p '""' $dosya.FullName | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "$($dosya.Name) imzalanamadı" }
    } finally { Pop-Location }
    $platformlar[$p] = [ordered]@{
        signature = (Get-Content "$($dosya.FullName).sig" -Raw).Trim()
        url = "https://github.com/$Depo/releases/download/v$ver/$($dosya.Name)" }
}
$json = [ordered]@{
    version = $ver; notes = $Not; pub_date = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
    platforms = $platformlar
} | ConvertTo-Json -Depth 5
[IO.File]::WriteAllText((Join-Path $out 'latest.json'), $json, (New-Object Text.UTF8Encoding $false)) # BOM'suz
Get-ChildItem $out | Select-Object Name, Length
