use std::sync::atomic::{AtomicBool, Ordering};
use vr_pulse_core::error::DomainError;
use vr_pulse_core::ports::TimerPort;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::core::{s, w};

type NtSetTimerResolutionFn = unsafe extern "system" fn(u32, u8, *mut u32) -> i32;
type NtQueryTimerResolutionFn = unsafe extern "system" fn(*mut u32, *mut u32, *mut u32) -> i32;

const HALF_MS_100NS: u32 = 5_000;

pub struct WinTimerAdapter {
    active: AtomicBool,
}

impl Default for WinTimerAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl WinTimerAdapter {
    pub fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
        }
    }

    pub fn query_current_100ns() -> Result<u32, DomainError> {
        let module = unsafe { GetModuleHandleW(w!("ntdll.dll")) }
            .map_err(|err| DomainError::Timer(format!("GetModuleHandleW(ntdll) failed: {err}")))?;
        let proc_addr = unsafe { GetProcAddress(module, s!("NtQueryTimerResolution")) }
            .ok_or_else(|| DomainError::Timer("NtQueryTimerResolution not found".to_owned()))?;
        let query_fn: NtQueryTimerResolutionFn = unsafe { std::mem::transmute(proc_addr) };
        let mut min = 0u32;
        let mut max = 0u32;
        let mut cur = 0u32;
        let status = unsafe { query_fn(&mut min, &mut max, &mut cur) };
        if status != 0 {
            return Err(DomainError::Timer(format!(
                "NtQueryTimerResolution failed: {status}"
            )));
        }
        Ok(cur)
    }

    fn call_set_timer(set: bool) -> Result<(), DomainError> {
        let module = unsafe { GetModuleHandleW(w!("ntdll.dll")) }
            .map_err(|err| DomainError::Timer(format!("GetModuleHandleW(ntdll) failed: {err}")))?;
        let proc_addr = unsafe { GetProcAddress(module, s!("NtSetTimerResolution")) }
            .ok_or_else(|| DomainError::Timer("NtSetTimerResolution not found".to_owned()))?;
        let set_fn: NtSetTimerResolutionFn = unsafe { std::mem::transmute(proc_addr) };
        let mut current = 0u32;
        let status = unsafe { set_fn(HALF_MS_100NS, u8::from(set), &mut current) };
        if status != 0 {
            return Err(DomainError::Timer(format!(
                "NtSetTimerResolution({set}) failed: {status}"
            )));
        }
        Ok(())
    }
}

impl TimerPort for WinTimerAdapter {
    fn enable_half_ms(&self) -> Result<(), DomainError> {
        Self::call_set_timer(true)?;
        self.active.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn restore(&self) -> Result<(), DomainError> {
        if self.active.swap(false, Ordering::SeqCst) {
            Self::call_set_timer(false)?;
        }
        Ok(())
    }
}

impl Drop for WinTimerAdapter {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}
