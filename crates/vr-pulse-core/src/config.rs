use crate::catalog::{CatalogEntry, TargetKind, TargetRef, is_protected};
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
                    label: "Windows Search".to_owned(),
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
pub struct PauseTarget {
    pub target: TargetRef,
    pub label: String,
    pub enabled: bool,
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
        for service in &mut self.services {
            if service.name == "WSearch" && service.label == "WSearch" {
                service.label = "Windows Search".to_owned();
            }
        }
    }

    pub fn targets(&self) -> Vec<PauseTarget> {
        let services = self.services.iter().map(|item| PauseTarget {
            target: TargetRef::service(item.name.clone()),
            label: item.label.clone(),
            enabled: item.enabled,
        });
        let apps = self.processes.iter().map(|item| PauseTarget {
            target: TargetRef::app(item.executable.clone()),
            label: item.label.clone(),
            enabled: item.enabled,
        });
        services.chain(apps).collect()
    }

    pub fn contains_target(&self, target: &TargetRef) -> bool {
        self.targets()
            .iter()
            .any(|item| target.matches(item.target.kind, &item.target.id))
    }

    pub fn label_for(&self, target: &TargetRef) -> Option<String> {
        self.targets()
            .into_iter()
            .find(|item| target.matches(item.target.kind, &item.target.id))
            .map(|item| item.label)
    }

    pub fn is_vr_target(&self, target: &TargetRef) -> bool {
        target.kind == TargetKind::App
            && self
                .vr_priority_targets
                .iter()
                .chain(&self.custom_vr_executables)
                .any(|exe| exe.eq_ignore_ascii_case(&target.id))
    }

    pub fn toggle_target(&mut self, target: &TargetRef) -> bool {
        let slot = match target.kind {
            TargetKind::Service => self
                .services
                .iter_mut()
                .find(|item| target.matches(TargetKind::Service, &item.name))
                .map(|item| &mut item.enabled),
            TargetKind::App => self
                .processes
                .iter_mut()
                .find(|item| target.matches(TargetKind::App, &item.executable))
                .map(|item| &mut item.enabled),
        };
        match slot {
            Some(enabled) => {
                *enabled = !*enabled;
                true
            }
            None => false,
        }
    }

    pub fn remove_target(&mut self, target: &TargetRef) -> bool {
        let before = self.services.len() + self.processes.len();
        self.services
            .retain(|item| !target.matches(TargetKind::Service, &item.name));
        self.processes
            .retain(|item| !target.matches(TargetKind::App, &item.executable));
        self.services.len() + self.processes.len() < before
    }

    pub fn add_catalog_entry(&mut self, entry: &CatalogEntry) -> Result<(), DomainError> {
        let target = &entry.target;
        if is_protected(target) || self.is_vr_target(target) {
            return Err(DomainError::Config(format!(
                "{} cannot be paused",
                target.id
            )));
        }
        if self.contains_target(target) {
            return Ok(());
        }
        match target.kind {
            TargetKind::Service => self.services.push(ManagedService {
                name: target.id.clone(),
                label: entry.display_name.clone(),
                enabled: true,
            }),
            TargetKind::App => self.processes.push(ManagedProcess {
                executable: target.id.clone(),
                label: entry.display_name.clone(),
                enabled: true,
                relaunch_on_exit: true,
            }),
        }
        Ok(())
    }

    pub fn add_vr_executable(&mut self, raw: &str) -> Result<String, DomainError> {
        let exe = normalize_exe_name(raw)?;
        if !self
            .custom_vr_executables
            .iter()
            .any(|item| item.eq_ignore_ascii_case(&exe))
        {
            self.custom_vr_executables.push(exe.clone());
        }
        Ok(exe)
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

    fn catalog_entry(target: TargetRef, name: &str) -> CatalogEntry {
        CatalogEntry {
            target,
            display_name: name.to_owned(),
            running: true,
            instances: 1,
            memory_bytes: 0,
        }
    }

    #[test]
    fn removing_every_target_survives_a_save_and_reload() {
        let mut cfg = AppConfig::default();
        for item in cfg.targets() {
            assert!(cfg.remove_target(&item.target));
            assert!(!cfg.remove_target(&item.target));
            let reloaded = AppConfig::from_toml_str(&cfg.to_toml_string().unwrap()).unwrap();
            assert_eq!(reloaded, cfg);
        }
        assert!(cfg.targets().is_empty());
    }

    #[test]
    fn removing_only_apps_or_only_services_survives_a_reload() {
        for kind in [TargetKind::App, TargetKind::Service] {
            let mut cfg = AppConfig::default();
            for item in cfg.targets() {
                if item.target.kind == kind {
                    cfg.remove_target(&item.target);
                }
            }
            let reloaded = AppConfig::from_toml_str(&cfg.to_toml_string().unwrap()).unwrap();
            assert_eq!(reloaded, cfg);
        }
    }

    #[test]
    fn removal_and_toggle_ignore_case_and_respect_kind() {
        let mut cfg = AppConfig::default();
        assert!(!cfg.remove_target(&TargetRef::app("Parsec")));
        assert!(cfg.toggle_target(&TargetRef::service("PARSEC")));
        assert!(!cfg.services[0].enabled);
        assert!(cfg.remove_target(&TargetRef::service("parsec")));
        assert!(!cfg.toggle_target(&TargetRef::service("Parsec")));
        assert!(cfg.contains_target(&TargetRef::app("PARSECD.EXE")));
    }

    #[test]
    fn catalog_entries_are_added_once_and_protected_ones_are_rejected() {
        let mut cfg = AppConfig::default();
        let gemini = catalog_entry(TargetRef::app("GeminiAppLauncher.exe"), "Gemini");
        cfg.add_catalog_entry(&gemini).unwrap();
        cfg.add_catalog_entry(&gemini).unwrap();
        let copies = cfg
            .targets()
            .iter()
            .filter(|item| item.target == gemini.target)
            .count();
        assert_eq!(copies, 1);
        assert_eq!(cfg.label_for(&gemini.target).as_deref(), Some("Gemini"));
        for blocked in [
            TargetRef::app("lsass.exe"),
            TargetRef::app("VRSERVER.exe"),
            TargetRef::service("RpcSs"),
        ] {
            assert!(cfg.add_catalog_entry(&catalog_entry(blocked, "x")).is_err());
        }
    }

    #[test]
    fn config_written_by_first_release_loads_with_all_entries() {
        let raw = r#"
hysteresis_seconds = 30
custom_vr_executables = []

[[services]]
name = "WSearch"
label = "WSearch"
enabled = false

[[services]]
name = "gemini"
label = "gemini"
enabled = true

[[processes]]
executable = "qbittorrent.exe"
label = "qBittorrent"
enabled = true
relaunch_on_exit = true
"#;
        let cfg = AppConfig::from_toml_str(raw).unwrap();
        assert_eq!(cfg.targets().len(), 3);
        assert_eq!(cfg.hysteresis_seconds, 30);
        assert_eq!(cfg.services[0].label, "Windows Search");
        assert!(!cfg.services[0].enabled);
        assert!(cfg.contains_target(&TargetRef::service("gemini")));
    }
}
