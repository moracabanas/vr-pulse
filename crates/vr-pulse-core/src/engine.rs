use crate::config::AppConfig;
use crate::error::DomainError;
use crate::ports::{
    ActiveSnapshot, ClockPort, DetectedVrSession, ProcessPort, ServicePort, StateStorePort,
    StoppedProcessRecord, TimerPort, WlanPort, WslPort,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriggerSource {
    Manual,
    AutoVr(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeactivateReason {
    Manual,
    AutoTimeout,
    AppExit,
    UpdateInstall,
    EmergencyRestore,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivationSummary {
    pub paused_count: usize,
    pub wifi_scan_blocked: bool,
    pub timer_half_ms: bool,
    pub wsl_shutdown: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeactivationSummary {
    pub restored_services: usize,
    pub relaunched_processes: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineStatus {
    Inactive,
    Active {
        trigger: TriggerSource,
        activated_epoch_ms: u64,
        paused_count: usize,
        wifi_scan_blocked: bool,
        timer_half_ms: bool,
    },
}

pub struct EnginePorts<'a> {
    pub services: &'a dyn ServicePort,
    pub processes: &'a dyn ProcessPort,
    pub wlan: &'a dyn WlanPort,
    pub timer: &'a dyn TimerPort,
    pub wsl: &'a dyn WslPort,
    pub store: &'a dyn StateStorePort,
    pub clock: &'a dyn ClockPort,
}

pub struct VrSessionEngine {
    status: EngineStatus,
    snapshot: Option<ActiveSnapshot>,
    vr_lost_since_ms: Option<u64>,
    suppressed_auto_until_idle: bool,
}

impl Default for VrSessionEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl VrSessionEngine {
    pub fn new() -> Self {
        Self {
            status: EngineStatus::Inactive,
            snapshot: None,
            vr_lost_since_ms: None,
            suppressed_auto_until_idle: false,
        }
    }

    pub fn status(&self) -> &EngineStatus {
        &self.status
    }

    pub fn is_active(&self) -> bool {
        matches!(self.status, EngineStatus::Active { .. })
    }

    pub fn recover_orphaned_snapshot(
        &mut self,
        ports: &EnginePorts<'_>,
    ) -> Result<Option<DeactivationSummary>, DomainError> {
        let orphaned = ports.store.load_snapshot()?;
        let Some(snapshot) = orphaned else {
            return Ok(None);
        };
        let summary = restore_from_snapshot(&snapshot, ports);
        ports.store.clear_snapshot()?;
        self.status = EngineStatus::Inactive;
        self.snapshot = None;
        Ok(Some(summary))
    }

    pub fn activate(
        &mut self,
        config: &AppConfig,
        trigger: TriggerSource,
        active_vr_exe: Option<&str>,
        ports: &EnginePorts<'_>,
    ) -> Result<ActivationSummary, DomainError> {
        if let EngineStatus::Active {
            paused_count,
            wifi_scan_blocked,
            timer_half_ms,
            ..
        } = &self.status
        {
            if trigger == TriggerSource::Manual {
                self.suppressed_auto_until_idle = false;
            }
            return Ok(ActivationSummary {
                paused_count: *paused_count,
                wifi_scan_blocked: *wifi_scan_blocked,
                timer_half_ms: *timer_half_ms,
                wsl_shutdown: self
                    .snapshot
                    .as_ref()
                    .is_some_and(|item| item.wsl_was_shutdown),
                warnings: Vec::new(),
            });
        }

        let now_ms = ports.clock.now_epoch_ms();
        let trigger_label = match &trigger {
            TriggerSource::Manual => "Manual".to_owned(),
            TriggerSource::AutoVr(source) => source.clone(),
        };

        let mut snapshot = ActiveSnapshot {
            activated_epoch_ms: now_ms,
            trigger_label,
            stopped_services: Vec::new(),
            stopped_processes: Vec::new(),
            boosted_executables: Vec::new(),
            wlan_snapshot: None,
            timer_half_ms_active: false,
            wsl_was_shutdown: false,
        };
        ports.store.save_snapshot(&snapshot)?;

        let mut warnings = Vec::new();

        for service in config.services.iter().filter(|item| item.enabled) {
            match ports.services.is_running(&service.name) {
                Ok(true) => match ports.services.stop(&service.name) {
                    Ok(()) => {
                        snapshot.stopped_services.push(service.name.clone());
                        let _ = ports.store.save_snapshot(&snapshot);
                    }
                    Err(err) => warnings.push(err.to_string()),
                },
                Ok(false) => {}
                Err(err) => warnings.push(err.to_string()),
            }
        }

        for proc_cfg in config.processes.iter().filter(|item| item.enabled) {
            match ports.processes.terminate_by_name(&proc_cfg.executable) {
                Ok(Some(full_path)) => {
                    snapshot.stopped_processes.push(StoppedProcessRecord {
                        executable: proc_cfg.executable.clone(),
                        full_path: Some(full_path),
                        relaunch_on_exit: proc_cfg.relaunch_on_exit,
                    });
                    let _ = ports.store.save_snapshot(&snapshot);
                }
                Ok(None) => {}
                Err(err) => warnings.push(err.to_string()),
            }
        }

        let mut wifi_scan_blocked = false;
        if config.wifi_disable_bg_scan || config.wifi_media_streaming_mode {
            match ports.wlan.apply_vr_low_latency(
                config.wifi_disable_bg_scan,
                config.wifi_media_streaming_mode,
            ) {
                Ok(wlan_snap) => {
                    wifi_scan_blocked =
                        config.wifi_disable_bg_scan && !wlan_snap.interfaces.is_empty();
                    snapshot.wlan_snapshot = Some(wlan_snap);
                    let _ = ports.store.save_snapshot(&snapshot);
                }
                Err(err) => warnings.push(err.to_string()),
            }
        }

        let mut timer_half_ms = false;
        if config.timer_half_ms_enabled {
            match ports.timer.enable_half_ms() {
                Ok(()) => {
                    timer_half_ms = true;
                    snapshot.timer_half_ms_active = true;
                    let _ = ports.store.save_snapshot(&snapshot);
                }
                Err(err) => warnings.push(err.to_string()),
            }
        }

        if config.boost_vr_priority {
            let mut targets = config.vr_priority_targets.clone();
            if let Some(vr_exe) = active_vr_exe
                && !targets.iter().any(|item| item.eq_ignore_ascii_case(vr_exe))
            {
                targets.push(vr_exe.to_owned());
            }
            for target in targets {
                match ports.processes.set_high_priority(&target) {
                    Ok(true) => {
                        snapshot.boosted_executables.push(target);
                        let _ = ports.store.save_snapshot(&snapshot);
                    }
                    Ok(false) => {}
                    Err(err) => warnings.push(err.to_string()),
                }
            }
        }

        let mut wsl_shutdown = false;
        if config.shutdown_wsl_on_vr {
            match ports.wsl.shutdown() {
                Ok(()) => {
                    wsl_shutdown = true;
                    snapshot.wsl_was_shutdown = true;
                    let _ = ports.store.save_snapshot(&snapshot);
                }
                Err(err) => warnings.push(err.to_string()),
            }
        }

        let paused_count = snapshot.stopped_services.len() + snapshot.stopped_processes.len();
        self.status = EngineStatus::Active {
            trigger,
            activated_epoch_ms: now_ms,
            paused_count,
            wifi_scan_blocked,
            timer_half_ms,
        };
        self.snapshot = Some(snapshot);
        self.vr_lost_since_ms = None;

        Ok(ActivationSummary {
            paused_count,
            wifi_scan_blocked,
            timer_half_ms,
            wsl_shutdown,
            warnings,
        })
    }

    pub fn deactivate(
        &mut self,
        reason: DeactivateReason,
        ports: &EnginePorts<'_>,
    ) -> Result<DeactivationSummary, DomainError> {
        let was_auto = matches!(
            self.status,
            EngineStatus::Active {
                trigger: TriggerSource::AutoVr(_),
                ..
            }
        );

        let summary = if let Some(snapshot) = self.snapshot.take() {
            restore_from_snapshot(&snapshot, ports)
        } else if reason == DeactivateReason::EmergencyRestore {
            let mut warnings = Vec::new();
            if let Err(err) = ports.wlan.force_restore_defaults() {
                warnings.push(err.to_string());
            }
            if let Err(err) = ports.timer.restore() {
                warnings.push(err.to_string());
            }
            DeactivationSummary {
                restored_services: 0,
                relaunched_processes: 0,
                warnings,
            }
        } else {
            DeactivationSummary {
                restored_services: 0,
                relaunched_processes: 0,
                warnings: Vec::new(),
            }
        };

        let _ = ports.store.clear_snapshot();
        self.status = EngineStatus::Inactive;
        self.vr_lost_since_ms = None;

        if reason == DeactivateReason::Manual && was_auto {
            self.suppressed_auto_until_idle = true;
        }

        Ok(summary)
    }

    pub fn on_vr_detection_tick(
        &mut self,
        config: &AppConfig,
        detected: Option<DetectedVrSession>,
        ports: &EnginePorts<'_>,
    ) -> Result<bool, DomainError> {
        if !config.autostart_with_vr_games {
            self.vr_lost_since_ms = None;
            self.suppressed_auto_until_idle = false;
            return Ok(false);
        }

        match detected {
            Some(session) => {
                self.vr_lost_since_ms = None;
                if self.is_active() || self.suppressed_auto_until_idle {
                    return Ok(false);
                }
                self.activate(
                    config,
                    TriggerSource::AutoVr(session.source_name),
                    session.executable_name.as_deref(),
                    ports,
                )?;
                Ok(true)
            }
            None => {
                self.suppressed_auto_until_idle = false;
                let is_auto_active = matches!(
                    self.status,
                    EngineStatus::Active {
                        trigger: TriggerSource::AutoVr(_),
                        ..
                    }
                );
                if !is_auto_active {
                    self.vr_lost_since_ms = None;
                    return Ok(false);
                }
                let now_ms = ports.clock.now_epoch_ms();
                let hysteresis_ms = config.hysteresis_seconds.saturating_mul(1000);
                match self.vr_lost_since_ms {
                    None => {
                        self.vr_lost_since_ms = Some(now_ms);
                        Ok(false)
                    }
                    Some(started_ms) => {
                        if now_ms.saturating_sub(started_ms) >= hysteresis_ms {
                            self.deactivate(DeactivateReason::AutoTimeout, ports)?;
                            Ok(true)
                        } else {
                            Ok(false)
                        }
                    }
                }
            }
        }
    }
}

fn restore_from_snapshot(
    snapshot: &ActiveSnapshot,
    ports: &EnginePorts<'_>,
) -> DeactivationSummary {
    let mut restored_services = 0usize;
    let mut relaunched_processes = 0usize;
    let mut warnings = Vec::new();

    if snapshot.timer_half_ms_active
        && let Err(err) = ports.timer.restore()
    {
        warnings.push(err.to_string());
    }

    if let Some(wlan_snap) = &snapshot.wlan_snapshot
        && let Err(err) = ports.wlan.restore(wlan_snap)
    {
        warnings.push(err.to_string());
    }

    for exe in &snapshot.boosted_executables {
        if let Err(err) = ports.processes.restore_normal_priority(exe) {
            warnings.push(err.to_string());
        }
    }

    for service_name in snapshot.stopped_services.iter().rev() {
        match ports.services.start(service_name) {
            Ok(()) => restored_services += 1,
            Err(err) => warnings.push(err.to_string()),
        }
    }

    for proc_rec in &snapshot.stopped_processes {
        if proc_rec.relaunch_on_exit
            && let Some(path) = &proc_rec.full_path
        {
            match ports.processes.relaunch_minimized(path) {
                Ok(()) => relaunched_processes += 1,
                Err(err) => warnings.push(err.to_string()),
            }
        }
    }

    DeactivationSummary {
        restored_services,
        relaunched_processes,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{WlanInterfaceSnapshot, WlanSnapshot};
    use std::collections::HashSet;
    use std::sync::Mutex;

    struct FakeServices {
        running: Mutex<HashSet<String>>,
    }

    impl FakeServices {
        fn with_running(items: &[&str]) -> Self {
            Self {
                running: Mutex::new(items.iter().map(|s| (*s).to_owned()).collect()),
            }
        }

        fn contains(&self, name: &str) -> bool {
            self.running.lock().unwrap().contains(name)
        }
    }

    impl ServicePort for FakeServices {
        fn is_running(&self, service_name: &str) -> Result<bool, DomainError> {
            Ok(self.running.lock().unwrap().contains(service_name))
        }

        fn stop(&self, service_name: &str) -> Result<(), DomainError> {
            self.running.lock().unwrap().remove(service_name);
            Ok(())
        }

        fn start(&self, service_name: &str) -> Result<(), DomainError> {
            self.running.lock().unwrap().insert(service_name.to_owned());
            Ok(())
        }
    }

    struct FakeProcesses {
        terminated: Mutex<Vec<String>>,
        relaunched: Mutex<Vec<String>>,
        boosted: Mutex<HashSet<String>>,
    }

    impl Default for FakeProcesses {
        fn default() -> Self {
            Self {
                terminated: Mutex::new(Vec::new()),
                relaunched: Mutex::new(Vec::new()),
                boosted: Mutex::new(HashSet::new()),
            }
        }
    }

    impl ProcessPort for FakeProcesses {
        fn terminate_by_name(&self, executable: &str) -> Result<Option<String>, DomainError> {
            if executable.eq_ignore_ascii_case("qbittorrent.exe") {
                self.terminated.lock().unwrap().push(executable.to_owned());
                return Ok(Some(
                    "C:\\Program Files\\qBittorrent\\qbittorrent.exe".to_owned(),
                ));
            }
            Ok(None)
        }

        fn relaunch_minimized(&self, full_path: &str) -> Result<(), DomainError> {
            self.relaunched.lock().unwrap().push(full_path.to_owned());
            Ok(())
        }

        fn set_high_priority(&self, executable: &str) -> Result<bool, DomainError> {
            self.boosted.lock().unwrap().insert(executable.to_owned());
            Ok(true)
        }

        fn restore_normal_priority(&self, executable: &str) -> Result<(), DomainError> {
            self.boosted.lock().unwrap().remove(executable);
            Ok(())
        }
    }

    struct FakeWlan {
        bg_scan_enabled: Mutex<bool>,
    }

    impl Default for FakeWlan {
        fn default() -> Self {
            Self {
                bg_scan_enabled: Mutex::new(true),
            }
        }
    }

    impl WlanPort for FakeWlan {
        fn apply_vr_low_latency(
            &self,
            disable_bg_scan: bool,
            _media_streaming: bool,
        ) -> Result<WlanSnapshot, DomainError> {
            let mut lock = self.bg_scan_enabled.lock().unwrap();
            let prev = *lock;
            if disable_bg_scan {
                *lock = false;
            }
            Ok(WlanSnapshot {
                interfaces: vec![WlanInterfaceSnapshot {
                    interface_guid: "{TEST-GUID}".to_owned(),
                    previous_bg_scan: Some(prev),
                    previous_media_streaming: Some(false),
                }],
            })
        }

        fn restore(&self, snapshot: &WlanSnapshot) -> Result<(), DomainError> {
            if let Some(first) = snapshot.interfaces.first()
                && let Some(prev) = first.previous_bg_scan
            {
                *self.bg_scan_enabled.lock().unwrap() = prev;
            }
            Ok(())
        }

        fn force_restore_defaults(&self) -> Result<(), DomainError> {
            *self.bg_scan_enabled.lock().unwrap() = true;
            Ok(())
        }
    }

    struct FakeTimer {
        active: Mutex<bool>,
    }

    impl Default for FakeTimer {
        fn default() -> Self {
            Self {
                active: Mutex::new(false),
            }
        }
    }

    impl TimerPort for FakeTimer {
        fn enable_half_ms(&self) -> Result<(), DomainError> {
            *self.active.lock().unwrap() = true;
            Ok(())
        }

        fn restore(&self) -> Result<(), DomainError> {
            *self.active.lock().unwrap() = false;
            Ok(())
        }
    }

    struct FakeWsl {
        calls: Mutex<u32>,
    }

    impl Default for FakeWsl {
        fn default() -> Self {
            Self {
                calls: Mutex::new(0),
            }
        }
    }

    impl WslPort for FakeWsl {
        fn shutdown(&self) -> Result<(), DomainError> {
            *self.calls.lock().unwrap() += 1;
            Ok(())
        }
    }

    struct FakeStore {
        saved: Mutex<Option<ActiveSnapshot>>,
    }

    impl Default for FakeStore {
        fn default() -> Self {
            Self {
                saved: Mutex::new(None),
            }
        }
    }

    impl StateStorePort for FakeStore {
        fn save_snapshot(&self, snapshot: &ActiveSnapshot) -> Result<(), DomainError> {
            *self.saved.lock().unwrap() = Some(snapshot.clone());
            Ok(())
        }

        fn load_snapshot(&self) -> Result<Option<ActiveSnapshot>, DomainError> {
            Ok(self.saved.lock().unwrap().clone())
        }

        fn clear_snapshot(&self) -> Result<(), DomainError> {
            *self.saved.lock().unwrap() = None;
            Ok(())
        }
    }

    struct FakeClock {
        now: Mutex<u64>,
    }

    impl FakeClock {
        fn new(initial: u64) -> Self {
            Self {
                now: Mutex::new(initial),
            }
        }

        fn advance(&self, delta_ms: u64) {
            *self.now.lock().unwrap() += delta_ms;
        }
    }

    impl ClockPort for FakeClock {
        fn now_epoch_ms(&self) -> u64 {
            *self.now.lock().unwrap()
        }
    }

    #[test]
    fn manual_activate_and_deactivate_restores_all_resources() {
        let services = FakeServices::with_running(&["Parsec", "ApolloService", "WSearch"]);
        let processes = FakeProcesses::default();
        let wlan = FakeWlan::default();
        let timer = FakeTimer::default();
        let wsl = FakeWsl::default();
        let store = FakeStore::default();
        let clock = FakeClock::new(10_000);
        let ports = EnginePorts {
            services: &services,
            processes: &processes,
            wlan: &wlan,
            timer: &timer,
            wsl: &wsl,
            store: &store,
            clock: &clock,
        };

        let cfg = AppConfig {
            shutdown_wsl_on_vr: true,
            ..AppConfig::default()
        };
        let mut engine = VrSessionEngine::new();

        let act = engine
            .activate(&cfg, TriggerSource::Manual, None, &ports)
            .unwrap();
        assert_eq!(act.paused_count, 4);
        assert!(act.wifi_scan_blocked);
        assert!(act.timer_half_ms);
        assert!(act.wsl_shutdown);
        assert!(!services.contains("Parsec"));
        assert!(!*wlan.bg_scan_enabled.lock().unwrap());
        assert!(*timer.active.lock().unwrap());
        assert!(store.load_snapshot().unwrap().is_some());

        let deact = engine.deactivate(DeactivateReason::Manual, &ports).unwrap();
        assert_eq!(deact.restored_services, 3);
        assert_eq!(deact.relaunched_processes, 1);
        assert!(services.contains("Parsec"));
        assert!(*wlan.bg_scan_enabled.lock().unwrap());
        assert!(!*timer.active.lock().unwrap());
        assert!(store.load_snapshot().unwrap().is_none());
    }

    #[test]
    fn auto_vr_hysteresis_and_manual_override_behave_cleanly() {
        let services = FakeServices::with_running(&["Parsec"]);
        let processes = FakeProcesses::default();
        let wlan = FakeWlan::default();
        let timer = FakeTimer::default();
        let wsl = FakeWsl::default();
        let store = FakeStore::default();
        let clock = FakeClock::new(1_000);
        let ports = EnginePorts {
            services: &services,
            processes: &processes,
            wlan: &wlan,
            timer: &timer,
            wsl: &wsl,
            store: &store,
            clock: &clock,
        };

        let cfg = AppConfig::default();
        let mut engine = VrSessionEngine::new();

        let detected = DetectedVrSession {
            source_name: "SteamVR".to_owned(),
            executable_name: Some("hlvr.exe".to_owned()),
        };
        assert!(
            engine
                .on_vr_detection_tick(&cfg, Some(detected.clone()), &ports)
                .unwrap()
        );
        assert!(engine.is_active());

        assert!(!engine.on_vr_detection_tick(&cfg, None, &ports).unwrap());
        clock.advance(10_000);
        assert!(!engine.on_vr_detection_tick(&cfg, None, &ports).unwrap());
        assert!(engine.is_active());

        clock.advance(5_000);
        assert!(engine.on_vr_detection_tick(&cfg, None, &ports).unwrap());
        assert!(!engine.is_active());

        assert!(
            engine
                .on_vr_detection_tick(&cfg, Some(detected.clone()), &ports)
                .unwrap()
        );
        engine.deactivate(DeactivateReason::Manual, &ports).unwrap();
        assert!(
            !engine
                .on_vr_detection_tick(&cfg, Some(detected.clone()), &ports)
                .unwrap()
        );
        assert!(!engine.is_active());

        assert!(!engine.on_vr_detection_tick(&cfg, None, &ports).unwrap());
        assert!(
            engine
                .on_vr_detection_tick(&cfg, Some(detected), &ports)
                .unwrap()
        );
        assert!(engine.is_active());
    }

    #[test]
    fn orphaned_snapshot_recovers_on_boot() {
        let services = FakeServices::with_running(&[]);
        let processes = FakeProcesses::default();
        let wlan = FakeWlan {
            bg_scan_enabled: Mutex::new(false),
        };
        let timer = FakeTimer {
            active: Mutex::new(true),
        };
        let wsl = FakeWsl::default();
        let store = FakeStore::default();
        let clock = FakeClock::new(50_000);

        store
            .save_snapshot(&ActiveSnapshot {
                activated_epoch_ms: 10_000,
                trigger_label: "CrashTest".to_owned(),
                stopped_services: vec!["Parsec".to_owned(), "WSearch".to_owned()],
                stopped_processes: Vec::new(),
                boosted_executables: Vec::new(),
                wlan_snapshot: Some(WlanSnapshot {
                    interfaces: vec![WlanInterfaceSnapshot {
                        interface_guid: "{TEST-GUID}".to_owned(),
                        previous_bg_scan: Some(true),
                        previous_media_streaming: Some(false),
                    }],
                }),
                timer_half_ms_active: true,
                wsl_was_shutdown: false,
            })
            .unwrap();

        let ports = EnginePorts {
            services: &services,
            processes: &processes,
            wlan: &wlan,
            timer: &timer,
            wsl: &wsl,
            store: &store,
            clock: &clock,
        };

        let mut engine = VrSessionEngine::new();
        let recovered = engine.recover_orphaned_snapshot(&ports).unwrap().unwrap();
        assert_eq!(recovered.restored_services, 2);
        assert!(services.contains("Parsec"));
        assert!(services.contains("WSearch"));
        assert!(*wlan.bg_scan_enabled.lock().unwrap());
        assert!(!*timer.active.lock().unwrap());
        assert!(store.load_snapshot().unwrap().is_none());
    }
}
