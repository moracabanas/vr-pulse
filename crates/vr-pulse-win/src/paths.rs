use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use vr_pulse_core::config::AppConfig;
use vr_pulse_core::error::DomainError;
use windows::Win32::Globalization::GetUserDefaultUILanguage;

pub fn config_dir() -> PathBuf {
    env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("vr-pulse")
}

pub fn state_dir() -> PathBuf {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("vr-pulse")
}

pub fn config_file_path() -> PathBuf {
    config_dir().join("config.toml")
}

pub fn active_state_path() -> PathBuf {
    state_dir().join("active_state.json")
}

pub fn log_file_path() -> PathBuf {
    state_dir().join("vr-pulse.log")
}

pub fn load_or_create_config() -> Result<AppConfig, DomainError> {
    let path = config_file_path();
    if path.exists() {
        let content = fs::read_to_string(&path)
            .map_err(|err| DomainError::Config(format!("failed reading config.toml: {err}")))?;
        AppConfig::from_toml_str(&content)
    } else {
        let cfg = AppConfig::default();
        save_config(&cfg)?;
        Ok(cfg)
    }
}

pub fn save_config(cfg: &AppConfig) -> Result<(), DomainError> {
    let path = config_file_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| DomainError::Config(format!("failed creating config dir: {err}")))?;
    }
    let serialized = cfg.to_toml_string()?;
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, serialized)
        .map_err(|err| DomainError::Config(format!("failed writing temp config: {err}")))?;
    fs::rename(&tmp, &path).or_else(|_| {
        let _ = fs::remove_file(&path);
        fs::rename(&tmp, &path)
            .map_err(|err| DomainError::Config(format!("failed committing config: {err}")))
    })
}

pub fn append_log(message: &str) {
    let path = log_file_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(meta) = fs::metadata(&path)
        && meta.len() > 512 * 1024
    {
        let backup = path.with_extension("log.old");
        let _ = fs::remove_file(&backup);
        let _ = fs::rename(&path, &backup);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(file, "[{ts}] {message}");
    }
}

pub fn detect_system_is_spanish() -> bool {
    let lang_id = unsafe { GetUserDefaultUILanguage() };
    (lang_id & 0x03FF) == 0x0A
}
