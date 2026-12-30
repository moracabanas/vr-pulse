use crate::catalog::TargetRef;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionStep {
    Pause(TargetRef),
    TuneWifi,
    SetTimer,
    RaisePriority,
    ShutdownWsl,
    Resume(TargetRef),
    RestoreWifi,
    RestoreTimer,
    RestorePriority,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepProgress {
    pub step: SessionStep,
    pub index: usize,
    pub total: usize,
}

impl StepProgress {
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        (self.index as f32 / self.total as f32).clamp(0.0, 1.0)
    }
}

pub trait SessionObserver {
    fn on_step(&self, progress: &StepProgress);
    fn cancel_requested(&self) -> bool;
}

pub struct SilentObserver;

impl SessionObserver for SilentObserver {
    fn on_step(&self, _progress: &StepProgress) {}

    fn cancel_requested(&self) -> bool {
        false
    }
}

pub(crate) struct StepTracker<'a> {
    observer: &'a dyn SessionObserver,
    index: usize,
    total: usize,
}

impl<'a> StepTracker<'a> {
    pub(crate) fn new(observer: &'a dyn SessionObserver, total: usize) -> Self {
        Self {
            observer,
            index: 0,
            total,
        }
    }

    pub(crate) fn begin(&mut self, step: SessionStep) {
        self.index += 1;
        self.observer.on_step(&StepProgress {
            step,
            index: self.index,
            total: self.total,
        });
    }

    pub(crate) fn cancel_requested(&self) -> bool {
        self.observer.cancel_requested()
    }
}
