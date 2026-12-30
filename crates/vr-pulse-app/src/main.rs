#![windows_subsystem = "windows"]

mod capture;
mod edit_control;
mod flyout;
mod format;
mod icons;
mod layout;
mod live_host;
mod paint;
mod pause_page;
mod placement;
mod renderer;
mod session;
mod session_view;
mod state;
mod theme;
mod tray;

use std::env;
use std::path::PathBuf;
use vr_pulse_core::engine::{DeactivateReason, EnginePorts, TriggerSource, VrSessionEngine};
use vr_pulse_core::ports::AutostartPort;
use vr_pulse_core::progress::SilentObserver;
use vr_pulse_win::autostart::WinAutostartAdapter;
use vr_pulse_win::paths::{append_log, load_or_create_config};
use vr_pulse_win::process::WinProcessAdapter;
use vr_pulse_win::service::WinServiceAdapter;
use vr_pulse_win::store::FileStateStore;
use vr_pulse_win::telemetry::SystemClock;
use vr_pulse_win::timer::WinTimerAdapter;
use vr_pulse_win::wlan::{WinWlanAdapter, query_primary_bg_scan_enabled};
use vr_pulse_win::wsl::WinWslAdapter;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, LPARAM, WPARAM,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, PostMessageW, RegisterWindowMessageW,
};
use windows::core::w;

struct MutexGuardHandle(HANDLE);

impl Drop for MutexGuardHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

fn run_emergency_cli_restore() {
    let services = WinServiceAdapter;
    let processes = WinProcessAdapter;
    let wlan = WinWlanAdapter::new();
    let timer = WinTimerAdapter::new();
    let wsl = WinWslAdapter;
    let store = FileStateStore::default();
    let clock = SystemClock;
    let ports = EnginePorts {
        services: &services,
        processes: &processes,
        wlan: &wlan,
        timer: &timer,
        wsl: &wsl,
        store: &store,
        clock: &clock,
        observer: &SilentObserver,
    };
    let mut engine = VrSessionEngine::new();
    let _ = engine.recover_orphaned_snapshot(&ports);
    let _ = engine.deactivate(DeactivateReason::EmergencyRestore, &ports);
    append_log("executed --restore-all emergency CLI cleanup");
}

fn run_live_cycle_verification(report_path: &std::path::Path) {
    let services = WinServiceAdapter;
    let processes = WinProcessAdapter;
    let wlan = WinWlanAdapter::new();
    let timer = WinTimerAdapter::new();
    let wsl = WinWslAdapter;
    let store = FileStateStore::default();
    let clock = SystemClock;
    let ports = EnginePorts {
        services: &services,
        processes: &processes,
        wlan: &wlan,
        timer: &timer,
        wsl: &wsl,
        store: &store,
        clock: &clock,
        observer: &SilentObserver,
    };
    let mut cfg = load_or_create_config().unwrap_or_default();
    cfg.shutdown_wsl_on_vr = false;
    let bg_before = query_primary_bg_scan_enabled().ok().flatten();
    let timer_before = WinTimerAdapter::query_current_100ns().ok();

    let mut engine = VrSessionEngine::new();
    let act = engine.activate(&cfg, TriggerSource::Manual, None, &ports);
    let bg_during = query_primary_bg_scan_enabled().ok().flatten();
    let timer_during = WinTimerAdapter::query_current_100ns().ok();
    let snapshot_exists_during = vr_pulse_win::paths::active_state_path().exists();

    let deact = engine.deactivate(DeactivateReason::Manual, &ports);
    let bg_after = query_primary_bg_scan_enabled().ok().flatten();
    let timer_after = WinTimerAdapter::query_current_100ns().ok();
    let snapshot_exists_after = vr_pulse_win::paths::active_state_path().exists();

    let report = format!(
        "bg_before={bg_before:?}\n\
timer_before_100ns={timer_before:?}\n\
activate={act:?}\n\
bg_during={bg_during:?}\n\
timer_during_100ns={timer_during:?}\n\
snapshot_exists_during={snapshot_exists_during}\n\
deactivate={deact:?}\n\
bg_after={bg_after:?}\n\
timer_after_100ns={timer_after:?}\n\
snapshot_exists_after={snapshot_exists_after}\n"
    );
    let _ = std::fs::write(report_path, report);
}

fn enter_ui_thread() {
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--restore-all") {
        run_emergency_cli_restore();
        return;
    }
    if args.first().map(String::as_str) == Some("--verify-live-cycle")
        && let Some(out) = args.get(1)
    {
        run_live_cycle_verification(&PathBuf::from(out));
        return;
    }
    if args.first().map(String::as_str) == Some("--register-autostart") {
        let _ = WinAutostartAdapter.set_enabled(true);
        return;
    }
    if args.first().map(String::as_str) == Some("--unregister-autostart") {
        let _ = WinAutostartAdapter.set_enabled(false);
        return;
    }

    let verify_capture_dir = if args.first().map(String::as_str) == Some("--verify-capture") {
        args.get(1).map(PathBuf::from)
    } else {
        None
    };

    if let Some(out_dir) = verify_capture_dir {
        enter_ui_thread();
        if let Err(err) = capture::run(&out_dir) {
            let _ = std::fs::write(out_dir.join("capture-error.txt"), err);
        }
        unsafe { CoUninitialize() };
        return;
    }

    let _mutex_guard = {
        let handle = unsafe { CreateMutexW(None, true, w!("Global\\VRPulseSingleInstance")) };
        let Ok(mutex_handle) = handle else {
            return;
        };
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            let msg = unsafe { RegisterWindowMessageW(w!("VRPulseActivateFlyout")) };
            if msg != 0 {
                let _ = unsafe { PostMessageW(HWND_BROADCAST, msg, WPARAM(0), LPARAM(0)) };
            }
            let _ = unsafe { CloseHandle(mutex_handle) };
            return;
        }
        MutexGuardHandle(mutex_handle)
    };

    enter_ui_thread();
    if let Err(err) = flyout::run_app() {
        append_log(&format!("fatal run_app error: {err}"));
    }

    unsafe { CoUninitialize() };
}
