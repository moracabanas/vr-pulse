use crate::session::{DetectionLink, EngineAdapters, Reporter, SessionEvent, SessionHandle};
use crate::tray::TrayController;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};
use vr_pulse_core::APP_VERSION;
use vr_pulse_core::catalog::{Catalog, CatalogEntry};
use vr_pulse_core::config::AppConfig;
use vr_pulse_core::error::DomainError;
use vr_pulse_core::i18n::Strings;
use vr_pulse_core::ports::{
    AutostartPort, CatalogPort, SystemTelemetryPort, TelemetrySnapshot, VrDetectorPort,
};
use vr_pulse_core::updater::{UpdateAvailability, UpdateManifest};
use vr_pulse_win::autostart::WinAutostartAdapter;
use vr_pulse_win::catalog::WinCatalogAdapter;
use vr_pulse_win::detector::HybridVrDetector;
use vr_pulse_win::paths::{append_log, config_file_path, load_or_create_config, save_config};
use vr_pulse_win::process::WinProcessAdapter;
use vr_pulse_win::service::WinServiceAdapter;
use vr_pulse_win::store::FileStateStore;
use vr_pulse_win::telemetry::{SystemClock, WinTelemetryAdapter};
use vr_pulse_win::timer::WinTimerAdapter;
use vr_pulse_win::updater_net::{check_github_update, download_and_verify_installer};
use vr_pulse_win::wlan::WinWlanAdapter;
use vr_pulse_win::wsl::WinWslAdapter;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const POLL_INTERVAL: Duration = Duration::from_secs(2);
const FIRST_UPDATE_CHECK: Duration = Duration::from_secs(15);
const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 3600);

pub enum BgEvent {
    Session(SessionEvent),
    UpdateChecked(Result<UpdateAvailability, String>),
    UpdateProgress {
        version: String,
        percent: u8,
    },
    UpdateReady(Result<PathBuf, String>),
    CatalogLoaded {
        generation: u64,
        catalog: Catalog,
    },
    InstalledLoaded {
        generation: u64,
        apps: Vec<CatalogEntry>,
    },
}

#[derive(Clone)]
struct Mailer {
    tx: mpsc::Sender<BgEvent>,
    hwnd: usize,
    message: u32,
}

impl Mailer {
    fn post(&self, event: BgEvent) {
        let _ = self.tx.send(event);
        let _ = unsafe {
            PostMessageW(
                HWND(self.hwnd as *mut _),
                self.message,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
}

pub struct LiveHost {
    mailer: Mailer,
    inbox: mpsc::Receiver<BgEvent>,
    session: Arc<SessionHandle>,
    detector_enabled: Arc<AtomicBool>,
    custom_vr: Arc<Mutex<Vec<String>>>,
    stop_threads: Arc<AtomicBool>,
    tray: TrayController,
    config_mtime: Option<SystemTime>,
}

fn windows_adapters() -> EngineAdapters {
    EngineAdapters {
        services: Box::new(WinServiceAdapter),
        processes: Box::new(WinProcessAdapter),
        wlan: Box::new(WinWlanAdapter::new()),
        timer: Box::new(WinTimerAdapter::new()),
        wsl: Box::new(WinWslAdapter),
        store: Box::new(FileStateStore::default()),
        clock: Box::new(SystemClock),
    }
}

fn config_modified_at() -> Option<SystemTime> {
    fs::metadata(config_file_path())
        .and_then(|meta| meta.modified())
        .ok()
}

impl LiveHost {
    pub fn start(hwnd: HWND, message: u32) -> Result<(Self, AppConfig), String> {
        let mut config = load_or_create_config().unwrap_or_default();
        let config_mtime = config_modified_at();
        if let Ok(registered) = WinAutostartAdapter.is_enabled() {
            config.autostart_with_windows = registered;
        }

        let (tx, inbox) = mpsc::channel();
        let mailer = Mailer {
            tx,
            hwnd: hwnd.0 as usize,
            message,
        };
        let engaged = Arc::new(AtomicBool::new(false));
        let session_mailer = mailer.clone();
        let session = SessionHandle::spawn(
            config.clone(),
            Arc::clone(&engaged),
            windows_adapters,
            Reporter {
                emit: Box::new(move |event| session_mailer.post(BgEvent::Session(event))),
                log: Box::new(append_log),
            },
        )
        .map_err(|err| format!("session worker failed to start: {err}"))?;

        let host = Self {
            mailer,
            inbox,
            session: Arc::new(session),
            detector_enabled: Arc::new(AtomicBool::new(config.autostart_with_vr_games)),
            custom_vr: Arc::new(Mutex::new(config.custom_vr_executables.clone())),
            stop_threads: Arc::new(AtomicBool::new(false)),
            tray: TrayController::new(hwnd),
            config_mtime,
        };
        host.spawn_detector(host.session.detection_link());
        if config.check_updates_automatically {
            host.spawn_update_watcher(engaged);
        }
        Ok((host, config))
    }

    pub fn session(&self) -> &Arc<SessionHandle> {
        &self.session
    }

    pub fn next_event(&self) -> Option<BgEvent> {
        self.inbox.try_recv().ok()
    }

    pub fn log(&self, line: &str) {
        append_log(line);
    }

    pub fn sync_tray(&mut self, active: bool, update: Option<&str>, strings: &Strings) {
        self.tray.sync(active, update, strings);
    }

    pub fn sample_telemetry(&self, wifi_scan_blocked: bool) -> TelemetrySnapshot {
        WinTelemetryAdapter.sample(wifi_scan_blocked)
    }

    pub fn share_config(&self, config: &AppConfig) {
        self.detector_enabled
            .store(config.autostart_with_vr_games, Ordering::SeqCst);
        if let Ok(mut custom) = self.custom_vr.lock() {
            *custom = config.custom_vr_executables.clone();
        }
        self.session.set_config(config.clone());
    }

    pub fn save_config(&mut self, config: &AppConfig) {
        match save_config(config) {
            Ok(()) => self.config_mtime = config_modified_at().or(self.config_mtime),
            Err(err) => append_log(&format!("save_config error: {err}")),
        }
        self.share_config(config);
    }

    pub fn reload_config_if_modified(&mut self) -> Option<AppConfig> {
        let modified = config_modified_at()?;
        if self.config_mtime == Some(modified) {
            return None;
        }
        let loaded = load_or_create_config().ok()?;
        self.config_mtime = Some(modified);
        self.share_config(&loaded);
        append_log("hot-reloaded config.toml");
        Some(loaded)
    }

    pub fn set_autostart(&self, enabled: bool) -> bool {
        match WinAutostartAdapter.set_enabled(enabled) {
            Ok(()) => true,
            Err(err) => {
                append_log(&format!("autostart toggle error: {err}"));
                false
            }
        }
    }

    pub fn check_updates(&self) {
        let mailer = self.mailer.clone();
        thread::spawn(move || {
            let result = check_github_update(APP_VERSION).map_err(|err| err.to_string());
            mailer.post(BgEvent::UpdateChecked(result));
        });
    }

    pub fn download_update(&self, manifest: UpdateManifest) {
        let mailer = self.mailer.clone();
        thread::spawn(move || {
            let mut last_percent = 0u8;
            let result = download_and_verify_installer(&manifest, |done, total| {
                if let Some(ratio) = done.saturating_mul(100).checked_div(total) {
                    let percent = ratio.min(100) as u8;
                    if percent >= last_percent.saturating_add(4) || percent == 100 {
                        last_percent = percent;
                        mailer.post(BgEvent::UpdateProgress {
                            version: manifest.version.clone(),
                            percent,
                        });
                    }
                }
            })
            .map_err(|err| err.to_string());
            mailer.post(BgEvent::UpdateReady(result));
        });
    }

    pub fn load_catalog(&self, generation: u64) {
        let mailer = self.mailer.clone();
        thread::spawn(move || {
            let adapter: WinCatalogAdapter = Default::default();
            let services = entries_or_log("services", adapter.services());
            let apps = entries_or_log("running apps", adapter.running_apps());
            mailer.post(BgEvent::CatalogLoaded {
                generation,
                catalog: Catalog::new(services, apps),
            });
        });
    }

    pub fn load_installed_apps(&self, generation: u64) {
        let mailer = self.mailer.clone();
        thread::spawn(move || {
            let adapter: WinCatalogAdapter = Default::default();
            let apps = entries_or_log("installed apps", adapter.installed_apps());
            mailer.post(BgEvent::InstalledLoaded { generation, apps });
        });
    }

    pub fn stop_threads(&self) {
        self.stop_threads.store(true, Ordering::SeqCst);
    }

    fn spawn_detector(&self, link: DetectionLink) {
        let enabled = Arc::clone(&self.detector_enabled);
        let custom = Arc::clone(&self.custom_vr);
        let stop = Arc::clone(&self.stop_threads);
        thread::spawn(move || {
            let detector = HybridVrDetector::default();
            while !stop.load(Ordering::SeqCst) {
                thread::sleep(POLL_INTERVAL);
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                if enabled.load(Ordering::SeqCst) {
                    let custom = custom.lock().map(|list| list.clone()).unwrap_or_default();
                    link.tick(detector.detect_active_session(&custom));
                }
            }
        });
    }

    fn spawn_update_watcher(&self, engaged: Arc<AtomicBool>) {
        let mailer = self.mailer.clone();
        let stop = Arc::clone(&self.stop_threads);
        thread::spawn(move || {
            let mut next_check = Instant::now() + FIRST_UPDATE_CHECK;
            while !stop.load(Ordering::SeqCst) {
                thread::sleep(POLL_INTERVAL);
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                if Instant::now() >= next_check && !engaged.load(Ordering::SeqCst) {
                    let result = check_github_update(APP_VERSION).map_err(|err| err.to_string());
                    mailer.post(BgEvent::UpdateChecked(result));
                    next_check = Instant::now() + UPDATE_CHECK_INTERVAL;
                }
            }
        });
    }
}

fn entries_or_log(what: &str, result: Result<Vec<CatalogEntry>, DomainError>) -> Vec<CatalogEntry> {
    result.unwrap_or_else(|err| {
        append_log(&format!("catalog {what} error: {err}"));
        Vec::new()
    })
}
