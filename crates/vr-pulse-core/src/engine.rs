use crate::catalog::{TargetRef, is_protected};
use crate::config::AppConfig;
use crate::error::DomainError;
use crate::ports::{
    ActiveSnapshot, ClockPort, DetectedVrSession, ProcessPort, ServicePort, StateStorePort,
    StoppedProcessRecord, TimerPort, WlanPort, WslPort,
};
use crate::progress::{SessionObserver, SessionStep, StepTracker};
use std::ops::ControlFlow;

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
    pub cancelled: bool,
    pub failed: Vec<TargetRef>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeactivationSummary {
    pub restored_services: usize,
    pub relaunched_processes: usize,
    pub failed: Vec<TargetRef>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TickOutcome {
    Unchanged,
    Activated(ActivationSummary),
    Deactivated(DeactivationSummary),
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
        failed: Vec<TargetRef>,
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
    pub observer: &'a dyn SessionObserver,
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
            failed,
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
                cancelled: false,
                failed: failed.clone(),
                warnings: Vec::new(),
            });
        }

        let trigger_label = match &trigger {
            TriggerSource::Manual => "Manual".to_owned(),
            TriggerSource::AutoVr(source) => source.clone(),
        };
        let mut run = ActivationRun {
            config,
            ports,
            steps: StepTracker::new(ports.observer, activation_step_count(config)),
            snapshot: ActiveSnapshot {
                activated_epoch_ms: ports.clock.now_epoch_ms(),
                trigger_label,
                stopped_services: Vec::new(),
                stopped_processes: Vec::new(),
                boosted_executables: Vec::new(),
                wlan_snapshot: None,
                timer_half_ms_active: false,
                wsl_was_shutdown: false,
            },
            wifi_scan_blocked: false,
            unconfirmed_stops: 0,
            failed: Vec::new(),
            warnings: Vec::new(),
        };
        ports.store.save_snapshot(&run.snapshot)?;

        if run.execute(active_vr_exe).is_break() {
            let restored = restore_from_snapshot(&run.snapshot, ports);
            let _ = ports.store.clear_snapshot();
            self.vr_lost_since_ms = None;
            self.suppressed_auto_until_idle = true;
            run.warnings.extend(restored.warnings);
            return Ok(ActivationSummary {
                paused_count: 0,
                wifi_scan_blocked: false,
                timer_half_ms: false,
                wsl_shutdown: run.snapshot.wsl_was_shutdown,
                cancelled: true,
                failed: restored.failed,
                warnings: run.warnings,
            });
        }

        let snapshot = run.snapshot;
        let summary = ActivationSummary {
            paused_count: snapshot.stopped_services.len() + snapshot.stopped_processes.len()
                - run.unconfirmed_stops,
            wifi_scan_blocked: run.wifi_scan_blocked,
            timer_half_ms: snapshot.timer_half_ms_active,
            wsl_shutdown: snapshot.wsl_was_shutdown,
            cancelled: false,
            failed: run.failed,
            warnings: run.warnings,
        };
        self.status = EngineStatus::Active {
            trigger,
            activated_epoch_ms: snapshot.activated_epoch_ms,
            paused_count: summary.paused_count,
            wifi_scan_blocked: summary.wifi_scan_blocked,
            timer_half_ms: summary.timer_half_ms,
            failed: summary.failed.clone(),
        };
        self.snapshot = Some(snapshot);
        self.vr_lost_since_ms = None;
        Ok(summary)
    }

    pub fn deactivate(
        &mut self,
        reason: DeactivateReason,
        ports: &EnginePorts<'_>,
    ) -> Result<DeactivationSummary, DomainError> {
        let was_active = self.is_active();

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
                failed: Vec::new(),
                warnings,
            }
        } else {
            DeactivationSummary {
                restored_services: 0,
                relaunched_processes: 0,
                failed: Vec::new(),
                warnings: Vec::new(),
            }
        };

        let _ = ports.store.clear_snapshot();
        self.status = EngineStatus::Inactive;
        self.vr_lost_since_ms = None;

        if reason == DeactivateReason::Manual && was_active {
            self.suppressed_auto_until_idle = true;
        }

        Ok(summary)
    }

    pub fn on_vr_detection_tick(
        &mut self,
        config: &AppConfig,
        detected: Option<DetectedVrSession>,
        ports: &EnginePorts<'_>,
    ) -> Result<TickOutcome, DomainError> {
        if !config.autostart_with_vr_games {
            self.vr_lost_since_ms = None;
            self.suppressed_auto_until_idle = false;
            return Ok(TickOutcome::Unchanged);
        }

        match detected {
            Some(session) => {
                self.vr_lost_since_ms = None;
                if self.is_active() || self.suppressed_auto_until_idle {
                    return Ok(TickOutcome::Unchanged);
                }
                self.activate(
                    config,
                    TriggerSource::AutoVr(session.source_name),
                    session.executable_name.as_deref(),
                    ports,
                )
                .map(TickOutcome::Activated)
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
                    return Ok(TickOutcome::Unchanged);
                }
                let now_ms = ports.clock.now_epoch_ms();
                let hysteresis_ms = config.hysteresis_seconds.saturating_mul(1000);
                match self.vr_lost_since_ms {
                    None => {
                        self.vr_lost_since_ms = Some(now_ms);
                        Ok(TickOutcome::Unchanged)
                    }
                    Some(started_ms) => {
                        if now_ms.saturating_sub(started_ms) >= hysteresis_ms {
                            self.deactivate(DeactivateReason::AutoTimeout, ports)
                                .map(TickOutcome::Deactivated)
                        } else {
                            Ok(TickOutcome::Unchanged)
                        }
                    }
                }
            }
        }
    }
}

fn activation_step_count(config: &AppConfig) -> usize {
    let targets = config.targets().iter().filter(|item| item.enabled).count();
    let toggles = [
        config.wifi_disable_bg_scan || config.wifi_media_streaming_mode,
        config.timer_half_ms_enabled,
        config.boost_vr_priority,
        config.shutdown_wsl_on_vr,
    ];
    targets + toggles.iter().filter(|enabled| **enabled).count()
}

struct ActivationRun<'a> {
    config: &'a AppConfig,
    ports: &'a EnginePorts<'a>,
    steps: StepTracker<'a>,
    snapshot: ActiveSnapshot,
    wifi_scan_blocked: bool,
    unconfirmed_stops: usize,
    failed: Vec<TargetRef>,
    warnings: Vec<String>,
}

impl ActivationRun<'_> {
    fn execute(&mut self, active_vr_exe: Option<&str>) -> ControlFlow<()> {
        for service in self.config.services.iter().filter(|item| item.enabled) {
            let target = TargetRef::service(service.name.clone());
            self.begin(SessionStep::Pause(target.clone()))?;
            self.pause_service(target);
        }
        for process in self.config.processes.iter().filter(|item| item.enabled) {
            let target = TargetRef::app(process.executable.clone());
            self.begin(SessionStep::Pause(target.clone()))?;
            self.close_app(target, process.relaunch_on_exit);
        }
        if self.config.wifi_disable_bg_scan || self.config.wifi_media_streaming_mode {
            self.begin(SessionStep::TuneWifi)?;
            self.tune_wifi();
        }
        if self.config.timer_half_ms_enabled {
            self.begin(SessionStep::SetTimer)?;
            match self.ports.timer.enable_half_ms() {
                Ok(()) => {
                    self.snapshot.timer_half_ms_active = true;
                    self.journal();
                }
                Err(err) => self.warnings.push(err.to_string()),
            }
        }
        if self.config.boost_vr_priority {
            self.begin(SessionStep::RaisePriority)?;
            self.raise_priority(active_vr_exe);
        }
        if self.config.shutdown_wsl_on_vr {
            self.begin(SessionStep::ShutdownWsl)?;
            match self.ports.wsl.shutdown() {
                Ok(()) => {
                    self.snapshot.wsl_was_shutdown = true;
                    self.journal();
                }
                Err(err) => self.warnings.push(err.to_string()),
            }
        }
        if self.steps.cancel_requested() {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    }

    fn begin(&mut self, step: SessionStep) -> ControlFlow<()> {
        if self.steps.cancel_requested() {
            return ControlFlow::Break(());
        }
        self.steps.begin(step);
        ControlFlow::Continue(())
    }

    fn journal(&self) {
        let _ = self.ports.store.save_snapshot(&self.snapshot);
    }

    fn reject_protected(&mut self, target: &TargetRef) -> bool {
        let protected = is_protected(target);
        if protected {
            self.warnings
                .push(format!("{} is protected and was not paused", target.id));
            self.failed.push(target.clone());
        }
        protected
    }

    fn pause_service(&mut self, target: TargetRef) {
        match self.ports.services.is_running(&target.id) {
            Ok(true) => {}
            Ok(false) => return,
            Err(err) => {
                self.warnings.push(err.to_string());
                self.failed.push(target);
                return;
            }
        }
        if self.reject_protected(&target) {
            return;
        }
        self.snapshot.stopped_services.push(target.id.clone());
        self.journal();
        if let Err(err) = self.ports.services.stop(&target.id) {
            self.warnings.push(err.to_string());
            self.unconfirmed_stops += 1;
            self.failed.push(target);
        }
    }

    fn close_app(&mut self, target: TargetRef, relaunch_on_exit: bool) {
        if self.reject_protected(&target) {
            return;
        }
        let launch_target = match self.ports.processes.running_launch_target(&target.id) {
            Ok(Some(launch_target)) => launch_target,
            Ok(None) => return,
            Err(err) => {
                self.warnings.push(err.to_string());
                self.failed.push(target);
                return;
            }
        };
        self.snapshot.stopped_processes.push(StoppedProcessRecord {
            executable: target.id.clone(),
            full_path: Some(launch_target),
            relaunch_on_exit,
        });
        self.journal();
        if let Err(err) = self.ports.processes.terminate_by_name(&target.id) {
            self.warnings.push(err.to_string());
            self.unconfirmed_stops += 1;
            self.failed.push(target);
        }
    }

    fn tune_wifi(&mut self) {
        match self.ports.wlan.apply_vr_low_latency(
            self.config.wifi_disable_bg_scan,
            self.config.wifi_media_streaming_mode,
        ) {
            Ok(wlan_snapshot) => {
                self.wifi_scan_blocked =
                    self.config.wifi_disable_bg_scan && !wlan_snapshot.interfaces.is_empty();
                self.snapshot.wlan_snapshot = Some(wlan_snapshot);
                self.journal();
            }
            Err(err) => self.warnings.push(err.to_string()),
        }
    }

    fn raise_priority(&mut self, active_vr_exe: Option<&str>) {
        let mut targets = self.config.vr_priority_targets.clone();
        if let Some(vr_exe) = active_vr_exe
            && !targets.iter().any(|item| item.eq_ignore_ascii_case(vr_exe))
        {
            targets.push(vr_exe.to_owned());
        }
        for target in targets {
            match self.ports.processes.set_high_priority(&target) {
                Ok(true) => {
                    self.snapshot.boosted_executables.push(target);
                    self.journal();
                }
                Ok(false) => {}
                Err(err) => self.warnings.push(err.to_string()),
            }
        }
    }
}

fn restore_from_snapshot(
    snapshot: &ActiveSnapshot,
    ports: &EnginePorts<'_>,
) -> DeactivationSummary {
    let mut summary = DeactivationSummary {
        restored_services: 0,
        relaunched_processes: 0,
        failed: Vec::new(),
        warnings: Vec::new(),
    };
    let relaunches: Vec<(&str, &str)> = snapshot
        .stopped_processes
        .iter()
        .filter(|item| item.relaunch_on_exit)
        .filter_map(|item| {
            item.full_path
                .as_deref()
                .filter(|path| !path.is_empty())
                .map(|path| (item.executable.as_str(), path))
        })
        .collect();
    let total = usize::from(snapshot.timer_half_ms_active)
        + usize::from(snapshot.wlan_snapshot.is_some())
        + usize::from(!snapshot.boosted_executables.is_empty())
        + snapshot.stopped_services.len()
        + relaunches.len();
    let mut steps = StepTracker::new(ports.observer, total);

    if snapshot.timer_half_ms_active {
        steps.begin(SessionStep::RestoreTimer);
        if let Err(err) = ports.timer.restore() {
            summary.warnings.push(err.to_string());
        }
    }

    if let Some(wlan_snapshot) = &snapshot.wlan_snapshot {
        steps.begin(SessionStep::RestoreWifi);
        if let Err(err) = ports.wlan.restore(wlan_snapshot) {
            summary.warnings.push(err.to_string());
        }
    }

    if !snapshot.boosted_executables.is_empty() {
        steps.begin(SessionStep::RestorePriority);
        for exe in &snapshot.boosted_executables {
            if let Err(err) = ports.processes.restore_normal_priority(exe) {
                summary.warnings.push(err.to_string());
            }
        }
    }

    for service_name in snapshot.stopped_services.iter().rev() {
        let target = TargetRef::service(service_name.clone());
        steps.begin(SessionStep::Resume(target.clone()));
        let outcome = match ports.services.is_running(service_name) {
            Ok(true) => Ok(()),
            _ => ports.services.start(service_name),
        };
        match outcome {
            Ok(()) => summary.restored_services += 1,
            Err(err) => {
                summary.warnings.push(err.to_string());
                summary.failed.push(target);
            }
        }
    }

    for (executable, path) in relaunches {
        let target = TargetRef::app(executable);
        steps.begin(SessionStep::Resume(target.clone()));
        if let Ok(Some(_)) = ports.processes.running_launch_target(executable) {
            continue;
        }
        match ports.processes.relaunch_minimized(path) {
            Ok(()) => summary.relaunched_processes += 1,
            Err(err) => {
                summary.warnings.push(err.to_string());
                summary.failed.push(target);
            }
        }
    }

    summary
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{WlanInterfaceSnapshot, WlanSnapshot};
    use crate::progress::{SilentObserver, StepProgress};
    use std::collections::HashSet;
    use std::sync::Mutex;

    fn tick(
        engine: &mut VrSessionEngine,
        cfg: &AppConfig,
        detected: Option<DetectedVrSession>,
        ports: &EnginePorts<'_>,
    ) -> bool {
        engine.on_vr_detection_tick(cfg, detected, ports).unwrap() != TickOutcome::Unchanged
    }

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
        fn running_launch_target(&self, executable: &str) -> Result<Option<String>, DomainError> {
            let closed = self.terminated.lock().unwrap().len();
            let reopened = self.relaunched.lock().unwrap().len();
            Ok(
                (executable.eq_ignore_ascii_case("qbittorrent.exe") && closed == reopened)
                    .then(|| "C:\\Program Files\\qBittorrent\\qbittorrent.exe".to_owned()),
            )
        }

        fn terminate_by_name(&self, executable: &str) -> Result<(), DomainError> {
            self.terminated.lock().unwrap().push(executable.to_owned());
            Ok(())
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
            observer: &SilentObserver,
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
            observer: &SilentObserver,
        };

        let cfg = AppConfig::default();
        let mut engine = VrSessionEngine::new();

        let detected = DetectedVrSession {
            source_name: "SteamVR".to_owned(),
            executable_name: Some("hlvr.exe".to_owned()),
        };
        assert!(tick(&mut engine, &cfg, Some(detected.clone()), &ports));
        assert!(engine.is_active());

        assert!(!tick(&mut engine, &cfg, None, &ports));
        clock.advance(10_000);
        assert!(!tick(&mut engine, &cfg, None, &ports));
        assert!(engine.is_active());

        clock.advance(5_000);
        assert!(tick(&mut engine, &cfg, None, &ports));
        assert!(!engine.is_active());

        assert!(tick(&mut engine, &cfg, Some(detected.clone()), &ports));
        engine.deactivate(DeactivateReason::Manual, &ports).unwrap();
        assert!(!tick(&mut engine, &cfg, Some(detected.clone()), &ports));
        assert!(!engine.is_active());

        assert!(!tick(&mut engine, &cfg, None, &ports));
        assert!(tick(&mut engine, &cfg, Some(detected), &ports));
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
            observer: &SilentObserver,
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

    struct RecordingObserver {
        steps: Mutex<Vec<StepProgress>>,
        cancel_after: Option<usize>,
    }

    impl RecordingObserver {
        fn new(cancel_after: Option<usize>) -> Self {
            Self {
                steps: Mutex::new(Vec::new()),
                cancel_after,
            }
        }

        fn take(&self) -> Vec<StepProgress> {
            std::mem::take(&mut *self.steps.lock().unwrap())
        }
    }

    impl SessionObserver for RecordingObserver {
        fn on_step(&self, progress: &StepProgress) {
            self.steps.lock().unwrap().push(progress.clone());
        }

        fn cancel_requested(&self) -> bool {
            self.cancel_after
                .is_some_and(|limit| self.steps.lock().unwrap().len() >= limit)
        }
    }

    struct StubbornServices {
        stop_fails: &'static str,
        start_fails: &'static str,
        journal: FakeStore,
        journaled_before_stop: Mutex<Vec<bool>>,
        stopped: Mutex<HashSet<String>>,
    }

    impl StubbornServices {
        fn new(stop_fails: &'static str, start_fails: &'static str) -> Self {
            Self {
                stop_fails,
                start_fails,
                journal: FakeStore::default(),
                journaled_before_stop: Mutex::new(Vec::new()),
                stopped: Mutex::new(HashSet::new()),
            }
        }

        fn denied(name: &str) -> DomainError {
            DomainError::Service {
                service: name.to_owned(),
                detail: "access denied".to_owned(),
            }
        }
    }

    impl ServicePort for StubbornServices {
        fn is_running(&self, service_name: &str) -> Result<bool, DomainError> {
            Ok(!self.stopped.lock().unwrap().contains(service_name))
        }

        fn stop(&self, service_name: &str) -> Result<(), DomainError> {
            let saved = self.journal.load_snapshot()?.unwrap();
            self.journaled_before_stop
                .lock()
                .unwrap()
                .push(saved.stopped_services.iter().any(|s| s == service_name));
            if service_name == self.stop_fails {
                return Err(Self::denied(service_name));
            }
            self.stopped.lock().unwrap().insert(service_name.to_owned());
            Ok(())
        }

        fn start(&self, service_name: &str) -> Result<(), DomainError> {
            if service_name == self.start_fails {
                return Err(Self::denied(service_name));
            }
            self.stopped.lock().unwrap().remove(service_name);
            Ok(())
        }
    }

    struct SlowApp {
        store: FakeStore,
        running: Mutex<bool>,
        journaled_before_close: Mutex<bool>,
        relaunched: Mutex<Vec<String>>,
    }

    impl ProcessPort for SlowApp {
        fn running_launch_target(&self, executable: &str) -> Result<Option<String>, DomainError> {
            let running = executable == "qbittorrent.exe" && *self.running.lock().unwrap();
            Ok(running.then(|| "C:\\qb.exe".to_owned()))
        }

        fn terminate_by_name(&self, executable: &str) -> Result<(), DomainError> {
            let saved = self.store.load_snapshot()?.unwrap();
            *self.journaled_before_close.lock().unwrap() = saved
                .stopped_processes
                .iter()
                .any(|item| item.executable == executable);
            Err(DomainError::Process {
                process: executable.to_owned(),
                detail: "still running".to_owned(),
            })
        }

        fn relaunch_minimized(&self, full_path: &str) -> Result<(), DomainError> {
            self.relaunched.lock().unwrap().push(full_path.to_owned());
            Ok(())
        }

        fn set_high_priority(&self, _executable: &str) -> Result<bool, DomainError> {
            Ok(false)
        }

        fn restore_normal_priority(&self, _executable: &str) -> Result<(), DomainError> {
            Ok(())
        }
    }

    #[test]
    fn an_app_that_closes_late_is_reopened_and_one_that_survives_is_left_alone() {
        for (dies_late, expected) in [(true, vec!["C:\\qb.exe".to_owned()]), (false, Vec::new())] {
            let rig = Rig::default();
            let apps = SlowApp {
                store: FakeStore::default(),
                running: Mutex::new(true),
                journaled_before_close: Mutex::new(false),
                relaunched: Mutex::new(Vec::new()),
            };
            let services = FakeServices::with_running(&[]);
            let clock = FakeClock::new(1);
            let ports = EnginePorts {
                processes: &apps,
                ..rig.ports(&services, &apps.store, &clock, &SilentObserver)
            };
            let mut engine = VrSessionEngine::new();

            let up = engine
                .activate(&AppConfig::default(), TriggerSource::Manual, None, &ports)
                .unwrap();
            assert_eq!(up.failed, [TargetRef::app("qbittorrent.exe")]);
            assert_eq!(up.paused_count, 0);
            assert!(*apps.journaled_before_close.lock().unwrap());

            *apps.running.lock().unwrap() = !dies_late;
            let down = engine.deactivate(DeactivateReason::Manual, &ports).unwrap();
            assert!(down.failed.is_empty());
            assert_eq!(*apps.relaunched.lock().unwrap(), expected);
        }
    }

    #[derive(Default)]
    struct Rig {
        processes: FakeProcesses,
        wlan: FakeWlan,
        timer: FakeTimer,
        wsl: FakeWsl,
        store: FakeStore,
    }

    impl Rig {
        fn ports<'a>(
            &'a self,
            services: &'a dyn ServicePort,
            store: &'a dyn StateStorePort,
            clock: &'a FakeClock,
            observer: &'a dyn SessionObserver,
        ) -> EnginePorts<'a> {
            EnginePorts {
                services,
                processes: &self.processes,
                wlan: &self.wlan,
                timer: &self.timer,
                wsl: &self.wsl,
                store,
                clock,
                observer,
            }
        }
    }

    #[test]
    fn progress_counts_every_step_and_ends_full_both_ways() {
        let rig = Rig::default();
        let services = FakeServices::with_running(&["Parsec", "WSearch"]);
        let clock = FakeClock::new(1);
        let observer = RecordingObserver::new(None);
        let ports = rig.ports(&services, &rig.store, &clock, &observer);
        let cfg = AppConfig::default();
        let mut engine = VrSessionEngine::new();

        engine
            .activate(&cfg, TriggerSource::Manual, None, &ports)
            .unwrap();
        let up = observer.take();
        assert_eq!(up.len(), 11);
        assert_eq!(up[0].step, SessionStep::Pause(TargetRef::service("Parsec")));
        engine.deactivate(DeactivateReason::Manual, &ports).unwrap();
        let down = observer.take();
        assert_eq!(down.len(), 6);

        for run in [up, down] {
            let total = run.len();
            for (position, progress) in run.iter().enumerate() {
                assert_eq!(progress.index, position + 1);
                assert_eq!(progress.total, total);
            }
            assert!((run[total - 1].fraction() - 1.0).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn cancelling_at_any_step_restores_everything() {
        let cfg = AppConfig {
            shutdown_wsl_on_vr: true,
            ..AppConfig::default()
        };
        for limit in 0..=activation_step_count(&cfg) {
            let rig = Rig::default();
            let services = FakeServices::with_running(&["Parsec", "WSearch"]);
            let clock = FakeClock::new(1);
            let observer = RecordingObserver::new(Some(limit));
            let ports = rig.ports(&services, &rig.store, &clock, &observer);
            let mut engine = VrSessionEngine::new();

            let summary = engine
                .activate(&cfg, TriggerSource::Manual, None, &ports)
                .unwrap();
            assert!(summary.cancelled);
            assert!(!engine.is_active());
            assert!(services.contains("Parsec"));
            assert!(services.contains("WSearch"));
            assert!(*rig.wlan.bg_scan_enabled.lock().unwrap());
            assert!(!*rig.timer.active.lock().unwrap());
            assert!(rig.processes.boosted.lock().unwrap().is_empty());
            assert_eq!(
                rig.processes.terminated.lock().unwrap().len(),
                rig.processes.relaunched.lock().unwrap().len()
            );
            assert!(rig.store.load_snapshot().unwrap().is_none());
        }
    }

    #[test]
    fn turning_off_by_hand_stays_off_until_vr_closes() {
        for cancel_after in [None, Some(2)] {
            let rig = Rig::default();
            let services = FakeServices::with_running(&["Parsec"]);
            let clock = FakeClock::new(1);
            let observer = RecordingObserver::new(cancel_after);
            let ports = rig.ports(&services, &rig.store, &clock, &observer);
            let cfg = AppConfig::default();
            let mut engine = VrSessionEngine::new();
            let game = DetectedVrSession {
                source_name: "SteamVR".to_owned(),
                executable_name: None,
            };

            engine
                .activate(&cfg, TriggerSource::Manual, None, &ports)
                .unwrap();
            engine.deactivate(DeactivateReason::Manual, &ports).unwrap();

            let quiet = rig.ports(&services, &rig.store, &clock, &SilentObserver);
            assert!(!tick(&mut engine, &cfg, Some(game.clone()), &quiet));
            tick(&mut engine, &cfg, None, &quiet);
            assert!(tick(&mut engine, &cfg, Some(game), &quiet));
        }
    }

    #[test]
    fn failures_are_reported_and_services_are_journaled_before_stopping() {
        let rig = Rig::default();
        let services = StubbornServices::new("Parsec", "WSearch");
        let clock = FakeClock::new(1);
        let ports = rig.ports(&services, &services.journal, &clock, &SilentObserver);
        let cfg = AppConfig::default();
        let mut engine = VrSessionEngine::new();

        let up = engine
            .activate(&cfg, TriggerSource::Manual, None, &ports)
            .unwrap();
        assert_eq!(up.failed, [TargetRef::service("Parsec")]);
        assert!(
            services
                .journaled_before_stop
                .lock()
                .unwrap()
                .iter()
                .all(|journaled| *journaled)
        );
        assert_eq!(up.paused_count, 6);

        let down = engine.deactivate(DeactivateReason::Manual, &ports).unwrap();
        assert_eq!(down.failed, [TargetRef::service("WSearch")]);
    }

    #[test]
    fn a_service_that_stops_after_the_deadline_is_still_started_again() {
        let rig = Rig::default();
        let services = StubbornServices::new("Parsec", "");
        let clock = FakeClock::new(1);
        let ports = rig.ports(&services, &services.journal, &clock, &SilentObserver);
        let mut engine = VrSessionEngine::new();

        engine
            .activate(&AppConfig::default(), TriggerSource::Manual, None, &ports)
            .unwrap();
        services.stopped.lock().unwrap().insert("Parsec".to_owned());
        let down = engine.deactivate(DeactivateReason::Manual, &ports).unwrap();
        assert!(down.failed.is_empty());
        assert!(services.is_running("Parsec").unwrap());
    }

    #[test]
    fn protected_targets_in_a_hand_edited_config_are_never_touched() {
        let rig = Rig::default();
        let services = FakeServices::with_running(&["RpcSs"]);
        let clock = FakeClock::new(1);
        let ports = rig.ports(&services, &rig.store, &clock, &SilentObserver);
        let mut cfg = AppConfig::default();
        cfg.services.truncate(1);
        cfg.services[0].name = "RpcSs".to_owned();
        let mut engine = VrSessionEngine::new();

        let summary = engine
            .activate(&cfg, TriggerSource::Manual, None, &ports)
            .unwrap();
        assert!(services.contains("RpcSs"));
        assert_eq!(summary.failed, [TargetRef::service("RpcSs")]);
    }

    #[test]
    fn removing_a_target_during_a_session_still_restores_it() {
        let rig = Rig::default();
        let services = FakeServices::with_running(&["Parsec"]);
        let clock = FakeClock::new(1);
        let ports = rig.ports(&services, &rig.store, &clock, &SilentObserver);
        let mut cfg = AppConfig::default();
        let mut engine = VrSessionEngine::new();

        engine
            .activate(&cfg, TriggerSource::Manual, None, &ports)
            .unwrap();
        assert!(cfg.remove_target(&TargetRef::service("Parsec")));
        engine.deactivate(DeactivateReason::Manual, &ports).unwrap();
        assert!(services.contains("Parsec"));
    }

    #[test]
    fn journal_written_by_first_release_still_loads() {
        let raw = r#"{
            "activated_epoch_ms": 1,
            "trigger_label": "Manual",
            "stopped_services": ["Parsec"],
            "stopped_processes": [
                {"executable": "a.exe", "full_path": "C:\\a.exe", "relaunch_on_exit": true}
            ],
            "boosted_executables": [],
            "wlan_snapshot": null,
            "timer_half_ms_active": false,
            "wsl_was_shutdown": false
        }"#;
        let snapshot: ActiveSnapshot = serde_json::from_str(raw).unwrap();
        assert_eq!(snapshot.stopped_services, ["Parsec"]);
    }
}
