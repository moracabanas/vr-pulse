use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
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

pub struct WinServiceAdapter;

struct ScHandleGuard(SC_HANDLE);

impl Drop for ScHandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { CloseServiceHandle(self.0) };
        }
    }
}

fn to_wide_null(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn open_service(
    name: &str,
    access: u32,
) -> Result<Option<(ScHandleGuard, ScHandleGuard)>, DomainError> {
    let scm = unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) }
        .map_err(|err| DomainError::Service {
            service: name.to_owned(),
            detail: format!("OpenSCManagerW failed: {err}"),
        })?;
    let scm_guard = ScHandleGuard(scm);
    let wide = to_wide_null(name);
    match unsafe { OpenServiceW(scm_guard.0, PCWSTR(wide.as_ptr()), access) } {
        Ok(svc) => Ok(Some((scm_guard, ScHandleGuard(svc)))),
        Err(err) => {
            if err.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() {
                Ok(None)
            } else {
                Err(DomainError::Service {
                    service: name.to_owned(),
                    detail: format!("OpenServiceW failed: {err}"),
                })
            }
        }
    }
}

fn query_state(handle: SC_HANDLE, name: &str) -> Result<u32, DomainError> {
    let mut status = SERVICE_STATUS::default();
    unsafe { QueryServiceStatus(handle, &mut status) }.map_err(|err| DomainError::Service {
        service: name.to_owned(),
        detail: format!("QueryServiceStatus failed: {err}"),
    })?;
    Ok(status.dwCurrentState.0)
}

impl ServicePort for WinServiceAdapter {
    fn is_running(&self, service_name: &str) -> Result<bool, DomainError> {
        let Some((_scm, svc)) = open_service(service_name, SERVICE_QUERY_STATUS)? else {
            return Ok(false);
        };
        let state = query_state(svc.0, service_name)?;
        Ok(state == SERVICE_RUNNING.0 || state == SERVICE_START_PENDING.0)
    }

    fn stop(&self, service_name: &str) -> Result<(), DomainError> {
        let Some((_scm, svc)) = open_service(service_name, SERVICE_STOP | SERVICE_QUERY_STATUS)?
        else {
            return Ok(());
        };
        let current = query_state(svc.0, service_name)?;
        if current == SERVICE_STOPPED.0 {
            return Ok(());
        }
        let mut status = SERVICE_STATUS::default();
        unsafe { ControlService(svc.0, SERVICE_CONTROL_STOP, &mut status) }.map_err(|err| {
            DomainError::Service {
                service: service_name.to_owned(),
                detail: format!("ControlService(STOP) failed: {err}"),
            }
        })?;
        let deadline = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < deadline {
            if query_state(svc.0, service_name)? == SERVICE_STOPPED.0 {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }

    fn start(&self, service_name: &str) -> Result<(), DomainError> {
        let Some((_scm, svc)) = open_service(service_name, SERVICE_START | SERVICE_QUERY_STATUS)?
        else {
            return Ok(());
        };
        let mut current = query_state(svc.0, service_name)?;
        if current == SERVICE_STOP_PENDING.0 {
            let wait_stop = Instant::now() + Duration::from_secs(4);
            while Instant::now() < wait_stop && current == SERVICE_STOP_PENDING.0 {
                thread::sleep(Duration::from_millis(120));
                current = query_state(svc.0, service_name)?;
            }
        }
        if current == SERVICE_RUNNING.0 || current == SERVICE_START_PENDING.0 {
            return Ok(());
        }
        if let Err(err) = unsafe { StartServiceW(svc.0, None) } {
            if err.code() == ERROR_SERVICE_ALREADY_RUNNING.to_hresult() {
                return Ok(());
            }
            return Err(DomainError::Service {
                service: service_name.to_owned(),
                detail: format!("StartServiceW failed: {err}"),
            });
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if query_state(svc.0, service_name)? == SERVICE_RUNNING.0 {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(120));
        }
        Ok(())
    }
}
