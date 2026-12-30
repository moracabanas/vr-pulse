use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum DomainError {
    #[error("configuration error: {0}")]
    Config(String),
    #[error("service error ({service}): {detail}")]
    Service { service: String, detail: String },
    #[error("process error ({process}): {detail}")]
    Process { process: String, detail: String },
    #[error("wlan error: {0}")]
    Wlan(String),
    #[error("timer error: {0}")]
    Timer(String),
    #[error("wsl error: {0}")]
    Wsl(String),
    #[error("autostart error: {0}")]
    Autostart(String),
    #[error("state store error: {0}")]
    Store(String),
    #[error("update error: {0}")]
    Update(String),
}
