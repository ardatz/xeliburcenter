# Xeliburcenter Windows servisini kaldırır. Yönetici olarak çalıştır.
# Servis durunca fanlar EC otomatiğine, işlemci limitleri ilk duruma döner.
# Ayarlar (C:\ProgramData\xeliburcenter) silinmez. PawnIO sürücüsüne dokunulmaz.
$name = 'xeliburcenterd'
if (Get-Service $name -ErrorAction SilentlyContinue) {
    Stop-Service $name -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 3
    sc.exe delete $name | Out-Null
    "servis kaldırıldı"
} else { "servis kurulu değil" }
Remove-Item 'C:\Program Files\Xeliburcenter' -Recurse -Force -ErrorAction SilentlyContinue
"dosyalar silindi"
