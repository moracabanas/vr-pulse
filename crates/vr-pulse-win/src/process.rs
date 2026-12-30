use crate::launch::{launch_minimized, packaged_launch_target};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::time::{Duration, Instant};
use vr_pulse_core::error::DomainError;
use vr_pulse_core::ports::ProcessPort;
use windows::Win32::Foundation::{
    BOOL, CloseHandle, ERROR_INVALID_PARAMETER, HANDLE, HWND, LPARAM, TRUE, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{
    HIGH_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, OpenProcess, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, SetPriorityClass, TerminateProcess,
    WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};
use windows::core::PWSTR;

const CLOSE_GRACE: Duration = Duration::from_secs(3);
const KILL_GRACE: Duration = Duration::from_secs(2);
const FORCED_EXIT_CODE: u32 = 1;

pub struct WinProcessAdapter;

pub(crate) struct HandleGuard(pub(crate) HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

pub struct RunningProcess {
    pub pid: u32,
    pub exe_name: String,
}

pub(crate) fn to_wide_null(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub(crate) fn from_wide_null(buffer: &[u16]) -> String {
    let len = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(buffer.get(..len).unwrap_or_default())
}

pub fn list_running_processes() -> Result<Vec<RunningProcess>, DomainError> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.map_err(|err| {
        DomainError::Process {
            process: "*".to_owned(),
            detail: format!("CreateToolhelp32Snapshot failed: {err}"),
        }
    })?;
    let guard = HandleGuard(snapshot);

    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut results = Vec::new();
    if unsafe { Process32FirstW(guard.0, &mut entry) }.is_ok() {
        loop {
            results.push(RunningProcess {
                pid: entry.th32ProcessID,
                exe_name: from_wide_null(&entry.szExeFile),
            });
            if unsafe { Process32NextW(guard.0, &mut entry) }.is_err() {
                break;
            }
        }
    }
    Ok(results)
}

pub(crate) fn query_process_image_path(handle: HANDLE) -> Option<String> {
    let mut buffer = vec![0u16; 32 * 1024];
    let mut size = buffer.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
    }
    .ok()?;
    let slice = buffer.get(..size as usize)?;
    Some(String::from_utf16_lossy(slice))
}

pub(crate) fn working_set_bytes(handle: HANDLE) -> u64 {
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    if unsafe { GetProcessMemoryInfo(handle, &mut counters, size) }.is_ok() {
        counters.WorkingSetSize as u64
    } else {
        0
    }
}

fn matching_pids(executable: &str) -> Result<Vec<u32>, DomainError> {
    let target = executable.trim();
    let list = list_running_processes()?;
    Ok(list
        .into_iter()
        .filter(|proc_item| proc_item.exe_name.eq_ignore_ascii_case(target))
        .map(|proc_item| proc_item.pid)
        .collect())
}

enum OpenOutcome {
    Opened(HandleGuard),
    Gone,
    Denied,
}

fn open_for_close(pid: u32) -> OpenOutcome {
    let full = PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    if let Ok(handle) = unsafe { OpenProcess(full, false, pid) } {
        return OpenOutcome::Opened(HandleGuard(handle));
    }
    let observe = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    match unsafe { OpenProcess(observe, false, pid) } {
        Ok(handle) => OpenOutcome::Opened(HandleGuard(handle)),
        Err(err) if err.code() == ERROR_INVALID_PARAMETER.to_hresult() => OpenOutcome::Gone,
        Err(_) => OpenOutcome::Denied,
    }
}

fn has_exited(handle: &HandleGuard) -> bool {
    unsafe { WaitForSingleObject(handle.0, 0) == WAIT_OBJECT_0 }
}

struct ProcessGroup {
    opened: Vec<(u32, HandleGuard)>,
    unopenable: Vec<u32>,
}

impl ProcessGroup {
    fn open(executable: &str) -> Result<Self, DomainError> {
        let mut opened = Vec::new();
        let mut unopenable = Vec::new();
        for pid in matching_pids(executable)? {
            if pid == std::process::id() {
                continue;
            }
            match open_for_close(pid) {
                OpenOutcome::Opened(handle) if !has_exited(&handle) => opened.push((pid, handle)),
                OpenOutcome::Denied => unopenable.push(pid),
                OpenOutcome::Opened(_) | OpenOutcome::Gone => {}
            }
        }
        let confirmed: HashSet<u32> = matching_pids(executable)?.into_iter().collect();
        opened.retain(|(pid, _)| confirmed.contains(pid));
        unopenable.retain(|pid| confirmed.contains(pid));
        Ok(Self { opened, unopenable })
    }

    fn is_empty(&self) -> bool {
        self.opened.is_empty() && self.unopenable.is_empty()
    }

    fn pids(&self) -> HashSet<u32> {
        self.opened
            .iter()
            .map(|(pid, _)| *pid)
            .chain(self.unopenable.iter().copied())
            .collect()
    }

    fn launch_target(&self) -> Option<String> {
        let handles = || self.opened.iter().map(|(_, handle)| handle.0);
        handles()
            .find_map(packaged_launch_target)
            .or_else(|| handles().find_map(query_process_image_path))
    }

    fn wait_exit(&self, budget: Duration) {
        let deadline = Instant::now() + budget;
        for (_, handle) in &self.opened {
            let remaining = deadline.saturating_duration_since(Instant::now());
            unsafe { WaitForSingleObject(handle.0, remaining.as_millis() as u32) };
        }
    }

    fn force_exit(&self) {
        for (_, handle) in &self.opened {
            if !has_exited(handle) {
                let _ = unsafe { TerminateProcess(handle.0, FORCED_EXIT_CODE) };
            }
        }
        self.wait_exit(KILL_GRACE);
    }

    fn survivors(&self, executable: &str) -> Result<Vec<u32>, DomainError> {
        let listed: HashSet<u32> = matching_pids(executable)?.into_iter().collect();
        Ok(self
            .opened
            .iter()
            .filter(|(_, handle)| !has_exited(handle))
            .map(|(pid, _)| *pid)
            .chain(
                self.unopenable
                    .iter()
                    .copied()
                    .filter(|pid| listed.contains(pid)),
            )
            .collect())
    }
}

struct CloseRequest {
    pids: HashSet<u32>,
    posted: usize,
}

unsafe extern "system" fn post_close_if_owned(window: HWND, state: LPARAM) -> BOOL {
    let request = unsafe { &mut *(state.0 as *mut CloseRequest) };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    if request.pids.contains(&pid)
        && unsafe { IsWindowVisible(window) }.as_bool()
        && unsafe { PostMessageW(window, WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok()
    {
        request.posted += 1;
    }
    TRUE
}

fn request_close(pids: HashSet<u32>) -> bool {
    let mut request = CloseRequest { pids, posted: 0 };
    let state = LPARAM(std::ptr::from_mut(&mut request) as isize);
    let _ = unsafe { EnumWindows(Some(post_close_if_owned), state) };
    request.posted > 0
}

fn set_priority(executable: &str, high: bool) -> Result<bool, DomainError> {
    let class = if high {
        HIGH_PRIORITY_CLASS
    } else {
        NORMAL_PRIORITY_CLASS
    };
    let mut updated = false;
    for pid in matching_pids(executable)? {
        if let Ok(handle) = unsafe { OpenProcess(PROCESS_SET_INFORMATION, false, pid) } {
            let guard = HandleGuard(handle);
            if unsafe { SetPriorityClass(guard.0, class) }.is_ok() {
                updated = true;
            }
        }
    }
    Ok(updated)
}

impl ProcessPort for WinProcessAdapter {
    fn running_launch_target(&self, executable: &str) -> Result<Option<String>, DomainError> {
        let group = ProcessGroup::open(executable.trim())?;
        Ok((!group.is_empty()).then(|| group.launch_target().unwrap_or_default()))
    }

    fn terminate_by_name(&self, executable: &str) -> Result<(), DomainError> {
        let target = executable.trim();
        let group = ProcessGroup::open(target)?;
        if group.is_empty() {
            return Ok(());
        }
        if request_close(group.pids()) {
            group.wait_exit(CLOSE_GRACE);
        }
        group.force_exit();
        let stragglers = ProcessGroup::open(target)?;
        stragglers.force_exit();
        let alive = stragglers.survivors(target)?;
        if alive.is_empty() {
            Ok(())
        } else {
            Err(DomainError::Process {
                process: target.to_owned(),
                detail: format!("still running after close and terminate (pids {alive:?})"),
            })
        }
    }

    fn relaunch_minimized(&self, full_path: &str) -> Result<(), DomainError> {
        let trimmed = full_path.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        launch_minimized(trimmed)
    }

    fn set_high_priority(&self, executable: &str) -> Result<bool, DomainError> {
        set_priority(executable, true)
    }

    fn restore_normal_priority(&self, executable: &str) -> Result<(), DomainError> {
        set_priority(executable, false)?;
        Ok(())
    }
}
