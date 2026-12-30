use crate::process::{HandleGuard, to_wide_null};
use std::ffi::c_void;
use std::path::Path;
use vr_pulse_core::error::DomainError;
use windows::Win32::Foundation::{ERROR_ELEVATION_REQUIRED, HANDLE};
use windows::Win32::Security::{
    DuplicateTokenEx, GetTokenInformation, SecurityImpersonation, TOKEN_ADJUST_DEFAULT,
    TOKEN_ADJUST_SESSIONID, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_ELEVATION, TOKEN_QUERY,
    TokenElevation, TokenPrimary,
};
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows::Win32::System::Threading::{
    CREATE_NEW_CONSOLE, CREATE_PROCESS_LOGON_FLAGS, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
    CreateProcessWithTokenW, GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, STARTF_USESHOWWINDOW, STARTUPINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetShellWindow, GetWindowThreadProcessId, SW_SHOWMINNOACTIVE,
};
use windows::core::{PCWSTR, PWSTR};

struct EnvironmentBlock(*mut c_void);

impl EnvironmentBlock {
    fn for_token(token: HANDLE) -> Option<Self> {
        let mut block = std::ptr::null_mut();
        unsafe { CreateEnvironmentBlock(&mut block, token, false) }.ok()?;
        Some(Self(block))
    }
}

impl Drop for EnvironmentBlock {
    fn drop(&mut self) {
        let _ = unsafe { DestroyEnvironmentBlock(self.0) };
    }
}

struct LaunchSpec {
    application: Vec<u16>,
    command_line: Vec<u16>,
    directory: Vec<u16>,
}

impl LaunchSpec {
    fn new(path: &str) -> Option<Self> {
        let executable = Path::new(path);
        if !executable.is_file() {
            return None;
        }
        let directory = executable
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        Some(Self {
            application: to_wide_null(path),
            command_line: to_wide_null(format!("\"{path}\"")),
            directory: to_wide_null(directory),
        })
    }
}

fn minimized_startup() -> STARTUPINFOW {
    STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESHOWWINDOW,
        wShowWindow: SW_SHOWMINNOACTIVE.0 as u16,
        ..Default::default()
    }
}

fn close_process_handles(info: PROCESS_INFORMATION) {
    drop(HandleGuard(info.hProcess));
    drop(HandleGuard(info.hThread));
}

fn current_process_is_elevated() -> bool {
    let mut token = HANDLE::default();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
        return false;
    }
    let token = HandleGuard(token);
    let mut elevation = TOKEN_ELEVATION::default();
    let size = std::mem::size_of::<TOKEN_ELEVATION>() as u32;
    let mut returned = 0u32;
    let queried = unsafe {
        GetTokenInformation(
            token.0,
            TokenElevation,
            Some(std::ptr::from_mut(&mut elevation).cast()),
            size,
            &mut returned,
        )
    };
    queried.is_ok() && elevation.TokenIsElevated != 0
}

fn shell_user_token() -> Option<HandleGuard> {
    let shell = unsafe { GetShellWindow() };
    if shell.is_invalid() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(shell, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }
    let process =
        HandleGuard(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(process.0, TOKEN_DUPLICATE, &mut token) }.ok()?;
    let token = HandleGuard(token);
    let access = TOKEN_QUERY
        | TOKEN_DUPLICATE
        | TOKEN_ASSIGN_PRIMARY
        | TOKEN_ADJUST_DEFAULT
        | TOKEN_ADJUST_SESSIONID;
    let mut primary = HANDLE::default();
    unsafe {
        DuplicateTokenEx(
            token.0,
            access,
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut primary,
        )
    }
    .ok()?;
    Some(HandleGuard(primary))
}

fn launch_with_token(token: &HandleGuard, spec: &mut LaunchSpec) -> windows::core::Result<()> {
    let environment = EnvironmentBlock::for_token(token.0);
    let startup = minimized_startup();
    let mut info = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessWithTokenW(
            token.0,
            CREATE_PROCESS_LOGON_FLAGS(0),
            PCWSTR(spec.application.as_ptr()),
            PWSTR(spec.command_line.as_mut_ptr()),
            CREATE_UNICODE_ENVIRONMENT | CREATE_NEW_CONSOLE,
            environment.as_ref().map(|block| block.0.cast_const()),
            PCWSTR(spec.directory.as_ptr()),
            &startup,
            &mut info,
        )
    }?;
    close_process_handles(info);
    Ok(())
}

fn launch_inherited(spec: &mut LaunchSpec) -> windows::core::Result<()> {
    let startup = minimized_startup();
    let mut info = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessW(
            PCWSTR(spec.application.as_ptr()),
            PWSTR(spec.command_line.as_mut_ptr()),
            None,
            None,
            false,
            CREATE_NEW_CONSOLE,
            None,
            PCWSTR(spec.directory.as_ptr()),
            &startup,
            &mut info,
        )
    }?;
    close_process_handles(info);
    Ok(())
}

pub(crate) fn launch_minimized(path: &str) -> Result<(), DomainError> {
    let failure = |detail: String| DomainError::Process {
        process: path.to_owned(),
        detail,
    };
    let mut spec =
        LaunchSpec::new(path).ok_or_else(|| failure("executable no longer exists".to_owned()))?;
    if current_process_is_elevated()
        && let Some(token) = shell_user_token()
    {
        match launch_with_token(&token, &mut spec) {
            Ok(()) => return Ok(()),
            Err(err) if err.code() == ERROR_ELEVATION_REQUIRED.to_hresult() => {}
            Err(err) => return Err(failure(format!("failed relaunching as shell user: {err}"))),
        }
    }
    launch_inherited(&mut spec).map_err(|err| failure(format!("failed relaunching process: {err}")))
}
