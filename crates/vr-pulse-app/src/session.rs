use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use vr_pulse_core::catalog::TargetRef;
use vr_pulse_core::config::AppConfig;
use vr_pulse_core::engine::{
    DeactivateReason, EnginePorts, EngineStatus, TriggerSource, VrSessionEngine,
};
use vr_pulse_core::error::DomainError;
use vr_pulse_core::ports::{
    ClockPort, DetectedVrSession, ProcessPort, ServicePort, StateStorePort, TimerPort, WlanPort,
    WslPort,
};
use vr_pulse_core::progress::{SessionObserver, SessionStep, StepProgress};

pub struct EngineAdapters {
    pub services: Box<dyn ServicePort>,
    pub processes: Box<dyn ProcessPort>,
    pub wlan: Box<dyn WlanPort>,
    pub timer: Box<dyn TimerPort>,
    pub wsl: Box<dyn WslPort>,
    pub store: Box<dyn StateStorePort>,
    pub clock: Box<dyn ClockPort>,
}

pub struct Reporter {
    pub emit: Box<dyn Fn(SessionEvent) + Send + Sync>,
    pub log: Box<dyn Fn(&str) + Send + Sync>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    Step(StepProgress),
    Finished {
        op: u64,
        status: EngineStatus,
        failed_restores: Vec<TargetRef>,
    },
    ReadyForUpdate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    RecoverOrphan,
    TurnOn,
    TurnOff,
    EmergencyRestore,
    PrepareUpdate,
    ResumeAfterFailedUpdate,
    ReportStatus,
    Shutdown,
}

enum Job {
    Command(Command),
    DetectionTick(Option<DetectedVrSession>),
}

struct Mailbox {
    queue: VecDeque<(u64, Command)>,
    latest_tick: Option<Option<DetectedVrSession>>,
    last_op: u64,
    running: bool,
    closing: bool,
    config: AppConfig,
}

struct Shared {
    mailbox: Mutex<Mailbox>,
    wake: Condvar,
    cancel: AtomicBool,
    engaged: Arc<AtomicBool>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Mailbox> {
        self.mailbox.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn submit(&self, command: Command) -> u64 {
        let mut mailbox = self.lock();
        mailbox.last_op += 1;
        let op = mailbox.last_op;
        if !mailbox.closing {
            if command == Command::TurnOn {
                self.engaged.store(true, Ordering::SeqCst);
            }
            mailbox.queue.push_back((op, command));
            self.wake.notify_one();
        }
        op
    }

    fn cancel_activation(&self) {
        let mut mailbox = self.lock();
        for (_, command) in &mut mailbox.queue {
            if *command == Command::TurnOn {
                *command = Command::ReportStatus;
            }
        }
        if mailbox.running {
            self.cancel.store(true, Ordering::SeqCst);
        }
    }

    fn close(&self) {
        let mut mailbox = self.lock();
        if mailbox.closing {
            return;
        }
        mailbox.closing = true;
        mailbox.latest_tick = None;
        mailbox
            .queue
            .retain(|(_, command)| *command != Command::TurnOn);
        mailbox.last_op += 1;
        let op = mailbox.last_op;
        mailbox.queue.push_back((op, Command::Shutdown));
        self.cancel.store(true, Ordering::SeqCst);
        self.wake.notify_one();
    }

    fn next_job(&self) -> (u64, Job, AppConfig) {
        let mut mailbox = self.lock();
        loop {
            let next = if let Some((op, command)) = mailbox.queue.pop_front() {
                Some((op, Job::Command(command)))
            } else {
                mailbox
                    .latest_tick
                    .take()
                    .map(|detected| (mailbox.last_op, Job::DetectionTick(detected)))
            };
            if let Some((op, job)) = next {
                mailbox.running = true;
                self.cancel.store(mailbox.closing, Ordering::SeqCst);
                return (op, job, mailbox.config.clone());
            }
            mailbox = self
                .wake
                .wait(mailbox)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn finish_job(&self, active: bool) {
        let mut mailbox = self.lock();
        mailbox.running = false;
        let activation_queued = mailbox
            .queue
            .iter()
            .any(|(_, command)| *command == Command::TurnOn);
        self.engaged
            .store(active || activation_queued, Ordering::SeqCst);
    }
}

#[derive(Clone)]
pub struct DetectionLink {
    shared: Arc<Shared>,
}

impl DetectionLink {
    pub fn tick(&self, detected: Option<DetectedVrSession>) {
        let mut mailbox = self.shared.lock();
        if !mailbox.closing {
            mailbox.latest_tick = Some(detected);
            self.shared.wake.notify_one();
        }
    }
}

pub struct SessionHandle {
    shared: Arc<Shared>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl SessionHandle {
    pub fn spawn<F>(
        config: AppConfig,
        engaged: Arc<AtomicBool>,
        adapters: F,
        reporter: Reporter,
    ) -> std::io::Result<Self>
    where
        F: FnOnce() -> EngineAdapters + Send + 'static,
    {
        let shared = Arc::new(Shared {
            mailbox: Mutex::new(Mailbox {
                queue: VecDeque::from([(1, Command::RecoverOrphan)]),
                latest_tick: None,
                last_op: 1,
                running: false,
                closing: false,
                config,
            }),
            wake: Condvar::new(),
            cancel: AtomicBool::new(false),
            engaged,
        });
        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("vr-session".to_owned())
            .spawn(move || run_worker(&worker_shared, adapters(), &reporter))?;
        Ok(Self {
            shared,
            worker: Mutex::new(Some(worker)),
        })
    }

    pub fn detection_link(&self) -> DetectionLink {
        DetectionLink {
            shared: Arc::clone(&self.shared),
        }
    }

    pub fn set_config(&self, config: AppConfig) {
        self.shared.lock().config = config;
    }

    pub fn turn_on(&self) -> u64 {
        self.shared.submit(Command::TurnOn)
    }

    pub fn turn_off(&self) -> u64 {
        self.shared.submit(Command::TurnOff)
    }

    pub fn cancel_activation(&self) {
        self.shared.cancel_activation();
    }

    pub fn emergency_restore(&self) -> u64 {
        self.shared.cancel_activation();
        self.shared.submit(Command::EmergencyRestore)
    }

    pub fn prepare_update(&self) -> u64 {
        self.shared.cancel_activation();
        self.shared.submit(Command::PrepareUpdate)
    }

    pub fn resume_after_failed_update(&self) {
        self.shared.submit(Command::ResumeAfterFailedUpdate);
    }

    pub fn shutdown_and_join(&self) {
        self.shared.close();
        let worker = self
            .worker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(worker) = worker {
            let _ = worker.join();
        }
    }
}

impl Drop for SessionHandle {
    fn drop(&mut self) {
        self.shutdown_and_join();
    }
}

#[derive(Default)]
struct JobTrace {
    steps: usize,
    current_target: Option<TargetRef>,
    failed_restores: Vec<TargetRef>,
    failure_texts: Vec<String>,
}

struct TracedPorts<'a> {
    services: &'a dyn ServicePort,
    processes: &'a dyn ProcessPort,
    shared: &'a Shared,
    reporter: &'a Reporter,
    trace: Mutex<JobTrace>,
}

impl TracedPorts<'_> {
    fn trace(&self) -> MutexGuard<'_, JobTrace> {
        self.trace.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn note<T>(
        &self,
        result: Result<T, DomainError>,
        failed_restore: Option<TargetRef>,
    ) -> Result<T, DomainError> {
        if let Err(err) = &result {
            let mut trace = self.trace();
            trace.failure_texts.push(err.to_string());
            trace.failed_restores.extend(failed_restore);
        }
        result
    }
}

impl SessionObserver for TracedPorts<'_> {
    fn on_step(&self, progress: &StepProgress) {
        {
            let mut trace = self.trace();
            trace.steps += 1;
            trace.current_target = match &progress.step {
                SessionStep::Pause(target) | SessionStep::Resume(target) => Some(target.clone()),
                _ => None,
            };
        }
        self.shared.engaged.store(true, Ordering::SeqCst);
        (self.reporter.emit)(SessionEvent::Step(progress.clone()));
    }

    fn cancel_requested(&self) -> bool {
        self.shared.cancel.load(Ordering::SeqCst)
    }
}

impl ServicePort for TracedPorts<'_> {
    fn is_running(&self, service_name: &str) -> Result<bool, DomainError> {
        self.note(self.services.is_running(service_name), None)
    }

    fn stop(&self, service_name: &str) -> Result<(), DomainError> {
        self.note(self.services.stop(service_name), None)
    }

    fn start(&self, service_name: &str) -> Result<(), DomainError> {
        self.note(
            self.services.start(service_name),
            Some(TargetRef::service(service_name)),
        )
    }
}

impl ProcessPort for TracedPorts<'_> {
    fn terminate_by_name(&self, executable: &str) -> Result<Option<String>, DomainError> {
        self.note(self.processes.terminate_by_name(executable), None)
    }

    fn relaunch_minimized(&self, full_path: &str) -> Result<(), DomainError> {
        let target = self.trace().current_target.clone();
        self.note(self.processes.relaunch_minimized(full_path), target)
    }

    fn set_high_priority(&self, executable: &str) -> Result<bool, DomainError> {
        self.processes.set_high_priority(executable)
    }

    fn restore_normal_priority(&self, executable: &str) -> Result<(), DomainError> {
        self.processes.restore_normal_priority(executable)
    }
}

fn run_worker(shared: &Shared, adapters: EngineAdapters, reporter: &Reporter) {
    let traced = TracedPorts {
        services: &*adapters.services,
        processes: &*adapters.processes,
        shared,
        reporter,
        trace: Mutex::new(JobTrace::default()),
    };
    let ports = EnginePorts {
        services: &traced,
        processes: &traced,
        wlan: &*adapters.wlan,
        timer: &*adapters.timer,
        wsl: &*adapters.wsl,
        store: &*adapters.store,
        clock: &*adapters.clock,
        observer: &traced,
    };
    let mut worker = Worker {
        engine: VrSessionEngine::new(),
        ports: &ports,
        log: &*reporter.log,
        held_for_update: false,
    };
    let mut failed_restores: Vec<TargetRef> = Vec::new();

    loop {
        let (op, job, config) = shared.next_job();
        *traced.trace() = JobTrace::default();
        let status_before = worker.engine.status().clone();

        let (command, warnings) = match job {
            Job::Command(command) => (Some(command), worker.run_command(command, &config)),
            Job::DetectionTick(detected) => {
                worker.run_tick(&config, detected);
                (None, std::mem::take(&mut traced.trace().failure_texts))
            }
        };
        for warning in warnings {
            (reporter.log)(&format!("warning: {warning}"));
        }

        let changed = {
            let mut trace = traced.trace();
            let changed = trace.steps > 0 || *worker.engine.status() != status_before;
            if changed {
                failed_restores = std::mem::take(&mut trace.failed_restores);
            }
            changed
        };
        shared.finish_job(worker.engine.is_active());
        if command == Some(Command::Shutdown) {
            return;
        }
        if changed || command.is_some() {
            (reporter.emit)(SessionEvent::Finished {
                op,
                status: worker.engine.status().clone(),
                failed_restores: failed_restores.clone(),
            });
        }
        if command == Some(Command::PrepareUpdate) {
            (reporter.emit)(SessionEvent::ReadyForUpdate);
        }
    }
}

struct Worker<'a> {
    engine: VrSessionEngine,
    ports: &'a EnginePorts<'a>,
    log: &'a dyn Fn(&str),
    held_for_update: bool,
}

impl Worker<'_> {
    fn run_command(&mut self, command: Command, config: &AppConfig) -> Vec<String> {
        match command {
            Command::RecoverOrphan => self.recover_orphan(),
            Command::TurnOn if self.held_for_update => Vec::new(),
            Command::TurnOn => self.turn_on(config),
            Command::TurnOff => self.turn_off(),
            Command::EmergencyRestore => {
                let warnings = self.deactivate(DeactivateReason::EmergencyRestore);
                (self.log)("emergency system restore executed");
                warnings
            }
            Command::PrepareUpdate => {
                self.held_for_update = true;
                self.deactivate_if_active(DeactivateReason::UpdateInstall)
            }
            Command::ResumeAfterFailedUpdate => {
                self.held_for_update = false;
                Vec::new()
            }
            Command::ReportStatus => Vec::new(),
            Command::Shutdown => self.deactivate_if_active(DeactivateReason::AppExit),
        }
    }

    fn run_tick(&mut self, config: &AppConfig, detected: Option<DetectedVrSession>) {
        if !self.held_for_update {
            let _ = self
                .engine
                .on_vr_detection_tick(config, detected, self.ports);
        }
    }

    fn recover_orphan(&mut self) -> Vec<String> {
        match self.engine.recover_orphaned_snapshot(self.ports) {
            Ok(Some(summary)) => {
                (self.log)(&format!(
                    "recovered orphaned VR snapshot on startup (restored {} services)",
                    summary.restored_services
                ));
                summary.warnings
            }
            Ok(None) => Vec::new(),
            Err(err) => {
                (self.log)(&format!("VR snapshot recovery error: {err}"));
                Vec::new()
            }
        }
    }

    fn turn_on(&mut self, config: &AppConfig) -> Vec<String> {
        let was_active = self.engine.is_active();
        match self
            .engine
            .activate(config, TriggerSource::Manual, None, self.ports)
        {
            Ok(_) if was_active => Vec::new(),
            Ok(summary) => {
                if summary.cancelled {
                    (self.log)("VR Mode activation cancelled, system restored");
                } else {
                    (self.log)(&format!(
                        "VR Mode activated manually (paused={}, wifi_scan_blocked={}, timer_0.5ms={}, warnings={})",
                        summary.paused_count,
                        summary.wifi_scan_blocked,
                        summary.timer_half_ms,
                        summary.warnings.len()
                    ));
                }
                summary.warnings
            }
            Err(err) => {
                (self.log)(&format!("VR activate error: {err}"));
                Vec::new()
            }
        }
    }

    fn turn_off(&mut self) -> Vec<String> {
        if !self.engine.is_active() {
            return Vec::new();
        }
        match self.engine.deactivate(DeactivateReason::Manual, self.ports) {
            Ok(summary) => {
                (self.log)(&format!(
                    "VR Mode deactivated manually (restored {} services, {} processes, {} warnings)",
                    summary.restored_services,
                    summary.relaunched_processes,
                    summary.warnings.len()
                ));
                summary.warnings
            }
            Err(err) => {
                (self.log)(&format!("VR deactivate error: {err}"));
                Vec::new()
            }
        }
    }

    fn deactivate_if_active(&mut self, reason: DeactivateReason) -> Vec<String> {
        if self.engine.is_active() {
            self.deactivate(reason)
        } else {
            Vec::new()
        }
    }

    fn deactivate(&mut self, reason: DeactivateReason) -> Vec<String> {
        match self.engine.deactivate(reason, self.ports) {
            Ok(summary) => summary.warnings,
            Err(err) => vec![err.to_string()],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicU64, AtomicUsize};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::time::{Duration, Instant};
    use vr_pulse_core::ports::{ActiveSnapshot, WlanSnapshot};

    #[derive(Default)]
    struct World {
        stopped: Mutex<HashSet<String>>,
        stop_calls: Mutex<Vec<String>>,
        start_calls: Mutex<Vec<String>>,
        start_fails: Mutex<HashSet<String>>,
        forced_wlan: AtomicUsize,
        stored: Mutex<Option<ActiveSnapshot>>,
        now_ms: AtomicU64,
        gate: Mutex<Option<(Sender<String>, Receiver<()>)>>,
    }

    impl World {
        fn pass_gate(&self, what: &str) {
            if let Some((arrived, release)) = self.gate.lock().unwrap().as_ref() {
                arrived.send(what.to_owned()).unwrap();
                release.recv_timeout(WAIT).unwrap();
            }
        }

        fn install_gate(&self) -> (Receiver<String>, Sender<()>) {
            let (arrived_tx, arrived_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            *self.gate.lock().unwrap() = Some((arrived_tx, release_rx));
            (arrived_rx, release_tx)
        }
    }

    const WAIT: Duration = Duration::from_secs(10);

    struct FakePort(Arc<World>);

    impl ServicePort for FakePort {
        fn is_running(&self, name: &str) -> Result<bool, DomainError> {
            Ok(!self.0.stopped.lock().unwrap().contains(name))
        }

        fn stop(&self, name: &str) -> Result<(), DomainError> {
            self.0.pass_gate(name);
            self.0.stop_calls.lock().unwrap().push(name.to_owned());
            self.0.stopped.lock().unwrap().insert(name.to_owned());
            Ok(())
        }

        fn start(&self, name: &str) -> Result<(), DomainError> {
            self.0.start_calls.lock().unwrap().push(name.to_owned());
            if self.0.start_fails.lock().unwrap().contains(name) {
                return Err(DomainError::Service {
                    service: name.to_owned(),
                    detail: "denied".to_owned(),
                });
            }
            self.0.stopped.lock().unwrap().remove(name);
            Ok(())
        }
    }

    impl ProcessPort for FakePort {
        fn terminate_by_name(&self, _executable: &str) -> Result<Option<String>, DomainError> {
            Ok(None)
        }

        fn relaunch_minimized(&self, _full_path: &str) -> Result<(), DomainError> {
            Ok(())
        }

        fn set_high_priority(&self, _executable: &str) -> Result<bool, DomainError> {
            Ok(false)
        }

        fn restore_normal_priority(&self, _executable: &str) -> Result<(), DomainError> {
            Ok(())
        }
    }

    impl WlanPort for FakePort {
        fn apply_vr_low_latency(
            &self,
            _disable_bg_scan: bool,
            _media_streaming: bool,
        ) -> Result<WlanSnapshot, DomainError> {
            Ok(WlanSnapshot::default())
        }

        fn restore(&self, _snapshot: &WlanSnapshot) -> Result<(), DomainError> {
            Ok(())
        }

        fn force_restore_defaults(&self) -> Result<(), DomainError> {
            self.0.pass_gate("force_wlan");
            self.0.forced_wlan.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    impl TimerPort for FakePort {
        fn enable_half_ms(&self) -> Result<(), DomainError> {
            Ok(())
        }

        fn restore(&self) -> Result<(), DomainError> {
            Ok(())
        }
    }

    impl WslPort for FakePort {
        fn shutdown(&self) -> Result<(), DomainError> {
            Ok(())
        }
    }

    impl StateStorePort for FakePort {
        fn save_snapshot(&self, snapshot: &ActiveSnapshot) -> Result<(), DomainError> {
            *self.0.stored.lock().unwrap() = Some(snapshot.clone());
            Ok(())
        }

        fn load_snapshot(&self) -> Result<Option<ActiveSnapshot>, DomainError> {
            Ok(self.0.stored.lock().unwrap().clone())
        }

        fn clear_snapshot(&self) -> Result<(), DomainError> {
            *self.0.stored.lock().unwrap() = None;
            Ok(())
        }
    }

    impl ClockPort for FakePort {
        fn now_epoch_ms(&self) -> u64 {
            self.0.now_ms.load(Ordering::SeqCst)
        }
    }

    struct Rig {
        handle: SessionHandle,
        events: Receiver<SessionEvent>,
        logs: Arc<Mutex<Vec<String>>>,
        engaged: Arc<AtomicBool>,
        world: Arc<World>,
    }

    fn two_services() -> AppConfig {
        let mut config = AppConfig {
            processes: Vec::new(),
            boost_vr_priority: false,
            timer_half_ms_enabled: false,
            wifi_disable_bg_scan: false,
            wifi_media_streaming_mode: false,
            ..AppConfig::default()
        };
        config.services.truncate(2);
        config
    }

    fn rig_with(world: World, config: AppConfig) -> Rig {
        let world = Arc::new(world);
        let (tx, events) = mpsc::channel();
        let logs = Arc::new(Mutex::new(Vec::new()));
        let engaged = Arc::new(AtomicBool::new(false));
        let adapter_world = Arc::clone(&world);
        let log_sink = Arc::clone(&logs);
        let handle = SessionHandle::spawn(
            config,
            Arc::clone(&engaged),
            move || EngineAdapters {
                services: Box::new(FakePort(Arc::clone(&adapter_world))),
                processes: Box::new(FakePort(Arc::clone(&adapter_world))),
                wlan: Box::new(FakePort(Arc::clone(&adapter_world))),
                timer: Box::new(FakePort(Arc::clone(&adapter_world))),
                wsl: Box::new(FakePort(Arc::clone(&adapter_world))),
                store: Box::new(FakePort(Arc::clone(&adapter_world))),
                clock: Box::new(FakePort(adapter_world)),
            },
            Reporter {
                emit: Box::new(move |event| {
                    let _ = tx.send(event);
                }),
                log: Box::new(move |line| log_sink.lock().unwrap().push(line.to_owned())),
            },
        )
        .unwrap();
        Rig {
            handle,
            events,
            logs,
            engaged,
            world,
        }
    }

    fn rig() -> Rig {
        let rig = rig_with(World::default(), two_services());
        rig.until_finished(1);
        rig
    }

    impl Rig {
        fn next(&self) -> SessionEvent {
            self.events.recv_timeout(WAIT).unwrap()
        }

        fn until_finished(&self, wanted: u64) -> (Vec<StepProgress>, EngineStatus, Vec<TargetRef>) {
            let mut steps = Vec::new();
            loop {
                match self.next() {
                    SessionEvent::Step(progress) => steps.push(progress),
                    SessionEvent::Finished {
                        op,
                        status,
                        failed_restores,
                    } if op >= wanted => return (steps, status, failed_restores),
                    _ => {}
                }
            }
        }

        fn wait_until_tick_is_taken(&self) {
            let deadline = Instant::now() + WAIT;
            while self.handle.shared.lock().latest_tick.is_some() {
                assert!(Instant::now() < deadline);
                thread::yield_now();
            }
        }

        fn settle(&self) -> (Vec<StepProgress>, EngineStatus, Vec<TargetRef>) {
            self.wait_until_tick_is_taken();
            let op = self.handle.shared.submit(Command::ReportStatus);
            self.until_finished(op)
        }

        fn stops(&self) -> usize {
            self.world.stop_calls.lock().unwrap().len()
        }

        fn starts(&self) -> Vec<String> {
            self.world.start_calls.lock().unwrap().clone()
        }
    }

    fn vr_game() -> Option<DetectedVrSession> {
        Some(DetectedVrSession {
            source_name: "SteamVR".to_owned(),
            executable_name: None,
        })
    }

    fn is_active(status: &EngineStatus) -> bool {
        matches!(status, EngineStatus::Active { .. })
    }

    #[test]
    fn steps_arrive_in_order_before_the_final_status() {
        let rig = rig();
        let (steps, status, failed) = rig.until_finished(rig.handle.turn_on());
        assert_eq!(
            steps.iter().map(|item| item.index).collect::<Vec<_>>(),
            [1, 2]
        );
        assert!(steps.iter().all(|item| item.total == 2));
        assert!(is_active(&status) && failed.is_empty());

        let (steps, status, _) = rig.until_finished(rig.handle.turn_off());
        assert_eq!(steps.len(), 2);
        assert!(matches!(steps[0].step, SessionStep::Resume(_)));
        assert_eq!(status, EngineStatus::Inactive);
    }

    #[test]
    fn cancelling_a_running_activation_restores_what_was_stopped() {
        let rig = rig();
        let (arrived, release) = rig.world.install_gate();
        let op = rig.handle.turn_on();
        arrived.recv_timeout(WAIT).unwrap();
        rig.handle.cancel_activation();
        release.send(()).unwrap();
        let (_, status, failed) = rig.until_finished(op);
        assert_eq!(status, EngineStatus::Inactive);
        assert!(failed.is_empty());
        assert_eq!(rig.stops(), 1);
        assert_eq!(rig.starts(), ["Parsec"]);
        assert!(rig.world.stored.lock().unwrap().is_none());
    }

    #[test]
    fn cancelling_before_the_worker_starts_the_activation_is_not_lost() {
        let rig = rig();
        let (arrived, release) = rig.world.install_gate();
        rig.handle.emergency_restore();
        arrived.recv_timeout(WAIT).unwrap();
        let op = rig.handle.turn_on();
        assert!(rig.engaged.load(Ordering::SeqCst));
        rig.handle.cancel_activation();
        release.send(()).unwrap();
        let (steps, status, _) = rig.until_finished(op);
        assert!(steps.is_empty());
        assert_eq!(status, EngineStatus::Inactive);
        assert_eq!(rig.stops(), 0);
        assert!(!rig.engaged.load(Ordering::SeqCst));
    }

    #[test]
    fn a_stale_cancel_never_reaches_the_next_activation() {
        let rig = rig();
        rig.handle.cancel_activation();
        let (_, status, _) = rig.until_finished(rig.handle.turn_on());
        assert!(is_active(&status));

        let (arrived, release) = rig.world.install_gate();
        rig.until_finished(rig.handle.turn_off());
        let op = rig.handle.turn_on();
        arrived.recv_timeout(WAIT).unwrap();
        rig.handle.cancel_activation();
        release.send(()).unwrap();
        let (_, status, _) = rig.until_finished(op);
        assert_eq!(status, EngineStatus::Inactive);
        *rig.world.gate.lock().unwrap() = None;
        let (_, status, _) = rig.until_finished(rig.handle.turn_on());
        assert!(is_active(&status));
    }

    #[test]
    fn only_the_newest_detection_survives_a_slow_operation() {
        let rig = rig();
        let link = rig.handle.detection_link();
        let (arrived, release) = rig.world.install_gate();
        rig.handle.emergency_restore();
        arrived.recv_timeout(WAIT).unwrap();
        for _ in 0..20 {
            link.tick(vr_game());
        }
        link.tick(None);
        release.send(()).unwrap();
        rig.settle();
        assert_eq!(rig.stops(), 0);

        *rig.world.gate.lock().unwrap() = None;
        link.tick(None);
        link.tick(vr_game());
        let (steps, status, _) = rig.until_finished(0);
        assert_eq!(steps.len(), 2);
        assert!(is_active(&status));
    }

    #[test]
    fn quiet_detections_do_not_wake_the_window() {
        let rig = rig();
        let link = rig.handle.detection_link();
        for _ in 0..3 {
            link.tick(None);
            rig.wait_until_tick_is_taken();
        }
        let op = rig.handle.shared.submit(Command::ReportStatus);
        assert_eq!(
            rig.next(),
            SessionEvent::Finished {
                op,
                status: EngineStatus::Inactive,
                failed_restores: Vec::new(),
            }
        );
    }

    #[test]
    fn automatic_exit_reports_the_targets_it_could_not_restore() {
        let rig = rig();
        let link = rig.handle.detection_link();
        link.tick(vr_game());
        assert!(is_active(&rig.until_finished(0).1));
        rig.world
            .start_fails
            .lock()
            .unwrap()
            .insert("Parsec".to_owned());
        link.tick(None);
        rig.settle();
        rig.world.now_ms.store(60_000, Ordering::SeqCst);
        link.tick(None);
        let (_, status, failed) = rig.until_finished(0);
        assert_eq!(status, EngineStatus::Inactive);
        assert_eq!(failed, [TargetRef::service("Parsec")]);
        assert!(
            rig.logs
                .lock()
                .unwrap()
                .iter()
                .any(|line| line.contains("Parsec") && line.contains("denied"))
        );

        let (_, _, failed) = rig.until_finished(rig.handle.emergency_restore());
        assert_eq!(failed, [TargetRef::service("Parsec")]);
        let (_, _, failed) = rig.until_finished(rig.handle.turn_on());
        assert!(failed.is_empty());
    }

    #[test]
    fn closing_during_an_activation_restores_exactly_once() {
        let rig = rig();
        let (arrived, release) = rig.world.install_gate();
        rig.handle.turn_on();
        arrived.recv_timeout(WAIT).unwrap();
        rig.handle.turn_on();
        rig.handle.detection_link().tick(vr_game());
        rig.handle.shared.close();
        release.send(()).unwrap();
        rig.handle.shutdown_and_join();
        rig.handle.shutdown_and_join();
        assert_eq!(rig.stops(), 1);
        assert_eq!(rig.starts(), ["Parsec"]);
        assert!(rig.world.stored.lock().unwrap().is_none());
        assert!(!rig.engaged.load(Ordering::SeqCst));
    }

    #[test]
    fn closing_an_active_session_restores_exactly_once() {
        let rig = rig();
        rig.until_finished(rig.handle.turn_on());
        assert!(rig.engaged.load(Ordering::SeqCst));
        rig.handle.shutdown_and_join();
        rig.handle.turn_on();
        rig.handle.shutdown_and_join();
        assert_eq!(rig.starts().len(), 2);
        assert!(rig.world.stopped.lock().unwrap().is_empty());
    }

    #[test]
    fn an_update_waits_for_the_restore_and_blocks_new_sessions() {
        let rig = rig();
        let link = rig.handle.detection_link();
        rig.until_finished(rig.handle.turn_on());
        let op = rig.handle.prepare_update();
        let (steps, status, _) = rig.until_finished(op);
        assert_eq!(steps.len(), 2);
        assert_eq!(status, EngineStatus::Inactive);
        assert_eq!(rig.next(), SessionEvent::ReadyForUpdate);
        assert_eq!(rig.starts().len(), 2);

        link.tick(vr_game());
        rig.settle();
        let (_, status, _) = rig.until_finished(rig.handle.turn_on());
        assert_eq!(status, EngineStatus::Inactive);
        assert_eq!(rig.stops(), 2);

        rig.handle.resume_after_failed_update();
        let (_, status, _) = rig.until_finished(rig.handle.turn_on());
        assert!(is_active(&status));
    }

    #[test]
    fn the_engaged_flag_covers_the_whole_change() {
        let rig = rig();
        let (arrived, release) = rig.world.install_gate();
        rig.handle.detection_link().tick(vr_game());
        for _ in 0..2 {
            arrived.recv_timeout(WAIT).unwrap();
            assert!(rig.engaged.load(Ordering::SeqCst));
            release.send(()).unwrap();
        }
        assert!(is_active(&rig.until_finished(0).1));
        assert!(rig.engaged.load(Ordering::SeqCst));
        rig.until_finished(rig.handle.turn_off());
        assert!(!rig.engaged.load(Ordering::SeqCst));
    }

    #[test]
    fn an_orphaned_session_is_recovered_first() {
        let world = World::default();
        *world.stored.lock().unwrap() = Some(ActiveSnapshot {
            activated_epoch_ms: 1,
            trigger_label: "Manual".to_owned(),
            stopped_services: vec!["WSearch".to_owned()],
            stopped_processes: Vec::new(),
            boosted_executables: Vec::new(),
            wlan_snapshot: None,
            timer_half_ms_active: false,
            wsl_was_shutdown: false,
        });
        let rig = rig_with(world, two_services());
        let (steps, status, _) = rig.until_finished(1);
        assert_eq!(steps.len(), 1);
        assert_eq!(status, EngineStatus::Inactive);
        assert_eq!(rig.starts(), ["WSearch"]);
    }

    #[test]
    fn a_new_configuration_applies_to_the_next_activation() {
        let rig = rig();
        let mut config = two_services();
        config.services.truncate(1);
        rig.handle.set_config(config);
        let (steps, _, _) = rig.until_finished(rig.handle.turn_on());
        assert_eq!(steps.len(), 1);
    }
}
