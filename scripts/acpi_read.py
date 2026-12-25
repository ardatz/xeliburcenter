#!/usr/bin/env python3
"""Casper Excalibur ACPI-WMI (\\_SB.GWMI) SALT OKUNUR sorgu aracı. Root gerekir; `modprobe acpi_call` yüklü olmalı.
Komut her zaman 0xFA00 (okuma)'dır; yazma (0xFB00) bu script'te yoktur."""
import struct, subprocess, sys

CALL = "/proc/acpi/call"
ALLOWED = {0x0200: "sıcaklık + fan RPM", 0x0203: "ekran modu (MUX)", 0x0300: "güç modu"}

def acpi(expr: str) -> str:
    with open(CALL, "w") as f:
        f.write(expr)
    with open(CALL) as f:
        return f.read().strip("\x00\n ")

def main() -> int:
    sub = int(sys.argv[1], 16) if len(sys.argv) > 1 else 0x0200
    if sub not in ALLOWED:
        print("izinli:", ", ".join(f"{k:04X} ({v})" for k, v in ALLOWED.items()))
        return 2
    buf = struct.pack("<HH", 0xFA00, sub) + bytes(28)
    r1 = acpi(f"\\_SB.GWMI.WSAA 0x0 b{buf.hex()}")
    r2 = acpi("\\_SB.GWMI.WQAA 0x0")
    print(f"WSAA -> {r1}\nWQAA -> {r2}")
    try:
        data = bytes(int(x, 16) for x in r2.strip("{}").replace(" ", "").split(",") if x)
    except ValueError:
        print("çıktı çözülemedi"); return 1
    data = data.ljust(32, b"\0")
    a0, a1, a2, a3, a4, a5, a6 = struct.unpack("<HHIIIII", data[:24])
    print(f"a0={a0:04X} a1={a1:04X} a2={a2} a3={a3} a4={a4} a5={a5} a6={a6}  [{ALLOWED[sub]}]")
    return 0

if __name__ == "__main__":
    sys.exit(main())
