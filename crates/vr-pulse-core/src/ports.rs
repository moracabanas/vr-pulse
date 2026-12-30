use crate::catalog::CatalogEntry;
use crate::error::DomainError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WlanInterfaceSnapshot {
    pub interface_guid: String,
    pub previous_bg_scan: Option<bool>,
    pub previous_media_streaming: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct WlanSnapshot {
    pub interfaces: Vec<WlanInterfaceSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoppedProcessRecord {
    pub executable: String,
    pub full_path: Option<String>,
    pub relaunch_on_exit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveSnapshot {
    pub activated_epoch_ms: u64,
    pub trigger_label: String,
    pub stopped_services: Vec<String>,
    pub stopped_processes: Vec<StoppedProcessRecord>,
    pub boosted_executables: Vec<String>,
    pub wlan_snapshot: Option<WlanSnapshot>,
    pub timer_half_ms_active: bool,
    pub wsl_was_shutdown: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TelemetrySnapshot {
    pub free_ram_gb: f32,
    pub app_ram_mb: f32,
    pub wifi_bg_scan_blocked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedVrSession {
    pub source_name: String,
    pub executable_name: Option<String>,
}

pub trait ServicePort: Send + Sync {
    fn is_running(&self, service_name: &str) -> Result<bool, DomainError>;
    fn stop(&self, service_name: &str) -> Result<(), DomainError>;
    fn start(&self, service_name: &str) -> Result<(), DomainError>;
}

pub trait ProcessPort: Send + Sync {
    fn running_launch_target(&self, executable: &str) -> Result<Option<String>, DomainError>;
    fn terminate_by_name(&self, executable: &str) -> Result<(), DomainError>;
    fn relaunch_minimized(&self, full_path: &str) -> Result<(), DomainError>;
    fn set_high_priority(&self, executable: &str) -> Result<bool, DomainError>;
    fn restore_normal_priority(&self, executable: &str) -> Result<(), DomainError>;
}

pub trait WlanPort: Send + Sync {
    fn apply_vr_low_latency(
        &self,
        disable_bg_scan: bool,
        media_streaming: bool,
    ) -> Result<WlanSnapshot, DomainError>;
    fn restore(&self, snapshot: &WlanSnapshot) -> Result<(), DomainError>;
    fn force_restore_defaults(&self) -> Result<(), DomainError>;
}

pub trait TimerPort: Send + Sync {
    fn enable_half_ms(&self) -> Result<(), DomainError>;
    fn restore(&self) -> Result<(), DomainError>;
}

pub trait WslPort: Send + Sync {
    fn shutdown(&self) -> Result<(), DomainError>;
}

pub trait AutostartPort: Send + Sync {
    fn is_enabled(&self) -> Result<bool, DomainError>;
    fn set_enabled(&self, enabled: bool) -> Result<(), DomainError>;
}

pub trait StateStorePort: Send + Sync {
    fn save_snapshot(&self, snapshot: &ActiveSnapshot) -> Result<(), DomainError>;
    fn load_snapshot(&self) -> Result<Option<ActiveSnapshot>, DomainError>;
    fn clear_snapshot(&self) -> Result<(), DomainError>;
}

pub trait VrDetectorPort: Send + Sync {
    fn detect_active_session(&self, custom_executables: &[String]) -> Option<DetectedVrSession>;
}

pub trait SystemTelemetryPort: Send + Sync {
    fn sample(&self, wifi_bg_scan_blocked: bool) -> TelemetrySnapshot;
}

pub trait ClockPort: Send + Sync {
    fn now_epoch_ms(&self) -> u64;
}

pub trait CatalogPort: Send + Sync {
    fn services(&self) -> Result<Vec<CatalogEntry>, DomainError>;
    fn running_apps(&self) -> Result<Vec<CatalogEntry>, DomainError>;
    fn installed_apps(&self) -> Result<Vec<CatalogEntry>, DomainError>;
}
