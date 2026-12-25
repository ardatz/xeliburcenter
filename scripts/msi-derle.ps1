# Xeliburcenter Windows MSI paketini derler (yönetici gerekmez).
# Çıktı: target\release\bundle\msi\Xeliburcenter_<sürüm>_x64_tr-TR.msi
#   - arayüz (xeliburcenter-ui.exe) + servis (xeliburcenterd.exe)
#   - pawnio\ : PawnIO_setup.exe ve modüller (vendor\pawnio, bkz. BENIOKU.md)
#   - kurulumda servis kaydedilir ve başlatılır; PawnIO yoksa sessizce kurulur
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$tauri = Join-Path $root 'ui\src-tauri'

Push-Location $root
try {
    cargo build --release -p xservice
    if ($LASTEXITCODE -ne 0) { throw 'servis derlenemedi' }

    # Tauri yan programı hedef üçlüsüyle adlandırılmış ister; kurulumda xeliburcenterd.exe olarak yerleşir.
    $triple = (rustc -vV | Select-String '^host: (.+)$').Matches[0].Groups[1].Value
    New-Item -ItemType Directory -Force (Join-Path $tauri 'bin') | Out-Null
    Copy-Item 'target\release\xeliburcenterd.exe' (Join-Path $tauri "bin\xeliburcenterd-$triple.exe") -Force

    $pw = Join-Path $tauri 'pawnio'
    New-Item -ItemType Directory -Force $pw | Out-Null
    Copy-Item 'vendor\pawnio\*' $pw -Exclude 'BENIOKU.md' -Force

    Set-Location (Join-Path $root 'ui')
    npx tauri build --bundles msi
    if ($LASTEXITCODE -ne 0) { throw 'MSI derlenemedi' }
    Get-ChildItem (Join-Path $root 'target\release\bundle\msi') -Filter *.msi | Select-Object Name, Length, LastWriteTime
} finally { Pop-Location }
