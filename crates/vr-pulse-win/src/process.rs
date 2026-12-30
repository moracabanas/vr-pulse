use std::os::windows::process::CommandExt;
use std::process::Command;
use vr_pulse_core::error::DomainError;
use vr_pulse_core::ports::ProcessPort;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    HIGH_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, OpenProcess, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, SetPriorityClass, TerminateProcess,
};
use windows::core::PWSTR;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct WinProcessAdapter;

struct HandleGuard(HANDLE);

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
            let len = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            if let Some(slice) = entry.szExeFile.get(..len) {
                let exe_name = String::from_utf16_lossy(slice);
                results.push(RunningProcess {
                    pid: entry.th32ProcessID,
                    exe_name,
                });
            }
            if unsafe { Process32NextW(guard.0, &mut entry) }.is_err() {
                break;
            }
        }
    }
    Ok(results)
}

fn query_process_image_path(handle: HANDLE) -> Option<String> {
    let mut buffer = vec![0u16; 1024];
    let mut size = buffer.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
    };
    if ok.is_ok() {
        let slice = buffer.get(..size as usize)?;
        Some(String::from_utf16_lossy(slice))
    } else {
        None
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

impl ProcessPort for WinProcessAdapter {
    fn terminate_by_name(&self, executable: &str) -> Result<Option<String>, DomainError> {
        let pids = matching_pids(executable)?;
        if pids.is_empty() {
            return Ok(None);
        }
        let mut captured_path = None;
        let mut terminated_any = false;
        for pid in pids {
            if let Ok(handle) = unsafe {
                OpenProcess(
                    PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    pid,
                )
            } {
                let guard = HandleGuard(handle);
                if captured_path.is_none() {
                    captured_path = query_process_image_path(guard.0);
                }
                if unsafe { TerminateProcess(guard.0, 0) }.is_ok() {
                    terminated_any = true;
                }
            }
        }
        if terminated_any {
            Ok(Some(captured_path.unwrap_or_default()))
        } else {
            Ok(None)
        }
    }

    fn relaunch_minimized(&self, full_path: &str) -> Result<(), DomainError> {
        let trimmed = full_path.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        Command::new("cmd.exe")
            .args(["/C", "start", "", "/MIN", trimmed])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|err| DomainError::Process {
                process: trimmed.to_owned(),
                detail: format!("failed relaunching process: {err}"),
            })?;
        Ok(())
    }

    fn set_high_priority(&self, executable: &str) -> Result<bool, DomainError> {
        let pids = matching_pids(executable)?;
        let mut updated = false;
        for pid in pids {
            if let Ok(handle) = unsafe { OpenProcess(PROCESS_SET_INFORMATION, false, pid) } {
                let guard = HandleGuard(handle);
                if unsafe { SetPriorityClass(guard.0, HIGH_PRIORITY_CLASS) }.is_ok() {
                    updated = true;
                }
            }
        }
        Ok(updated)
    }

    fn restore_normal_priority(&self, executable: &str) -> Result<(), DomainError> {
        let pids = matching_pids(executable)?;
        for pid in pids {
            if let Ok(handle) = unsafe { OpenProcess(PROCESS_SET_INFORMATION, false, pid) } {
                let guard = HandleGuard(handle);
                let _ = unsafe { SetPriorityClass(guard.0, NORMAL_PRIORITY_CLASS) };
            }
        }
        Ok(())
    }
}
