# Xeliburcenter

[Türkçe](README.tr.md)

A control center for Casper Excalibur laptops on Windows and Linux: fan curves, RGB keyboard, power modes, processor power limits (PL1/PL2) and live hardware readings. Written in Rust with Tauri.

> This is an independent community project. It is not affiliated with or endorsed by Casper Bilgisayar Sistemleri A.Ş. *Casper*, *Excalibur* and *NVIDIA* are trademarks of their respective owners and are used only to describe compatibility.
> It writes directly to hardware. Use it entirely at your own risk; there is no warranty of any kind.

Tested on: Casper Excalibur G870 (i5-12450H, RTX 4060) with Windows 11 and with CachyOS / KDE Plasma (Wayland). No other model has been tested.

## Features

- **Fans:** automatic, built-in curves (Silent / Balanced / Turbo), a custom curve you edit by dragging, or a fixed speed. Safety rules always apply: 20% minimum, 100% at 90 °C (until it drops below 85 °C), and 100% if the temperature cannot be read.
- **Power mode:** Silent / Balanced / Turbo.
- **Processor:** PL1/PL2 power limits, energy preference (EPP) and turbo. Built-in profiles stay within the manufacturer limit; the Custom profile allows more, as far as the BIOS permits.
- **Saved profiles:** named profiles for processor, fan curve and RGB, with export and import as text.
- **RGB keyboard:** effects, three colour zones, brightness and off.
- **Live readings:** core clocks, processor package power, graphics card, memory and battery, plus power and temperature graphs for the last 2 hours.
- **Interface:** system tray, compact mode, 10 colour themes and 8 languages (English, Türkçe, Deutsch, Español, Français, Italiano, Português, Русский).
- **Battery saver (Linux only):** Off / Automatic / On. Keeps the processor at 15 W without turbo, limits graphics clocks, enables PCIe/Wi-Fi/USB power saving (input devices are left alone) and turns off the keyboard light. Turning it off reverts only what it changed.

## Install on Windows

Download the MSI from the [latest release](https://github.com/ardatz/xeliburcenter/releases/latest) and run it. The service and the PawnIO driver needed for hardware access are included. Later versions can be installed from Settings > Updates inside the app.

To build the MSI from source: `scripts/msi-derle.ps1`

## Install on Linux

Required kernel modules: `ec_sys` (with write support) and `acpi_call`.

Arch / CachyOS (package):

```bash
cd packaging && makepkg -si
sudo usermod -aG xeliburcenter $USER   # then log out and back in
sudo systemctl enable --now xeliburcenterd
```

From source (any distribution):

```bash
cargo build --release --workspace
sudo ./scripts/install-service.sh      # installs the service and adds you to the group
cd ui && npm install && npm run tauri dev   # interface
```

Debian/Ubuntu package: `cd ui && npm run tauri build -- --bundles deb` (output in `target/release/bundle/deb/`). AppImage is untested.

## Command line

```bash
xeliburcenter ctl status
xeliburcenter ctl power turbo                 # turbo | balanced | silent
xeliburcenter ctl fan-preset balanced
xeliburcenter ctl cpu-custom 45 90 --epp balance_performance --turbo on
xeliburcenter ctl powersave auto              # off | on | auto (Linux only)
xeliburcenter ctl led-set --mode static --color ff6000 --brightness 2
```

## Architecture

| Part | Role |
|---|---|
| `crates/xcore` | Shared library: ACPI/WMI, EC, fan logic, power limits, battery, protocol |
| `crates/xservice` | `xeliburcenterd`: background service (Windows service / systemd). The only part that controls the fans and limits |
| `crates/xcli` | `xeliburcenter`: command line (`ctl` subcommands talk to the service) |
| `ui/` | Tauri 2 interface (`ui/src` is plain HTML/CSS/JS, no bundler) |

The interface does not need administrator or root rights. It talks to the service over a named pipe on Windows and over `/run/xeliburcenter/daemon.sock` on Linux, where the socket is open to the `xeliburcenter` group.

## Good to know

- The ✕ button does not quit the app; it minimizes it to the system tray.
- History is recorded by the service, so the graphs fill even while the interface is closed (about 2 hours are kept in memory).
- When the service stops, the fans return to the laptop's own control and the processor limits return to their original state.
- Code comments and technical error messages from the service are currently in Turkish.

## License and credits

Licensed under **GPL-3.0-or-later** ([LICENSE](LICENSE)).

This project was rewritten in Rust using ideas and hardware knowledge from:

- **[E-Helper](https://github.com/berkevnl/e-helper)** (GPL-3.0): fan curve and controller logic, EC fan register layout, ACPI/WMI call format and LED data packing. Noted at the top of the related files (`crates/xcore/src/fan.rs`, `crates/xcore/src/acpi.rs`).
- **ExcaliburReimagined** (MIT): EC fan register layout.
- **[PawnIO](https://pawnio.eu)**: signed driver and modules used on Windows, bundled under its own license (`vendor/pawnio/COPYING`).
