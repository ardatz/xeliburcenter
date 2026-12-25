# Xeliburcenter: Windows WMI okuma testi (yalnız okur).
# root\wmi RW_GMWMI tamponuna yalnız OKUMA komutu (0xFA00) yazılır; yazma komutu (0xFB00) bu betikte yok.
# Biçim E-Helper (GPL-3.0) ExcaliburSmi.cs / ExcaliburBridge.cs'den: a0 u16, a1 u16, a2..a6 u32, 2 x u32 ayrılmış = 32 bayt.
param([int]$Tekrar = 3)
$ErrorActionPreference = 'Stop'
$READ = 0xFA00

function Oku([uint16]$alt) {
    $inst = Get-CimInstance -Namespace root\wmi -ClassName RW_GMWMI | Select-Object -First 1
    if (-not $inst) { throw 'RW_GMWMI örneği yok' }
    $buf = New-Object byte[] 32
    [BitConverter]::GetBytes([uint16]$READ).CopyTo($buf, 0)
    [BitConverter]::GetBytes($alt).CopyTo($buf, 2)
    if ([BitConverter]::ToUInt16($buf, 0) -ne 0xFA00) { throw 'güvenlik: yalnız okuma komutu' }
    Set-CimInstance -InputObject $inst -Property @{ BufferBytes = $buf } | Out-Null
    $o = (Get-CimInstance -Namespace root\wmi -ClassName RW_GMWMI | Select-Object -First 1).BufferBytes
    [pscustomobject]@{
        a0 = '0x{0:X4}' -f [BitConverter]::ToUInt16($o, 0); a1 = '0x{0:X4}' -f [BitConverter]::ToUInt16($o, 2)
        a2 = [BitConverter]::ToUInt32($o, 4);  a3 = [BitConverter]::ToUInt32($o, 8)
        a4 = [BitConverter]::ToUInt32($o, 12); a5 = [BitConverter]::ToUInt32($o, 16); a6 = [BitConverter]::ToUInt32($o, 20)
    }
}

$c = Get-CimClass -Namespace root\wmi -ClassName RW_GMWMI -ErrorAction SilentlyContinue
if (-not $c) { 'RW_GMWMI sınıfı bulunamadı (sürücü/BIOS desteği yok).'; exit 1 }
'RW_GMWMI bulundu. Özellikler: ' + ($c.CimClassProperties.Name -join ', ')
$ilk = (Get-CimInstance -Namespace root\wmi -ClassName RW_GMWMI | Select-Object -First 1).BufferBytes
'Mevcut tampon (dokunmadan): ' + (($ilk | Select-Object -First 24 | ForEach-Object { '{0:X2}' -f $_ }) -join ' ')

for ($i = 1; $i -le $Tekrar; $i++) {
    $r = Oku 0x0200
    "[{0}] CPU {1} °C | GPU(EC) {2} °C | Fan1 {3} RPM | Fan2 {4} RPM   (a0={5} a1={6})" -f $i,
        ($r.a2 -band 0xFF), ($r.a3 -band 0xFF), ($r.a4 -band 0xFFFF), ($r.a5 -band 0xFFFF), $r.a0, $r.a1
    Start-Sleep -Milliseconds 700
}
$p = Oku 0x0300
"Güç modu (0x0300 okuma): a2={0} a3={1} a4={2}" -f $p.a2, $p.a3, $p.a4
$tz = Get-CimInstance -Namespace root\wmi -ClassName MSAcpi_ThermalZoneTemperature -ErrorAction SilentlyContinue |
    ForEach-Object { [math]::Round(($_.CurrentTemperature - 2732) / 10, 1) }
'ACPI termal bölge: ' + ($(if ($tz) { ($tz -join ', ') + ' °C' } else { 'okunamadı' }))
