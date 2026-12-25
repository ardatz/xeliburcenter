# Xeliburcenter

[Türkçe](README.tr.md)

A control center for Casper Excalibur laptops on Windows and Linux: fan curves, RGB keyboard, power modes, processor power limits (PL1/PL2) and live hardware readings. Written in Rust with Tauri.

> This is an independent community project. It is not affiliated with or endorsed by Casper Bilgisayar Sistemleri A.Ş. *Casper*, *Excalibur* and *NVIDIA* are trademarks of their respective owners and are used only to describe compatibility.
> It writes directly to hardware. Use it entirely at your own risk; there is no warranty of any kind.

Tested on:

- Casper Excalibur G870 (i5-12450H, RTX 4060): Windows 11 and CachyOS / KDE Plasma (Wayland)
- Casper Excalibur G770 (i5-12450H, RTX 3050): Windows 11

No other model has been tested. The Linux packages for Ubuntu/Debian and Fedora have only been built, not tried on hardware.

## Screenshots

*Taken from the interface preview with sample data.*

| | |
|---|---|
| ![Home](docs/screenshots/home.jpg) | ![Processor](docs/screenshots/processor.jpg) |
| ![Fans](docs/screenshots/fans.jpg) | ![RGB keyboard](docs/screenshots/keyboard.jpg) |
| ![Graphics card](docs/screenshots/graphics.jpg) | ![History](docs/screenshots/history.jpg) |
| ![Settings](docs/screenshots/settings.jpg) | |

## Features

- **Fans:** automatic, built-in curves (Silent / Balanced / Turbo), a custom curve you edit by dragging, or a fixed speed. Safety rules always apply: 20% minimum, 100% at 90 °C (until it drops below 85 °C), and 100% if the temperature cannot be read.
- **Power mode:** Silent / Balanced / Turbo.
- **Processor:** PL1/PL2 power limits, energy preference (EPP) and turbo. Built-in profiles stay within the manufacturer limit; the Custom profile allows more, as far as the BIOS permits.
- **Saved profiles:** named profiles for processor, fan curve and RGB, with export and import as text.
- **RGB keyboard:** effects, three colour zones, brightness and off.
- **Live readings:** core clocks, processor package power, graphics card, memory and battery, plus power and temperature graphs for the last 2 hours.
- **Interface:** system tray, compact mode, 10 colour themes and 8 languages (English, Türkçe, Deutsch, Español, Français, Italiano, Português, Русский).

## Install on Windows

Download the MSI from the [latest release](https://github.com/ardatz/xeliburcenter/releases/latest) and run it. The service and the PawnIO driver needed for hardware access are included. Later versions can be installed from Settings > Updates inside the app.

To build the MSI from source: `scripts/msi-derle.ps1`

## Install on Linux

Download the package for your distribution from the [latest release](https://github.com/ardatz/xeliburcenter/releases/latest). One package holds the app, the background service and the command line tool; installing it sets the service up and adds you to the `xeliburcenter` group. Log out and back in once after the first install.

| Distribution | File | Install |
|---|---|---|
| Arch / CachyOS | `.pkg.tar.zst` | `sudo pacman -U ./xeliburcenter-*.pkg.tar.zst` |
| Ubuntu / Debian | `.deb` | `sudo apt install ./Xeliburcenter_*.deb` |
| Fedora | `.rpm` | `sudo dnf install ./Xeliburcenter-*.rpm` |

Settings > Updates in the app picks the package that matches how it was installed, checks its signature and asks for your password before installing.

Hardware access needs two kernel modules. The packages take care of them:

| | Fan control | RGB, power mode, fan speed |
|---|---|---|
| Arch / CachyOS | `ec_sys` (in the kernel) | `acpi_call-dkms` (dependency) |
| Ubuntu / Debian | `xeliburcenter_ec` (built by the package) | `acpi-call-dkms` (dependency) |
| Fedora | `xeliburcenter_ec` (built by the package) | `acpi_call` (bundled, built by the package) |

`xeliburcenter_ec` is a small module in `packaging/kmod/ec`: it only allows writing the two fan target registers.

### Fedora

**Not tested on Fedora hardware.** The install and the module build were checked in a container.

1. Install the package: `sudo dnf install ./Xeliburcenter-*.rpm`
2. Reboot.
3. Check: `lsmod | grep -E "xeliburcenter_ec|acpi_call"` should list both, then `xeliburcenter ctl status` should show temperatures and fan speeds.

If `dnf` installed a newer kernel together with the package, reboot into it first. If the modules are missing, run `sudo sh /usr/lib/xeliburcenter/kmod-setup`.

### Secure Boot

With Secure Boot on, the modules built on your machine load only after you enrol the DKMS key once:

1. `sudo mokutil --import /var/lib/dkms/mok.pub` and choose a one-time password.
2. Reboot. On the blue screen pick **Enroll MOK**, continue, enter that password, reboot.

This lets modules built by DKMS on your machine load, including `acpi_call`, which allows root to call ACPI methods. If you do not want that, do not install the package on a Secure Boot system. Fan control with `ec_sys` (Arch) does not work while Secure Boot locks the kernel down.

To build the packages: `cd packaging && makepkg -f` (Arch), `scripts/linux-paketle.sh deb` or `rpm` (needs Docker).

## Command line

```bash
xeliburcenter ctl status
xeliburcenter ctl power turbo                 # turbo | balanced | silent
xeliburcenter ctl fan-preset balanced
xeliburcenter ctl cpu-custom 45 90 --epp balance_performance --turbo on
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
