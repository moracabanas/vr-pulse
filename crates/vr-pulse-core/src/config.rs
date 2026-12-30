use crate::error::DomainError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LanguagePreference {
    #[default]
    Auto,
    Es,
    En,
}

impl LanguagePreference {
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Es,
            Self::Es => Self::En,
            Self::En => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedService {
    pub name: String,
    pub label: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedProcess {
    pub executable: String,
    pub label: String,
    pub enabled: bool,
    pub relaunch_on_exit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub autostart_with_windows: bool,
    pub autostart_with_vr_games: bool,
    pub language: LanguagePreference,
    pub wifi_disable_bg_scan: bool,
    pub wifi_media_streaming_mode: bool,
    pub timer_half_ms_enabled: bool,
    pub shutdown_wsl_on_vr: bool,
    pub boost_vr_priority: bool,
    pub hysteresis_seconds: u64,
    pub check_updates_automatically: bool,
    pub services: Vec<ManagedService>,
    pub processes: Vec<ManagedProcess>,
    pub vr_priority_targets: Vec<String>,
    pub custom_vr_executables: Vec<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            autostart_with_windows: true,
            autostart_with_vr_games: true,
            language: LanguagePreference::Auto,
            wifi_disable_bg_scan: true,
            wifi_media_streaming_mode: true,
            timer_half_ms_enabled: true,
            shutdown_wsl_on_vr: false,
            boost_vr_priority: true,
            hysteresis_seconds: 15,
            check_updates_automatically: true,
            services: vec![
                ManagedService {
                    name: "Parsec".to_owned(),
                    label: "Parsec".to_owned(),
                    enabled: true,
                },
                ManagedService {
                    name: "ApolloService".to_owned(),
                    label: "Apollo".to_owned(),
                    enabled: true,
                },
                ManagedService {
                    name: "MISS".to_owned(),
                    label: "Moonlight".to_owned(),
                    enabled: false,
                },
                ManagedService {
                    name: "GSv6FwdSvc".to_owned(),
                    label: "Moonlight v6".to_owned(),
                    enabled: true,
                },
                ManagedService {
                    name: "CloudflareWARP".to_owned(),
                    label: "WARP".to_owned(),
                    enabled: true,
                },
                ManagedService {
                    name: "WSearch".to_owned(),
                    label: "WSearch".to_owned(),
                    enabled: true,
                },
                ManagedService {
                    name: "MixedRealityLinkSvc".to_owned(),
                    label: "MixedReality".to_owned(),
                    enabled: true,
                },
            ],
            processes: vec![
                ManagedProcess {
                    executable: "qbittorrent.exe".to_owned(),
                    label: "qBittorrent".to_owned(),
                    enabled: true,
                    relaunch_on_exit: true,
                },
                ManagedProcess {
                    executable: "parsecd.exe".to_owned(),
                    label: "parsecd".to_owned(),
                    enabled: true,
                    relaunch_on_exit: false,
                },
            ],
            vr_priority_targets: vec![
                "VirtualDesktop.Streamer.exe".to_owned(),
                "vrserver.exe".to_owned(),
                "vrcompositor.exe".to_owned(),
                "OVRServer_x64.exe".to_owned(),
            ],
            custom_vr_executables: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddedTarget {
    Service(String),
    Process(String),
    VrExecutable(String),
}

impl AppConfig {
    pub fn from_toml_str(raw: &str) -> Result<Self, DomainError> {
        let mut parsed: Self = toml::from_str(raw)
            .map_err(|err| DomainError::Config(format!("invalid config.toml: {err}")))?;
        parsed.normalize();
        Ok(parsed)
    }

    pub fn to_toml_string(&self) -> Result<String, DomainError> {
        toml::to_string_pretty(self)
            .map_err(|err| DomainError::Config(format!("failed serializing config: {err}")))
    }

    pub fn normalize(&mut self) {
        if self.hysteresis_seconds < 3 {
            self.hysteresis_seconds = 5;
        } else if self.hysteresis_seconds > 300 {
            self.hysteresis_seconds = 300;
        }
    }

    pub fn cycle_hysteresis(&mut self) {
        self.hysteresis_seconds = match self.hysteresis_seconds {
            0..=5 => 15,
            6..=15 => 30,
            16..=30 => 60,
            _ => 5,
        };
    }

    pub fn add_inline_entry(&mut self, raw_input: &str) -> Result<AddedTarget, DomainError> {
        let trimmed = raw_input.trim();
        if trimmed.is_empty() {
            return Err(DomainError::Config("empty entry".to_owned()));
        }

        if let Some(rest) = trimmed
            .strip_prefix("vr:")
            .or_else(|| trimmed.strip_prefix("VR:"))
        {
            let exe = normalize_exe_name(rest)?;
            if !self
                .custom_vr_executables
                .iter()
                .any(|item| item.eq_ignore_ascii_case(&exe))
            {
                self.custom_vr_executables.push(exe.clone());
            }
            return Ok(AddedTarget::VrExecutable(exe));
        }

        if trimmed.to_ascii_lowercase().ends_with(".exe") {
            let exe = normalize_exe_name(trimmed)?;
            if let Some(existing) = self
                .processes
                .iter_mut()
                .find(|item| item.executable.eq_ignore_ascii_case(&exe))
            {
                existing.enabled = true;
            } else {
                let label = exe.strip_suffix(".exe").unwrap_or(&exe).to_owned();
                self.processes.push(ManagedProcess {
                    executable: exe.clone(),
                    label,
                    enabled: true,
                    relaunch_on_exit: true,
                });
            }
            return Ok(AddedTarget::Process(exe));
        }

        if trimmed
            .chars()
            .any(|c| c.is_control() || c == '\\' || c == '/')
        {
            return Err(DomainError::Config("invalid service name".to_owned()));
        }

        let service_name = trimmed.to_owned();
        if let Some(existing) = self
            .services
            .iter_mut()
            .find(|item| item.name.eq_ignore_ascii_case(&service_name))
        {
            existing.enabled = true;
        } else {
            self.services.push(ManagedService {
                name: service_name.clone(),
                label: service_name.clone(),
                enabled: true,
            });
        }
        Ok(AddedTarget::Service(service_name))
    }
}

fn normalize_exe_name(raw: &str) -> Result<String, DomainError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| c.is_control() || c == '\\' || c == '/')
    {
        return Err(DomainError::Config("invalid executable name".to_owned()));
    }
    if trimmed.to_ascii_lowercase().ends_with(".exe") {
        Ok(trimmed.to_owned())
    } else {
        Ok(format!("{trimmed}.exe"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_default_config_preserves_presets() {
        let cfg = AppConfig::default();
        let encoded = cfg.to_toml_string().unwrap();
        let decoded = AppConfig::from_toml_str(&encoded).unwrap();
        assert_eq!(cfg, decoded);
        assert!(decoded.services.iter().any(|s| s.name == "Parsec"));
        assert!(
            decoded
                .processes
                .iter()
                .any(|p| p.executable == "qbittorrent.exe")
        );
    }

    #[test]
    fn inline_entry_routes_service_process_and_vr_game() {
        let mut cfg = AppConfig::default();
        assert_eq!(
            cfg.add_inline_entry("Spooler").unwrap(),
            AddedTarget::Service("Spooler".to_owned())
        );
        assert_eq!(
            cfg.add_inline_entry("Discord.exe").unwrap(),
            AddedTarget::Process("Discord.exe".to_owned())
        );
        assert_eq!(
            cfg.add_inline_entry("vr:hlvr").unwrap(),
            AddedTarget::VrExecutable("hlvr.exe".to_owned())
        );
        assert!(cfg.add_inline_entry("   ").is_err());
        assert!(cfg.add_inline_entry("bad\\path").is_err());
    }

    #[test]
    fn hysteresis_cycles_through_expected_presets() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.hysteresis_seconds, 15);
        cfg.cycle_hysteresis();
        assert_eq!(cfg.hysteresis_seconds, 30);
        cfg.cycle_hysteresis();
        assert_eq!(cfg.hysteresis_seconds, 60);
        cfg.cycle_hysteresis();
        assert_eq!(cfg.hysteresis_seconds, 5);
        cfg.cycle_hysteresis();
        assert_eq!(cfg.hysteresis_seconds, 15);
    }
}
