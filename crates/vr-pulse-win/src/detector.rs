use crate::process::list_running_processes;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use vr_pulse_core::ports::{DetectedVrSession, VrDetectorPort};

const DEFAULT_OPENXR_LOG: &str = r"C:\ProgramData\Virtual Desktop\OpenXR.log";
const KNOWN_VR_RUNTIMES: &[(&str, &str)] = &[
    ("vrserver.exe", "SteamVR"),
    ("vrcompositor.exe", "SteamVR"),
    ("OculusDash.exe", "Meta Link"),
    ("oculus-runtime.exe", "Meta Link"),
];

struct OpenXrCache {
    last_modified: Option<SystemTime>,
    executable: Option<String>,
}

pub struct HybridVrDetector {
    openxr_log_path: PathBuf,
    cache: Mutex<OpenXrCache>,
}

impl Default for HybridVrDetector {
    fn default() -> Self {
        Self::new(PathBuf::from(DEFAULT_OPENXR_LOG))
    }
}

impl HybridVrDetector {
    pub fn new(openxr_log_path: PathBuf) -> Self {
        Self {
            openxr_log_path,
            cache: Mutex::new(OpenXrCache {
                last_modified: None,
                executable: None,
            }),
        }
    }

    fn current_openxr_executable(&self) -> Option<String> {
        let meta = fs::metadata(&self.openxr_log_path).ok()?;
        let modified = meta.modified().ok()?;
        let age = SystemTime::now().duration_since(modified).ok()?;
        if age > Duration::from_secs(12 * 3600) {
            return None;
        }
        let mut guard = self.cache.lock().ok()?;
        if guard.last_modified == Some(modified) {
            return guard.executable.clone();
        }
        let parsed = read_openxr_log_executable(&self.openxr_log_path);
        guard.last_modified = Some(modified);
        guard.executable = parsed.clone();
        parsed
    }
}

pub fn parse_openxr_log_executable(content: &str) -> Option<String> {
    let mut latest = None;
    for line in content.lines() {
        let Some(after_app) = line.split("Application:").nth(1) else {
            continue;
        };
        if let Some(open_paren) = after_app.find('(')
            && let Some(rest) = after_app.get(open_paren + 1..)
            && let Some(close_paren) = rest.find(')')
            && let Some(candidate) = rest.get(..close_paren)
        {
            let trimmed = candidate.trim();
            if trimmed.to_ascii_lowercase().ends_with(".exe") {
                latest = Some(trimmed.to_owned());
            }
        }
    }
    latest
}

fn read_openxr_log_executable(path: &Path) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    parse_openxr_log_executable(&content)
}

impl VrDetectorPort for HybridVrDetector {
    fn detect_active_session(&self, custom_executables: &[String]) -> Option<DetectedVrSession> {
        let running = list_running_processes().ok()?;

        for (runtime_exe, label) in KNOWN_VR_RUNTIMES {
            if running
                .iter()
                .any(|p| p.exe_name.eq_ignore_ascii_case(runtime_exe))
            {
                let custom_match = custom_executables
                    .iter()
                    .find(|exe| running.iter().any(|p| p.exe_name.eq_ignore_ascii_case(exe)));
                return Some(DetectedVrSession {
                    source_name: (*label).to_owned(),
                    executable_name: custom_match.cloned(),
                });
            }
        }

        if let Some(openxr_exe) = self.current_openxr_executable()
            && running
                .iter()
                .any(|p| p.exe_name.eq_ignore_ascii_case(&openxr_exe))
        {
            return Some(DetectedVrSession {
                source_name: "VDXR".to_owned(),
                executable_name: Some(openxr_exe),
            });
        }

        for custom in custom_executables {
            if running
                .iter()
                .any(|p| p.exe_name.eq_ignore_ascii_case(custom))
            {
                return Some(DetectedVrSession {
                    source_name: custom.clone(),
                    executable_name: Some(custom.clone()),
                });
            }
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_virtual_desktop_openxr_log_uevr_entry() {
        let sample = "\
2026-12-28 21:33:25 +0100: VirtualDesktopOpenXR - v1.1.0\n\
2026-12-28 21:33:25 +0100: Application: UEVR_CityCarDriving2-Win64-Shipping (CityCarDriving2-Win64-Shipping.exe); Engine: \n\
2026-12-28 21:33:25 +0100: Using Virtual Desktop runtime\n";
        assert_eq!(
            parse_openxr_log_executable(sample),
            Some("CityCarDriving2-Win64-Shipping.exe".to_owned())
        );
    }

    #[test]
    fn every_detected_vr_runtime_is_protected_from_being_paused() {
        use vr_pulse_core::catalog::{TargetRef, is_protected};
        for (executable, _) in KNOWN_VR_RUNTIMES {
            assert!(is_protected(&TargetRef::app(*executable)), "{executable}");
        }
    }
}
