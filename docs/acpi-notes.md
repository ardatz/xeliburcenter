# Casper Excalibur G870 — ACPI WMI notları (DSDT'den)
Aygıt: `\_SB.GWMI` (PNP0C14, _UID "0x1"). Yazma/komut: `WSAA(inst, buffer32)`, sonuç: `WQAA(inst)`.
Buffer: a0:u16 (0xFA00 oku / 0xFB00 yaz), a1:u16 alt komut, a2..a6:u32 (bayt 4..23).
- 0x0200 oku: a2=CPU °C (RTMP), a3=GPU °C (VGAT), a4=fan1 RPM, a5=fan2 RPM, a6=klavye kilidi.
- 0x0100 yaz: a2=bölge(LKBA), a3 bayt0=mavi, bayt1=yeşil, bayt2=kırmızı, bayt3 alt nibble=parlaklık (0→2,1→0,2→1 EC değerine), üst nibble=mod (LKBM).
- 0x0300 oku/yaz: güç modu (APMD) + NVIDIA NPCF güç limitleri.
- 0x0203: DisplaySwitch. Yaz a2=3 → CMOS 0xD5=0x55,0xD6=0; a2=1 → 0xD5=0x04,0xD6=0xAA; a2=2 → 0xD5=0x01,0xD6=0xAA. Okuma SAPD + GPIO 0x09020012.
