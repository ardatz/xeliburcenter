//! Casper Excalibur için Linux donanım çekirdeği (GPL-3.0-or-later).
//! Fan register düzeni E-Helper (GPL-3.0) ve ExcaliburReimagined (MIT) projelerinden alınmıştır.
// Windows'ta Linux'a özel yardımcılar kullanılmıyor (yerine win.rs).
#![cfg_attr(windows, allow(dead_code, unused_imports))]
pub mod specs;
pub mod acpi;
pub mod ec;
pub mod fan;
pub mod battery;
pub mod powersave;
pub mod live;
pub mod info;
pub mod client;
pub mod cpu;
pub mod proto;
#[cfg(windows)]
pub mod win;
