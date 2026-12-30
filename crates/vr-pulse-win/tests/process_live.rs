use std::error::Error;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use vr_pulse_core::ports::{CatalogPort, ProcessPort};
use vr_pulse_win::catalog::WinCatalogAdapter;
use vr_pulse_win::process::WinProcessAdapter;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HINSTANCE, HWND};
use windows::Win32::Security::{
    ACL, ACL_REVISION, AdjustTokenPrivileges, DACL_SECURITY_INFORMATION, GetTokenInformation,
    InitializeAcl, InitializeSecurityDescriptor, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW,
    PSECURITY_DESCRIPTOR, SE_DEBUG_NAME, SE_PRIVILEGE_REMOVED, SECURITY_DESCRIPTOR,
    SetKernelObjectSecurity, SetSecurityDescriptorDacl, TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION,
    TOKEN_PRIVILEGES, TOKEN_QUERY, TokenElevation,
};
use windows::Win32::System::SystemServices::SECURITY_DESCRIPTOR_REVISION;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetStartupInfoW, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, STARTUPINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, GetShellWindow, GetWindowThreadProcessId, HMENU, IsWindow,
    MSG, PM_REMOVE, PeekMessageW, WM_CLOSE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    WS_VISIBLE,
};
use windows::core::w;

type Outcome = Result<(), Box<dyn Error + Send + Sync>>;

const HELPER_PREFIX: &str = "vrp-helper-";
const HELPER_LIFETIME: Duration = Duration::from_secs(40);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const INHERITANCE_MARKER: &str = "CARGO_MANIFEST_DIR";

type Case = (&'static str, fn() -> Outcome);

const TESTS: &[Case] = &[
    (
        "windowless_app_is_terminated_without_waiting",
        windowless_app_is_terminated_without_waiting,
    ),
    (
        "windowed_app_closes_on_request",
        windowed_app_closes_on_request,
    ),
    (
        "stubborn_window_is_forced_after_the_grace_period",
        stubborn_window_is_forced_after_the_grace_period,
    ),
    (
        "absent_app_reports_not_running",
        absent_app_reports_not_running,
    ),
    ("unkillable_app_is_an_error", unkillable_app_is_an_error),
    (
        "running_apps_lists_a_spawned_helper",
        running_apps_lists_a_spawned_helper,
    ),
    (
        "relaunch_is_minimized_unelevated_and_in_its_folder",
        relaunch_is_minimized_unelevated_and_in_its_folder,
    ),
    (
        "relaunch_of_a_missing_path_fails",
        relaunch_of_a_missing_path_fails,
    ),
    (
        "relaunch_of_a_missing_packaged_app_fails",
        relaunch_of_a_missing_packaged_app_fails,
    ),
];

fn main() -> ExitCode {
    if let Some(behaviour) = helper_behaviour() {
        return match run_helper(&behaviour) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::from(2),
        };
    }
    if let Err(err) = drop_debug_privilege() {
        println!("could not drop SeDebugPrivilege: {err}");
        return ExitCode::FAILURE;
    }
    let filters: Vec<String> = std::env::args()
        .skip(1)
        .filter(|arg| !arg.starts_with('-'))
        .collect();
    let running: Vec<_> = TESTS
        .iter()
        .filter(|(name, _)| filters.is_empty() || filters.iter().any(|f| name.contains(f.as_str())))
        .map(|(name, test)| (*name, thread::spawn(*test)))
        .collect();
    let mut failed = 0;
    for (name, handle) in running {
        match handle.join() {
            Ok(Ok(())) => println!("test {name} ... ok"),
            Ok(Err(err)) => {
                failed += 1;
                println!("test {name} ... FAILED: {err}");
            }
            Err(_) => {
                failed += 1;
                println!("test {name} ... FAILED: aborted");
            }
        }
    }
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn helper_behaviour() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let stem = exe.file_stem()?.to_str()?;
    let rest = stem.strip_prefix(HELPER_PREFIX)?;
    rest.split('-').next().map(str::to_owned)
}

fn drop_debug_privilege() -> Outcome {
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token) }?;
    let mut privilege = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [LUID_AND_ATTRIBUTES::default()],
    };
    privilege.Privileges[0].Attributes = SE_PRIVILEGE_REMOVED;
    let adjusted = unsafe {
        LookupPrivilegeValueW(None, SE_DEBUG_NAME, &mut privilege.Privileges[0].Luid)
            .and_then(|()| AdjustTokenPrivileges(token, false, Some(&privilege), 0, None, None))
    };
    unsafe { CloseHandle(token) }?;
    adjusted?;
    Ok(())
}

fn is_elevated(process: HANDLE) -> Result<bool, Box<dyn Error + Send + Sync>> {
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }?;
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0u32;
    let queried = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some(std::ptr::from_mut(&mut elevation).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    };
    unsafe { CloseHandle(token) }?;
    queried?;
    Ok(elevation.TokenIsElevated != 0)
}

fn deny_all_access_to_self() -> Outcome {
    let mut acl = ACL::default();
    unsafe { InitializeAcl(&mut acl, std::mem::size_of::<ACL>() as u32, ACL_REVISION) }?;
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let pointer = PSECURITY_DESCRIPTOR(std::ptr::from_mut(&mut descriptor).cast());
    unsafe {
        InitializeSecurityDescriptor(pointer, SECURITY_DESCRIPTOR_REVISION)?;
        SetSecurityDescriptorDacl(pointer, true, Some(&acl), false)?;
        SetKernelObjectSecurity(GetCurrentProcess(), DACL_SECURITY_INFORMATION, pointer)?;
    }
    Ok(())
}

fn hidden_offscreen_window() -> Result<HWND, Box<dyn Error + Send + Sync>> {
    let window = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("STATIC"),
            w!("vrp helper"),
            WS_POPUP | WS_VISIBLE,
            -32000,
            -32000,
            8,
            8,
            HWND::default(),
            HMENU::default(),
            HINSTANCE::default(),
            None,
        )
    }?;
    Ok(window)
}

fn run_helper(behaviour: &str) -> Outcome {
    let exe = std::env::current_exe()?;
    let window = match behaviour {
        "close" | "stubborn" => Some(hidden_offscreen_window()?),
        _ => None,
    };
    if behaviour == "shielded" {
        deny_all_access_to_self()?;
    }
    let mut startup = STARTUPINFOW::default();
    unsafe { GetStartupInfoW(&mut startup) };
    let report = format!(
        "show={}\nelevated={}\ninherited={}\ncwd={}\n",
        startup.wShowWindow,
        u8::from(is_elevated(unsafe { GetCurrentProcess() })?),
        u8::from(std::env::var_os(INHERITANCE_MARKER).is_some()),
        std::env::current_dir()?.display()
    );
    let staging = exe.with_extension("staging");
    fs::write(&staging, report)?;
    fs::rename(&staging, exe.with_extension("ready"))?;

    let deadline = Instant::now() + HELPER_LIFETIME;
    while Instant::now() < deadline {
        if let Some(window) = window {
            let mut message = MSG::default();
            while unsafe { PeekMessageW(&mut message, HWND::default(), 0, 0, PM_REMOVE) }.as_bool()
            {
                if !(behaviour == "stubborn" && message.message == WM_CLOSE) {
                    unsafe { DispatchMessageW(&message) };
                }
            }
            if !unsafe { IsWindow(window) }.as_bool() {
                break;
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

struct Fixture {
    dir: PathBuf,
    exe: PathBuf,
    name: String,
    children: Vec<Child>,
}

impl Fixture {
    fn new(behaviour: &str) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let unique = format!("{}-{stamp}", std::process::id());
        let dir = std::env::temp_dir().join(format!("vrp live {behaviour} {unique}"));
        fs::create_dir_all(&dir)?;
        let name = format!("{HELPER_PREFIX}{behaviour}-{unique}.exe");
        let exe = dir.join(&name);
        let fixture = Self {
            dir,
            exe,
            name,
            children: Vec::new(),
        };
        fs::copy(std::env::current_exe()?, &fixture.exe)?;
        Ok(fixture)
    }

    fn exe_text(&self) -> Result<&str, Box<dyn Error + Send + Sync>> {
        Ok(self.exe.to_str().ok_or("temp path is not unicode")?)
    }

    fn wait_ready(&self) -> Result<String, Box<dyn Error + Send + Sync>> {
        let ready = self.exe.with_extension("ready");
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if let Ok(report) = fs::read_to_string(&ready) {
                return Ok(report);
            }
            thread::sleep(Duration::from_millis(20));
        }
        Err("helper never became ready".into())
    }

    fn spawn(&mut self) -> Outcome {
        let _ = fs::remove_file(self.exe.with_extension("ready"));
        let child = Command::new(&self.exe)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        self.children.push(child);
        self.wait_ready()?;
        Ok(())
    }

    fn exit_codes(&mut self) -> Result<Vec<Option<i32>>, Box<dyn Error + Send + Sync>> {
        let mut codes = Vec::new();
        for child in &mut self.children {
            let status = child.try_wait()?.ok_or("helper is still running")?;
            codes.push(status.code());
        }
        Ok(codes)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = WinProcessAdapter.terminate_by_name(&self.name);
        for _ in 0..50 {
            if fs::remove_dir_all(&self.dir).is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

fn ensure(condition: bool, message: impl Into<String>) -> Outcome {
    if condition {
        Ok(())
    } else {
        Err(message.into().into())
    }
}

fn same_path(left: &Path, right: &Path) -> Result<bool, Box<dyn Error + Send + Sync>> {
    Ok(fs::canonicalize(left)? == fs::canonicalize(right)?)
}

fn terminate(fixture: &Fixture) -> Result<Duration, Box<dyn Error + Send + Sync>> {
    let name = fixture.name.to_uppercase();
    let path = WinProcessAdapter
        .running_launch_target(&name)?
        .ok_or("app was reported as not running")?;
    let started = Instant::now();
    WinProcessAdapter.terminate_by_name(&name)?;
    let elapsed = started.elapsed();
    ensure(
        WinProcessAdapter.running_launch_target(&name)?.is_none(),
        "app is still reported as running",
    )?;
    ensure(
        same_path(Path::new(&path), &fixture.exe)?,
        format!("unexpected image path {path}"),
    )?;
    Ok(elapsed)
}

fn windowless_app_is_terminated_without_waiting() -> Outcome {
    let mut fixture = Fixture::new("idle")?;
    fixture.spawn()?;
    fixture.spawn()?;
    let elapsed = terminate(&fixture)?;
    ensure(
        elapsed < Duration::from_millis(2500),
        format!("took {elapsed:?}"),
    )?;
    let codes = fixture.exit_codes()?;
    ensure(codes == [Some(1), Some(1)], format!("exit codes {codes:?}"))
}

fn windowed_app_closes_on_request() -> Outcome {
    let mut fixture = Fixture::new("close")?;
    fixture.spawn()?;
    let elapsed = terminate(&fixture)?;
    ensure(
        elapsed < Duration::from_millis(2900),
        format!("took {elapsed:?}"),
    )?;
    let codes = fixture.exit_codes()?;
    ensure(codes == [Some(0)], format!("exit codes {codes:?}"))
}

fn stubborn_window_is_forced_after_the_grace_period() -> Outcome {
    let mut fixture = Fixture::new("stubborn")?;
    fixture.spawn()?;
    let elapsed = terminate(&fixture)?;
    ensure(
        elapsed >= Duration::from_millis(2900) && elapsed < Duration::from_secs(8),
        format!("took {elapsed:?}"),
    )?;
    let codes = fixture.exit_codes()?;
    ensure(codes == [Some(1)], format!("exit codes {codes:?}"))
}

fn absent_app_reports_not_running() -> Outcome {
    let name = format!("{HELPER_PREFIX}absent-{}.exe", std::process::id());
    WinProcessAdapter.terminate_by_name(&name)?;
    let target = WinProcessAdapter.running_launch_target(&name)?;
    ensure(target.is_none(), format!("unexpected result {target:?}"))
}

fn unkillable_app_is_an_error() -> Outcome {
    let mut fixture = Fixture::new("shielded")?;
    fixture.spawn()?;
    let pid = fixture.children.first().ok_or("missing child")?.id();
    let access = PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION;
    if let Ok(handle) = unsafe { OpenProcess(access, false, pid) } {
        unsafe { CloseHandle(handle) }?;
        return Err("the shielded helper is still terminable by this token".into());
    }
    let closed = WinProcessAdapter.terminate_by_name(&fixture.name);
    ensure(closed.is_err(), format!("unexpected result {closed:?}"))?;
    let target = WinProcessAdapter.running_launch_target(&fixture.name)?;
    ensure(target.is_some(), "a surviving app was reported as closed")
}

fn running_apps_lists_a_spawned_helper() -> Outcome {
    let mut fixture = Fixture::new("idle")?;
    fixture.spawn()?;
    fixture.spawn()?;
    let apps = WinCatalogAdapter::default().running_apps()?;
    let entry = apps
        .iter()
        .find(|app| app.target.id.eq_ignore_ascii_case(&fixture.name))
        .ok_or("helper is not listed")?;
    ensure(entry.instances == 2, format!("{entry:?}"))?;
    ensure(
        entry.running && entry.memory_bytes > 0,
        format!("{entry:?}"),
    )?;
    ensure(
        format!("{}.exe", entry.display_name) == fixture.name,
        format!("{entry:?}"),
    )?;
    let own = std::env::current_exe()?;
    let own_name = own.file_name().and_then(|n| n.to_str()).ok_or("own name")?;
    ensure(
        apps.iter().all(|app| {
            !app.target.id.eq_ignore_ascii_case("svchost.exe")
                && !app.target.id.eq_ignore_ascii_case(own_name)
        }),
        "svchost or the current process was offered",
    )
}

fn expected_relaunch_elevation() -> Result<(bool, bool), Box<dyn Error + Send + Sync>> {
    let own = is_elevated(unsafe { GetCurrentProcess() })?;
    let shell = unsafe { GetShellWindow() };
    if !own || shell.is_invalid() {
        return Ok((own, false));
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(shell, Some(&mut pid)) };
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }?;
    let elevated = is_elevated(process);
    unsafe { CloseHandle(process) }?;
    Ok((elevated?, true))
}

fn relaunch_is_minimized_unelevated_and_in_its_folder() -> Outcome {
    let fixture = Fixture::new("idle")?;
    WinProcessAdapter.relaunch_minimized(fixture.exe_text()?)?;
    let report = fixture.wait_ready()?;
    let field = |key: &str| {
        report
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .ok_or_else(|| format!("missing {key} in {report}"))
    };
    ensure(field("show=")? == "7", format!("not minimized: {report}"))?;
    let (elevated, through_shell) = expected_relaunch_elevation()?;
    ensure(
        field("elevated=")? == if elevated { "1" } else { "0" },
        format!("wrong elevation, expected {elevated}: {report}"),
    )?;
    if std::env::var_os(INHERITANCE_MARKER).is_some() {
        ensure(
            field("inherited=")? == if through_shell { "0" } else { "1" },
            format!("wrong environment, through shell {through_shell}: {report}"),
        )?;
    }
    ensure(
        same_path(Path::new(field("cwd=")?), &fixture.dir)?,
        format!("wrong working directory: {report}"),
    )?;
    println!("note: relaunched through shell token: {through_shell}, elevated: {elevated}");
    terminate(&fixture)?;
    Ok(())
}

fn relaunch_of_a_missing_packaged_app_fails() -> Outcome {
    let started = Instant::now();
    let outcome = WinProcessAdapter
        .relaunch_minimized("shell:AppsFolder\\VrPulse.NoSuchPackage_0000000000000!App");
    ensure(outcome.is_err(), "a missing packaged app was reopened")?;
    ensure(
        started.elapsed() < Duration::from_secs(8),
        "a missing packaged app blocked the restore",
    )
}

fn relaunch_of_a_missing_path_fails() -> Outcome {
    let missing = std::env::temp_dir().join(format!("vrp-missing-{}.exe", std::process::id()));
    let missing = missing.to_str().ok_or("temp path is not unicode")?;
    ensure(
        WinProcessAdapter.relaunch_minimized(missing).is_err(),
        "missing path was accepted",
    )?;
    ensure(
        WinProcessAdapter.relaunch_minimized("  ").is_ok(),
        "empty path should be a no-op",
    )
}
