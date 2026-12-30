use crate::format::one_decimal;
use crate::session::SessionEvent;
use vr_pulse_core::catalog::TargetRef;
use vr_pulse_core::config::AppConfig;
use vr_pulse_core::engine::EngineStatus;
use vr_pulse_core::i18n::{Locale, Strings};
use vr_pulse_core::progress::{SessionStep, StepProgress};

const BAR_EASING: f32 = 0.22;
const BAR_SNAP: f32 = 0.004;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionPhase {
    Idle,
    TurningOn,
    TurningOff,
    Cancelling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchIntent {
    TurnOn,
    TurnOff,
    Cancel,
    Ignore,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionMirror {
    pub phase: SessionPhase,
    pub progress: Option<StepProgress>,
    pub status: EngineStatus,
    pub failed_restores: Vec<TargetRef>,
    pub bar_shown: f32,
    awaiting_op: u64,
}

impl Default for SessionMirror {
    fn default() -> Self {
        Self {
            phase: SessionPhase::Idle,
            progress: None,
            status: EngineStatus::Inactive,
            failed_restores: Vec::new(),
            bar_shown: 0.0,
            awaiting_op: 0,
        }
    }
}

fn is_restore(step: &SessionStep) -> bool {
    matches!(
        step,
        SessionStep::Resume(_)
            | SessionStep::RestoreWifi
            | SessionStep::RestoreTimer
            | SessionStep::RestorePriority
    )
}

impl SessionMirror {
    pub fn is_active(&self) -> bool {
        matches!(self.status, EngineStatus::Active { .. })
    }

    pub fn is_changing(&self) -> bool {
        self.phase != SessionPhase::Idle
    }

    pub fn switch_intent(&self) -> SwitchIntent {
        match self.phase {
            SessionPhase::Idle if self.is_active() => SwitchIntent::TurnOff,
            SessionPhase::Idle => SwitchIntent::TurnOn,
            SessionPhase::TurningOn => SwitchIntent::Cancel,
            SessionPhase::TurningOff | SessionPhase::Cancelling => SwitchIntent::Ignore,
        }
    }

    pub fn started(&mut self, phase: SessionPhase, op: u64) {
        self.phase = phase;
        self.awaiting_op = op;
        self.progress = None;
        self.bar_shown = 0.0;
    }

    pub fn cancelling(&mut self) {
        if self.phase == SessionPhase::TurningOn {
            self.phase = SessionPhase::Cancelling;
        }
    }

    pub fn superseded_by(&mut self, op: u64) {
        match self.phase {
            SessionPhase::Idle if self.is_active() => self.started(SessionPhase::TurningOff, op),
            SessionPhase::Idle => {}
            SessionPhase::TurningOn => {
                self.phase = SessionPhase::Cancelling;
                self.awaiting_op = op;
            }
            SessionPhase::TurningOff | SessionPhase::Cancelling => self.awaiting_op = op,
        }
    }

    pub fn apply(&mut self, event: SessionEvent) -> SwitchIntent {
        match event {
            SessionEvent::Step(progress) => {
                let restoring = is_restore(&progress.step);
                if self.phase == SessionPhase::Cancelling {
                    if restoring {
                        self.progress = Some(progress);
                    }
                    return SwitchIntent::Ignore;
                }
                let phase = if restoring {
                    SessionPhase::TurningOff
                } else {
                    SessionPhase::TurningOn
                };
                if self.phase != phase {
                    self.phase = phase;
                    self.bar_shown = 0.0;
                }
                self.progress = Some(progress);
                SwitchIntent::Ignore
            }
            SessionEvent::Finished {
                op,
                status,
                failed_restores,
            } => {
                self.status = status;
                self.failed_restores = failed_restores;
                if op < self.awaiting_op {
                    return SwitchIntent::Ignore;
                }
                let cancel_came_too_late =
                    self.phase == SessionPhase::Cancelling && self.is_active();
                self.phase = SessionPhase::Idle;
                self.progress = None;
                self.bar_shown = 0.0;
                if cancel_came_too_late {
                    SwitchIntent::TurnOff
                } else {
                    SwitchIntent::Ignore
                }
            }
            SessionEvent::ReadyForUpdate => SwitchIntent::Ignore,
        }
    }

    fn bar_target(&self) -> f32 {
        self.progress.as_ref().map_or(0.0, StepProgress::fraction)
    }

    pub fn bar_is_moving(&self) -> bool {
        self.is_changing() && (self.bar_target() - self.bar_shown).abs() > f32::EPSILON
    }

    pub fn advance_bar(&mut self) {
        let gap = self.bar_target() - self.bar_shown;
        if gap.abs() < BAR_SNAP {
            self.bar_shown = self.bar_target();
        } else {
            self.bar_shown += gap * BAR_EASING;
        }
    }

    pub fn settle_bar(&mut self) {
        self.bar_shown = self.bar_target();
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HeroView {
    pub text: String,
    pub tail: String,
    pub tail_is_failure: bool,
    pub bar: Option<f32>,
    pub switch_on: bool,
    pub busy: bool,
}

pub fn hero_view(
    mirror: &SessionMirror,
    config: &AppConfig,
    free_ram_gb: f32,
    strings: &Strings,
    locale: Locale,
) -> HeroView {
    if mirror.is_changing() {
        let (text, tail) = changing_text(mirror, config, strings);
        return HeroView {
            text,
            tail,
            tail_is_failure: false,
            bar: Some(mirror.bar_shown),
            switch_on: mirror.phase == SessionPhase::TurningOn,
            busy: true,
        };
    }
    let (text, failures, failure_suffix) = settled_text(mirror, free_ram_gb, strings, locale);
    let has_failures = failures > 0;
    HeroView {
        text: if has_failures {
            format!("{text} · ")
        } else {
            text
        },
        tail: if has_failures {
            format!("{failures} {failure_suffix}")
        } else {
            String::new()
        },
        tail_is_failure: has_failures,
        bar: None,
        switch_on: mirror.is_active(),
        busy: false,
    }
}

fn changing_text(
    mirror: &SessionMirror,
    config: &AppConfig,
    strings: &Strings,
) -> (String, String) {
    let waiting_for_rollback = mirror.phase == SessionPhase::Cancelling
        && !mirror
            .progress
            .as_ref()
            .is_some_and(|progress| is_restore(&progress.step));
    if waiting_for_rollback {
        return (strings.cancelling.to_owned(), String::new());
    }
    let Some(progress) = &mirror.progress else {
        let resting = if mirror.is_active() {
            strings.status_active
        } else {
            strings.status_inactive
        };
        return (resting.to_owned(), String::new());
    };
    let label = match &progress.step {
        SessionStep::Pause(target) | SessionStep::Resume(target) => config
            .label_for(target)
            .unwrap_or_else(|| target.id.clone()),
        _ => String::new(),
    };
    (
        strings.step_text(&progress.step, &label),
        format!(
            " · {} {} {}",
            progress.index, strings.count_of, progress.total
        ),
    )
}

fn settled_text(
    mirror: &SessionMirror,
    free_ram_gb: f32,
    strings: &Strings,
    locale: Locale,
) -> (String, usize, &'static str) {
    let free_ram = format!(
        "{} {}",
        one_decimal(f64::from(free_ram_gb), locale),
        strings.free_suffix
    );
    match &mirror.status {
        EngineStatus::Inactive if mirror.failed_restores.is_empty() => {
            (format!("{} · {free_ram}", strings.status_inactive), 0, "")
        }
        EngineStatus::Inactive => (
            strings.status_inactive.to_owned(),
            mirror.failed_restores.len(),
            strings.failed_resume_suffix,
        ),
        EngineStatus::Active {
            paused_count,
            wifi_scan_blocked,
            failed,
            ..
        } => {
            let paused = format!(
                "{} · {paused_count} {}",
                strings.status_active, strings.paused_suffix
            );
            if !failed.is_empty() {
                (paused, failed.len(), strings.failed_pause_suffix)
            } else if *wifi_scan_blocked {
                (format!("{paused} · {}", strings.wifi_scan_off), 0, "")
            } else {
                (format!("{paused} · {free_ram}"), 0, "")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vr_pulse_core::engine::TriggerSource;
    use vr_pulse_core::i18n::strings;

    fn step(step: SessionStep, index: usize, total: usize) -> SessionEvent {
        SessionEvent::Step(StepProgress { step, index, total })
    }

    fn active(failed: Vec<TargetRef>) -> EngineStatus {
        EngineStatus::Active {
            trigger: TriggerSource::Manual,
            activated_epoch_ms: 0,
            paused_count: 6,
            wifi_scan_blocked: true,
            timer_half_ms: true,
            failed,
        }
    }

    fn finished(op: u64, status: EngineStatus) -> SessionEvent {
        SessionEvent::Finished {
            op,
            status,
            failed_restores: Vec::new(),
        }
    }

    fn hero(mirror: &SessionMirror, locale: Locale) -> HeroView {
        hero_view(mirror, &AppConfig::default(), 21.4, strings(locale), locale)
    }

    fn pause_search() -> SessionStep {
        SessionStep::Pause(TargetRef::service("WSearch"))
    }

    #[test]
    fn the_switch_starts_cancels_and_ignores_by_phase() {
        let mut mirror = SessionMirror::default();
        assert_eq!(mirror.switch_intent(), SwitchIntent::TurnOn);
        mirror.started(SessionPhase::TurningOn, 5);
        assert_eq!(mirror.switch_intent(), SwitchIntent::Cancel);
        mirror.cancelling();
        assert_eq!(mirror.switch_intent(), SwitchIntent::Ignore);
        mirror.apply(finished(5, EngineStatus::Inactive));
        assert_eq!(mirror.switch_intent(), SwitchIntent::TurnOn);
        mirror.started(SessionPhase::TurningOn, 6);
        mirror.apply(finished(6, active(Vec::new())));
        assert_eq!(mirror.switch_intent(), SwitchIntent::TurnOff);
        mirror.started(SessionPhase::TurningOff, 7);
        assert_eq!(mirror.switch_intent(), SwitchIntent::Ignore);
    }

    #[test]
    fn a_cancel_that_arrives_after_the_last_step_turns_the_session_off() {
        let mut mirror = SessionMirror::default();
        mirror.started(SessionPhase::TurningOn, 5);
        mirror.cancelling();
        assert_eq!(
            mirror.apply(finished(5, active(Vec::new()))),
            SwitchIntent::TurnOff
        );
    }

    #[test]
    fn older_operations_do_not_end_the_one_in_progress() {
        let mut mirror = SessionMirror::default();
        mirror.started(SessionPhase::TurningOn, 5);
        mirror.apply(finished(4, EngineStatus::Inactive));
        assert_eq!(mirror.phase, SessionPhase::TurningOn);
    }

    #[test]
    fn automatic_changes_show_progress_too() {
        let mut mirror = SessionMirror::default();
        mirror.apply(step(pause_search(), 5, 13));
        assert_eq!(mirror.phase, SessionPhase::TurningOn);
        let view = hero(&mirror, Locale::Es);
        assert_eq!(view.text, "Deteniendo Windows Search");
        assert_eq!(view.tail, " · 5 de 13");
        assert!(view.busy && view.switch_on && !view.tail_is_failure);
        mirror.apply(finished(1, active(Vec::new())));
        mirror.apply(step(SessionStep::RestoreWifi, 1, 11));
        assert_eq!(mirror.phase, SessionPhase::TurningOff);
        let view = hero(&mirror, Locale::En);
        assert_eq!(
            format!("{}{}", view.text, view.tail),
            "Restoring Wi-Fi · 1 of 11"
        );
        assert!(!view.switch_on);
    }

    #[test]
    fn cancelling_text_lasts_until_the_first_restore_step() {
        let mut mirror = SessionMirror::default();
        mirror.started(SessionPhase::TurningOn, 5);
        mirror.apply(step(pause_search(), 5, 13));
        mirror.cancelling();
        mirror.apply(step(pause_search(), 6, 13));
        assert_eq!(hero(&mirror, Locale::Es).text, "Cancelando…");
        assert!(!hero(&mirror, Locale::Es).switch_on);
        mirror.apply(step(
            SessionStep::Resume(TargetRef::service("ApolloService")),
            1,
            4,
        ));
        assert_eq!(mirror.phase, SessionPhase::Cancelling);
        assert_eq!(hero(&mirror, Locale::Es).text, "Iniciando Apollo");
    }

    #[test]
    fn only_the_failure_part_is_marked() {
        let mut mirror = SessionMirror {
            status: active(vec![TargetRef::service("WSearch")]),
            ..SessionMirror::default()
        };
        let view = hero(&mirror, Locale::Es);
        assert_eq!(view.text, "Activo · 6 pausados · ");
        assert_eq!(view.tail, "1 sin pausar");
        assert!(view.tail_is_failure);

        mirror.apply(SessionEvent::Finished {
            op: 1,
            status: EngineStatus::Inactive,
            failed_restores: vec![TargetRef::service("WSearch")],
        });
        let view = hero(&mirror, Locale::Es);
        assert_eq!(
            format!("{}{}", view.text, view.tail),
            "Inactivo · 1 sin restaurar"
        );

        mirror.apply(finished(2, EngineStatus::Inactive));
        assert_eq!(hero(&mirror, Locale::Es).text, "Inactivo · 21,4 GB libres");
        assert_eq!(hero(&mirror, Locale::En).text, "Inactive · 21.4 GB free");
    }

    #[test]
    fn the_bar_eases_to_its_target_and_then_rests() {
        let mut mirror = SessionMirror::default();
        assert!(!mirror.bar_is_moving());
        mirror.apply(step(pause_search(), 5, 10));
        let mut frames = 0;
        let mut previous = 0.0;
        while mirror.bar_is_moving() {
            mirror.advance_bar();
            assert!(mirror.bar_shown > previous && mirror.bar_shown <= 0.5);
            previous = mirror.bar_shown;
            frames += 1;
        }
        assert!((5..60).contains(&frames));
        mirror.apply(finished(1, EngineStatus::Inactive));
        assert!(!mirror.bar_is_moving());
        assert_eq!(hero(&mirror, Locale::Es).bar, None);
    }
}
