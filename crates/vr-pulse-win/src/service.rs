use crate::process::to_wide_null;
use std::thread;
use std::time::{Duration, Instant};
use vr_pulse_core::error::DomainError;
use vr_pulse_core::ports::ServicePort;
use windows::Win32::Foundation::{ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST};
use windows::Win32::System::Services::{
    CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, QueryServiceStatus,
    SC_HANDLE, SC_MANAGER_CONNECT, SERVICE_CONTROL_STOP, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
    SERVICE_START, SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STOP, SERVICE_STOP_PENDING,
    SERVICE_STOPPED, StartServiceW,
};
use windows::core::PCWSTR;

const STOP_DEADLINE: Duration = Duration::from_millis(1500);
const START_DEADLINE: Duration = Duration::from_secs(5);
const PENDING_DEADLINE: Duration = Duration::from_secs(4);
const POLL_INTERVAL: Duration = Duration::from_millis(100);

pub struct WinServiceAdapter;

struct ScHandleGuard(SC_HANDLE);

impl Drop for ScHandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { CloseServiceHandle(self.0) };
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopPlan {
    AlreadyStopped,
    AwaitStop,
    SettleStartThenStop,
    SendStop,
}

fn stop_plan(state: u32) -> StopPlan {
    if state == SERVICE_STOPPED.0 {
        StopPlan::AlreadyStopped
    } else if state == SERVICE_STOP_PENDING.0 {
        StopPlan::AwaitStop
    } else if state == SERVICE_START_PENDING.0 {
        StopPlan::SettleStartThenStop
    } else {
        StopPlan::SendStop
    }
}

fn stop_succeeded(state: u32) -> bool {
    state == SERVICE_STOPPED.0 || state == SERVICE_STOP_PENDING.0
}

fn start_succeeded(state: u32) -> bool {
    state == SERVICE_RUNNING.0 || state == SERVICE_START_PENDING.0
}

fn failure(service: &str, detail: String) -> DomainError {
    DomainError::Service {
        service: service.to_owned(),
        detail,
    }
}

fn open_service(
    name: &str,
    access: u32,
) -> Result<Option<(ScHandleGuard, ScHandleGuard)>, DomainError> {
    let scm = unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) }
        .map_err(|err| failure(name, format!("OpenSCManagerW failed: {err}")))?;
    let scm_guard = ScHandleGuard(scm);
    let wide = to_wide_null(name);
    match unsafe { OpenServiceW(scm_guard.0, PCWSTR(wide.as_ptr()), access) } {
        Ok(svc) => Ok(Some((scm_guard, ScHandleGuard(svc)))),
        Err(err) if err.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => Ok(None),
        Err(err) => Err(failure(name, format!("OpenServiceW failed: {err}"))),
    }
}

fn query_state(handle: SC_HANDLE, name: &str) -> Result<u32, DomainError> {
    let mut status = SERVICE_STATUS::default();
    unsafe { QueryServiceStatus(handle, &mut status) }
        .map_err(|err| failure(name, format!("QueryServiceStatus failed: {err}")))?;
    Ok(status.dwCurrentState.0)
}

fn poll_state(
    handle: SC_HANDLE,
    name: &str,
    budget: Duration,
    settled: impl Fn(u32) -> bool,
) -> Result<u32, DomainError> {
    let deadline = Instant::now() + budget;
    loop {
        let state = query_state(handle, name)?;
        if settled(state) || Instant::now() >= deadline {
            return Ok(state);
        }
        thread::sleep(POLL_INTERVAL);
    }
}

fn send_stop(handle: SC_HANDLE, name: &str) -> Result<(), DomainError> {
    let mut status = SERVICE_STATUS::default();
    let Err(err) = (unsafe { ControlService(handle, SERVICE_CONTROL_STOP, &mut status) }) else {
        return Ok(());
    };
    if stop_succeeded(query_state(handle, name)?) {
        Ok(())
    } else {
        Err(failure(name, format!("ControlService(STOP) failed: {err}")))
    }
}

fn request_start(handle: SC_HANDLE, name: &str) -> Result<u32, DomainError> {
    if let Err(err) = unsafe { StartServiceW(handle, None) }
        && err.code() != ERROR_SERVICE_ALREADY_RUNNING.to_hresult()
    {
        return Err(failure(name, format!("StartServiceW failed: {err}")));
    }
    poll_state(handle, name, START_DEADLINE, |state| {
        state == SERVICE_RUNNING.0 || state == SERVICE_STOPPED.0
    })
}

impl ServicePort for WinServiceAdapter {
    fn is_running(&self, service_name: &str) -> Result<bool, DomainError> {
        let Some((_scm, svc)) = open_service(service_name, SERVICE_QUERY_STATUS)? else {
            return Ok(false);
        };
        Ok(start_succeeded(query_state(svc.0, service_name)?))
    }

    fn stop(&self, service_name: &str) -> Result<(), DomainError> {
        let Some((_scm, svc)) = open_service(service_name, SERVICE_STOP | SERVICE_QUERY_STATUS)?
        else {
            return Ok(());
        };
        match stop_plan(query_state(svc.0, service_name)?) {
            StopPlan::AlreadyStopped => return Ok(()),
            StopPlan::AwaitStop => {}
            StopPlan::SettleStartThenStop => {
                poll_state(svc.0, service_name, PENDING_DEADLINE, |state| {
                    state != SERVICE_START_PENDING.0
                })?;
                send_stop(svc.0, service_name)?;
            }
            StopPlan::SendStop => send_stop(svc.0, service_name)?,
        }
        let state = poll_state(svc.0, service_name, STOP_DEADLINE, |state| {
            state == SERVICE_STOPPED.0
        })?;
        if stop_succeeded(state) {
            Ok(())
        } else {
            Err(failure(
                service_name,
                format!("still running after the stop request (state {state})"),
            ))
        }
    }

    fn start(&self, service_name: &str) -> Result<(), DomainError> {
        let Some((_scm, svc)) = open_service(service_name, SERVICE_START | SERVICE_QUERY_STATUS)?
        else {
            return Ok(());
        };
        let current = poll_state(svc.0, service_name, PENDING_DEADLINE, |state| {
            state != SERVICE_STOP_PENDING.0
        })?;
        if start_succeeded(current) {
            return Ok(());
        }
        let mut state = request_start(svc.0, service_name)?;
        if state == SERVICE_STOPPED.0 {
            state = request_start(svc.0, service_name)?;
        }
        if start_succeeded(state) {
            Ok(())
        } else {
            Err(failure(
                service_name,
                format!("did not start (state {state})"),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Services::{SERVICE_PAUSE_PENDING, SERVICE_PAUSED};

    #[test]
    fn stop_plan_depends_on_the_current_state() {
        assert_eq!(stop_plan(SERVICE_STOPPED.0), StopPlan::AlreadyStopped);
        assert_eq!(stop_plan(SERVICE_STOP_PENDING.0), StopPlan::AwaitStop);
        assert_eq!(
            stop_plan(SERVICE_START_PENDING.0),
            StopPlan::SettleStartThenStop
        );
        for state in [SERVICE_RUNNING, SERVICE_PAUSED, SERVICE_PAUSE_PENDING] {
            assert_eq!(stop_plan(state.0), StopPlan::SendStop);
        }
    }

    #[test]
    fn a_stop_only_succeeds_when_stopped_or_stopping() {
        assert!(stop_succeeded(SERVICE_STOPPED.0));
        assert!(stop_succeeded(SERVICE_STOP_PENDING.0));
        for state in [SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_PAUSED] {
            assert!(!stop_succeeded(state.0));
        }
    }

    #[test]
    fn a_start_only_succeeds_when_running_or_starting() {
        assert!(start_succeeded(SERVICE_RUNNING.0));
        assert!(start_succeeded(SERVICE_START_PENDING.0));
        for state in [SERVICE_STOPPED, SERVICE_STOP_PENDING, SERVICE_PAUSED] {
            assert!(!start_succeeded(state.0));
        }
    }

    #[test]
    fn a_missing_service_is_ignored() {
        let name = format!("vrp-missing-{}", std::process::id());
        let adapter = WinServiceAdapter;
        assert_eq!(adapter.is_running(&name), Ok(false));
        assert_eq!(adapter.stop(&name), Ok(()));
        assert_eq!(adapter.start(&name), Ok(()));
    }
}
