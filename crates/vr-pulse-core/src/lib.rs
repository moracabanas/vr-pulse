pub mod catalog;
pub mod config;
pub mod engine;
pub mod error;
pub mod i18n;
pub mod ports;
pub mod progress;
pub mod updater;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
