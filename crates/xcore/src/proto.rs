//! Servis ile istemciler (CLI, Tauri) arasındaki protokol: satır başına bir JSON nesnesi.
use crate::acpi::{EcTelemetry, LedMode, PowerMode, Rgb};
use crate::cpu::{CpuSetting, CpuStatus};
use crate::fan::{FanCurve, Preset};
use crate::powersave::{PowerSaveMode, PowerSaveStatus};
use serde::{Deserialize, Serialize};

pub const DEFAULT_SOCKET: &str = "/run/xeliburcenter/daemon.sock";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FanSetting {
    /// Fanlar EC'nin kendi otomatik modunda.
    Auto,
    /// Sabit yüzde (alt sınır 20). Acil durumda (90 °C) servis %100'e çıkarır.
    Manual { cpu: u8, gpu: u8 },
    /// Hazır eğri.
    Preset { preset: Preset },
    /// Özel eğri.
    Curve { curve: FanCurve },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LedSetting {
    /// `speed` (0 yavaş, 1 orta, 2 hızlı) yalnızca döngü / gökkuşağı için; bunlar servis tarafında yazılımla canlandırılır.
    Keyboard { mode: LedMode, color: Rgb, brightness: u8, #[serde(default = "default_speed")] speed: u8 },
    /// Üç bölge ayrı renk; `mode` her bölgeye uygulanır (eski kayıtlarda yok → sabit).
    Zones { left: Rgb, center: Rgb, right: Rgb, brightness: u8, #[serde(default = "default_zone_mode")] mode: LedMode, #[serde(default = "default_speed")] speed: u8 },
    Off,
}

fn default_speed() -> u8 { 1 }
fn default_zone_mode() -> LedMode { LedMode::Static }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    Status,
    SetFan { setting: FanSetting },
    SetPower { mode: PowerMode },
    SetLed { setting: LedSetting },
    SetCpu { setting: CpuSetting },
    SetPowerSave { mode: PowerSaveMode },
    /// Son ölçümlerin geçmişi (servis bellekte tutar).
    History,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FanStatus {
    /// "auto" | "manual" | "curve"
    pub mode: String,
    /// Servisin EC'ye en son yazdığı hedefler.
    pub cpu_percent: Option<u8>,
    pub gpu_percent: Option<u8>,
    /// Acil durum (aşırı sıcaklık) geçersiz kılması şu an etkin mi.
    pub emergency: bool,
    /// Etkin eğri (curve modunda). Eski servislerde yoktur.
    #[serde(default)]
    pub curve: Option<FanCurve>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceStatus {
    pub version: String,
    pub telemetry: Option<EcTelemetry>,
    pub power_mode: Option<PowerMode>,
    pub fan: FanStatus,
    pub led: Option<LedSetting>,
    pub last_error: Option<String>,
    /// CPU güç durumu (eski servislerde yoktur).
    #[serde(default)]
    pub cpu: Option<CpuStatus>,
    /// İstenen CPU profili.
    #[serde(default)]
    pub cpu_setting: Option<CpuSetting>,
    /// Pil tasarrufu durumu (eski servislerde yoktur).
    #[serde(default)]
    pub powersave: Option<PowerSaveStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Response {
    Ok,
    Error { message: String },
    Status { status: ServiceStatus },
    History { samples: Vec<HistorySample> },
}

/// Servisin periyodik aldığı bir ölçüm (grafikler için).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistorySample {
    /// Unix zamanı (sn).
    pub t: u64,
    pub cpu_c: Option<u32>,
    pub gpu_c: Option<u32>,
    /// İşlemci paketi gücü (W), RAPL okunamıyorsa None.
    pub cpu_w: Option<f32>,
    pub cpu_rpm: Option<u32>,
    pub gpu_rpm: Option<u32>,
}

/// Kalıcı ayarlar (servis açılışta geri yükler).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_fan")]
    pub fan: FanSetting,
    pub power: Option<PowerMode>,
    pub led: Option<LedSetting>,
    #[serde(default)]
    pub cpu: Option<CpuSetting>,
    #[serde(default)]
    pub powersave: PowerSaveMode,
}

fn default_fan() -> FanSetting { FanSetting::Auto }

impl Default for FanSetting {
    fn default() -> Self { FanSetting::Auto }
}
