use crate::layout::{
    ComputedLayout, FLYOUT_WIDTH_DIP, HitAction, SETTINGS_MAX_HEIGHT_DIP, ViewMode, compute_layout,
    hit_test,
};
use crate::renderer::{FlyoutRenderer, RenderViewModel, UpdateUiState};
use crate::theme::Palette;
use crate::tray::{
    MENU_ID_QUIT, MENU_ID_RESTORE, MENU_ID_SETTINGS, MENU_ID_TOGGLE_VR, TrayController,
    WM_TRAY_CALLBACK,
};
use std::cell::RefCell;
use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};
use vr_pulse_core::APP_VERSION;
use vr_pulse_core::config::AppConfig;
use vr_pulse_core::engine::{DeactivateReason, EnginePorts, TriggerSource, VrSessionEngine};
use vr_pulse_core::i18n::{Locale, strings};
use vr_pulse_core::ports::{
    AutostartPort, DetectedVrSession, SystemTelemetryPort, TelemetrySnapshot, VrDetectorPort,
};
use vr_pulse_core::progress::SilentObserver;
use vr_pulse_core::updater::{UpdateAvailability, UpdateManifest};
use vr_pulse_win::autostart::WinAutostartAdapter;
use vr_pulse_win::detector::HybridVrDetector;
use vr_pulse_win::paths::{
    append_log, config_file_path, detect_system_is_spanish, load_or_create_config, log_file_path,
    save_config,
};
use vr_pulse_win::process::WinProcessAdapter;
use vr_pulse_win::service::WinServiceAdapter;
use vr_pulse_win::shell_open::open_path_in_default_app;
use vr_pulse_win::store::FileStateStore;
use vr_pulse_win::telemetry::{SystemClock, WinTelemetryAdapter, trim_working_set};
use vr_pulse_win::timer::WinTimerAdapter;
use vr_pulse_win::updater_net::{
    check_github_update, download_and_verify_installer, launch_silent_installer_upgrade,
};
use vr_pulse_win::wlan::WinWlanAdapter;
use vr_pulse_win::wsl::WinWslAdapter;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateFontW, CreateSolidBrush, DIB_RGB_COLORS, DeleteDC, DeleteObject, EndPaint, GetDC,
    GetDIBits, HBRUSH, HFONT, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromPoint, PAINTSTRUCT, ReleaseDC, SelectObject, SetBkColor, SetTextColor,
};
use windows::Win32::Storage::Xps::PrintWindow;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::Shell::{ABM_GETTASKBARPOS, APPBARDATA, NIN_SELECT, SHAppBarMessage};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    ES_AUTOHSCROLL, GWLP_WNDPROC, GetCursorPos, GetMessageW, GetWindowLongPtrW, GetWindowTextW,
    HWND_TOPMOST, IDC_ARROW, LoadCursorW, MSG, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SW_HIDE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    TranslateMessage, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CLOSE, WM_CTLCOLOREDIT, WM_DPICHANGED,
    WM_ENDSESSION, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT,
    WM_QUERYENDSESSION, WM_RBUTTONUP, WM_SETFONT, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSEXW, WNDPROC,
    WS_CHILD, WS_CLIPSIBLINGS, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

const WM_BG_EVENT: u32 = WM_APP + 2;
const WM_VERIFY_STEP: u32 = WM_APP + 3;
const TIMER_REFRESH_ID: usize = 101;
const DWMSBT_TRANSIENTWINDOW: DWM_SYSTEMBACKDROP_TYPE = DWM_SYSTEMBACKDROP_TYPE(3);
const PW_RENDERFULLCONTENT: u32 = 2;

enum BgEvent {
    VrDetected(Option<DetectedVrSession>),
    UpdateChecked(Result<UpdateAvailability, String>),
    UpdateProgress { version: String, percent: u8 },
    UpdateReady(Result<PathBuf, String>),
}

struct SharedState {
    config: AppConfig,
    engine: VrSessionEngine,
    telemetry: TelemetrySnapshot,
    update_state: UpdateUiState,
    view: ViewMode,
    hovered: Option<HitAction>,
    scroll_y: f32,
    visible: bool,
    inline_editing: bool,
    config_mtime: Option<SystemTime>,
    palette: Palette,
    system_is_spanish: bool,
    renderer: Option<FlyoutRenderer>,
    tray: TrayController,
    flyout_hwnd: HWND,
    edit_hwnd: HWND,
    edit_font: HFONT,
    edit_bg_brush: HBRUSH,
    bg_rx: mpsc::Receiver<BgEvent>,
    bg_tx: mpsc::Sender<BgEvent>,
    detector_enabled: Arc<AtomicBool>,
    vr_active_flag: Arc<AtomicBool>,
    custom_vr_shared: Arc<Mutex<Vec<String>>>,
    stop_threads: Arc<AtomicBool>,
    services: WinServiceAdapter,
    processes: WinProcessAdapter,
    wlan: WinWlanAdapter,
    timer: WinTimerAdapter,
    wsl: WinWslAdapter,
    autostart: WinAutostartAdapter,
    store: FileStateStore,
    telemetry_port: WinTelemetryAdapter,
    clock: SystemClock,
    show_msg_id: u32,
    verify_dir: Option<PathBuf>,
    verify_phase: u8,
}

thread_local! {
    static APP_STATE: RefCell<Option<SharedState>> = const { RefCell::new(None) };
    static ORIG_EDIT_PROC: RefCell<WNDPROC> = const { RefCell::new(None) };
}

fn to_wide_null(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn loword_i16(lparam: LPARAM) -> i16 {
    (lparam.0 & 0xFFFF) as i16
}

fn hiword_i16(lparam: LPARAM) -> i16 {
    ((lparam.0 >> 16) & 0xFFFF) as i16
}

fn dpi_scale(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 { 1.0 } else { (dpi as f32) / 96.0 }
}

fn current_dpi(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 { 96.0 } else { dpi as f32 }
}

fn colorref_from_rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16))
}

fn create_edit_brush(dark: bool) -> HBRUSH {
    let color = if dark {
        colorref_from_rgb(38, 38, 42)
    } else {
        colorref_from_rgb(236, 236, 240)
    };
    unsafe { CreateSolidBrush(color) }
}

fn apply_win11_backdrop(hwnd: HWND, dark: bool) {
    let dark_val: i32 = i32::from(dark);
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            ptr::addr_of!(dark_val).cast(),
            std::mem::size_of::<i32>() as u32,
        )
    };
    let corner: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            ptr::addr_of!(corner).cast(),
            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        )
    };
    let backdrop = DWMSBT_TRANSIENTWINDOW;
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            ptr::addr_of!(backdrop).cast(),
            std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        )
    };
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) };
}

impl SharedState {
    fn locale(&self) -> Locale {
        Locale::resolve(self.config.language, self.system_is_spanish)
    }

    fn has_update_pill(&self) -> bool {
        matches!(
            self.update_state,
            UpdateUiState::Available(_) | UpdateUiState::Downloading { .. }
        )
    }

    fn available_update_version(&self) -> Option<&str> {
        match &self.update_state {
            UpdateUiState::Available(m) => Some(m.version.as_str()),
            UpdateUiState::Downloading { version, .. } => Some(version.as_str()),
            _ => None,
        }
    }

    fn layout(&self) -> ComputedLayout {
        compute_layout(
            self.view,
            &self.config,
            self.has_update_pill(),
            self.scroll_y,
        )
    }

    fn sync_tray(&mut self) {
        let loc = self.locale();
        let str_tbl = strings(loc);
        let vr_active = self.engine.is_active();
        let ver = self.available_update_version().map(str::to_owned);
        self.vr_active_flag.store(vr_active, Ordering::SeqCst);
        self.tray.sync(vr_active, ver.as_deref(), str_tbl);
    }

    fn sync_detector_config(&self) {
        self.detector_enabled
            .store(self.config.autostart_with_vr_games, Ordering::SeqCst);
        if let Ok(mut guard) = self.custom_vr_shared.lock() {
            *guard = self.config.custom_vr_executables.clone();
        }
    }

    fn refresh_telemetry(&mut self) {
        let wifi_blocked = matches!(
            self.engine.status(),
            vr_pulse_core::engine::EngineStatus::Active {
                wifi_scan_blocked: true,
                ..
            }
        );
        self.telemetry = self.telemetry_port.sample(wifi_blocked);
    }

    fn reload_config_if_modified(&mut self) {
        let path = config_file_path();
        let Ok(meta) = fs::metadata(&path) else {
            return;
        };
        let Ok(mtime) = meta.modified() else {
            return;
        };
        if self.config_mtime == Some(mtime) {
            return;
        }
        if let Ok(loaded) = load_or_create_config() {
            self.config = loaded;
            self.config_mtime = Some(mtime);
            self.sync_detector_config();
            self.sync_tray();
            append_log("hot-reloaded config.toml");
        }
    }

    fn save_config_now(&mut self) {
        if let Err(err) = save_config(&self.config) {
            append_log(&format!("save_config error: {err}"));
        } else if let Ok(meta) = fs::metadata(config_file_path()) {
            self.config_mtime = meta.modified().ok();
        }
        self.sync_detector_config();
    }

    fn position_and_resize(&mut self) {
        let layout = self.layout();
        let scale = dpi_scale(self.flyout_hwnd);
        let width_px = (layout.width * scale).round() as i32;
        let height_px = (layout.height * scale).round() as i32;

        let mut cursor = POINT::default();
        let _ = unsafe { GetCursorPos(&mut cursor) };
        let monitor = unsafe { MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST) };
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if unsafe { windows::Win32::Graphics::Gdi::GetMonitorInfoW(monitor, &mut mi) }
            .as_bool()
        {
            mi.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            }
        };

        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            ..Default::default()
        };
        let _ = unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut abd) };
        let margin = (12.0 * scale).round() as i32;

        let x = (work.right - width_px - margin).max(work.left + margin);
        let y = (work.bottom - height_px - margin).max(work.top + margin);

        let _ = unsafe {
            SetWindowPos(
                self.flyout_hwnd,
                HWND_TOPMOST,
                x,
                y,
                width_px,
                height_px,
                SWP_NOACTIVATE,
            )
        };
        self.sync_inline_edit_position(&layout, scale);
    }

    fn sync_inline_edit_position(&self, layout: &ComputedLayout, scale: f32) {
        if self.edit_hwnd.is_invalid() {
            return;
        }
        if self.view == ViewMode::Settings
            && self.inline_editing
            && let Some(rect) = layout.inline_input_rect
        {
            let x = ((rect.left + 8.0) * scale).round() as i32;
            let y = ((rect.top + 6.0) * scale).round() as i32;
            let w = ((rect.width() - 16.0) * scale).round() as i32;
            let h = ((rect.height() - 12.0) * scale).round() as i32;
            let _ = unsafe {
                SetWindowPos(
                    self.edit_hwnd,
                    HWND::default(),
                    x,
                    y,
                    w.max(40),
                    h.max(18),
                    SWP_NOZORDER,
                )
            };
            let _ = unsafe { ShowWindow(self.edit_hwnd, SW_SHOW) };
            let _ = unsafe { SetFocus(self.edit_hwnd) };
        } else {
            let _ = unsafe { ShowWindow(self.edit_hwnd, SW_HIDE) };
        }
    }

    fn show_flyout(&mut self, view: ViewMode) {
        self.reload_config_if_modified();
        self.palette = Palette::for_system();
        apply_win11_backdrop(self.flyout_hwnd, self.palette.dark);
        self.view = view;
        self.scroll_y = 0.0;
        self.hovered = None;
        self.inline_editing = false;
        self.refresh_telemetry();
        self.position_and_resize();
        let _ = unsafe { ShowWindow(self.flyout_hwnd, SW_SHOW) };
        let _ = unsafe { SetForegroundWindow(self.flyout_hwnd) };
        self.visible = true;
        self.invalidate();
    }

    fn hide_flyout(&mut self) {
        if !self.visible {
            return;
        }
        self.inline_editing = false;
        if !self.edit_hwnd.is_invalid() {
            let _ = unsafe { ShowWindow(self.edit_hwnd, SW_HIDE) };
        }
        let _ = unsafe { ShowWindow(self.flyout_hwnd, SW_HIDE) };
        self.visible = false;
        self.hovered = None;
        if let Some(r) = self.renderer.as_mut() {
            r.release_target();
        }
        trim_working_set();
    }

    fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(self.flyout_hwnd, None, false) };
    }

    fn toggle_vr_manual(&mut self) {
        if self.engine.is_active() {
            let result = {
                let ports = EnginePorts {
                    services: &self.services,
                    processes: &self.processes,
                    wlan: &self.wlan,
                    timer: &self.timer,
                    wsl: &self.wsl,
                    store: &self.store,
                    clock: &self.clock,
                    observer: &SilentObserver,
                };
                self.engine.deactivate(DeactivateReason::Manual, &ports)
            };
            match result {
                Ok(sum) => append_log(&format!(
                    "VR Mode deactivated manually (restored {} services, {} processes, {} warnings)",
                    sum.restored_services,
                    sum.relaunched_processes,
                    sum.warnings.len()
                )),
                Err(err) => append_log(&format!("VR deactivate error: {err}")),
            }
        } else {
            let cfg = self.config.clone();
            let result = {
                let ports = EnginePorts {
                    services: &self.services,
                    processes: &self.processes,
                    wlan: &self.wlan,
                    timer: &self.timer,
                    wsl: &self.wsl,
                    store: &self.store,
                    clock: &self.clock,
                    observer: &SilentObserver,
                };
                self.engine
                    .activate(&cfg, TriggerSource::Manual, None, &ports)
            };
            match result {
                Ok(sum) => append_log(&format!(
                    "VR Mode activated manually (paused={}, wifi_scan_blocked={}, timer_0.5ms={}, warnings={})",
                    sum.paused_count,
                    sum.wifi_scan_blocked,
                    sum.timer_half_ms,
                    sum.warnings.len()
                )),
                Err(err) => append_log(&format!("VR activate error: {err}")),
            }
        }
        self.refresh_telemetry();
        self.sync_tray();
        self.invalidate();
    }

    fn trigger_update_check(&mut self) {
        if matches!(
            self.update_state,
            UpdateUiState::Checking | UpdateUiState::Downloading { .. }
        ) {
            return;
        }
        self.update_state = UpdateUiState::Checking;
        self.invalidate();
        let tx = self.bg_tx.clone();
        let hwnd_raw = self.flyout_hwnd.0 as usize;
        thread::spawn(move || {
            let res = check_github_update(APP_VERSION).map_err(|err| err.to_string());
            let _ = tx.send(BgEvent::UpdateChecked(res));
            let _ = unsafe {
                PostMessageW(HWND(hwnd_raw as *mut _), WM_BG_EVENT, WPARAM(0), LPARAM(0))
            };
        });
    }

    fn start_update_download(&mut self, manifest: UpdateManifest) {
        let version = manifest.version.clone();
        self.update_state = UpdateUiState::Downloading {
            version: version.clone(),
            percent: 0,
        };
        self.invalidate();
        let tx = self.bg_tx.clone();
        let hwnd_raw = self.flyout_hwnd.0 as usize;
        thread::spawn(move || {
            let mut last_pct = 0u8;
            let result = download_and_verify_installer(&manifest, |done, total| {
                if let Some(ratio) = done.saturating_mul(100).checked_div(total) {
                    let pct = ratio.min(100) as u8;
                    if pct >= last_pct.saturating_add(4) || pct == 100 {
                        last_pct = pct;
                        let _ = tx.send(BgEvent::UpdateProgress {
                            version: version.clone(),
                            percent: pct,
                        });
                        let _ = unsafe {
                            PostMessageW(
                                HWND(hwnd_raw as *mut _),
                                WM_BG_EVENT,
                                WPARAM(0),
                                LPARAM(0),
                            )
                        };
                    }
                }
            })
            .map_err(|err| err.to_string());
            let _ = tx.send(BgEvent::UpdateReady(result));
            let _ = unsafe {
                PostMessageW(HWND(hwnd_raw as *mut _), WM_BG_EVENT, WPARAM(0), LPARAM(0))
            };
        });
    }

    fn handle_action(&mut self, action: HitAction) {
        match action {
            HitAction::OpenSettings => {
                self.view = ViewMode::Settings;
                self.scroll_y = 0.0;
                self.hovered = None;
                self.inline_editing = false;
                self.position_and_resize();
                self.invalidate();
            }
            HitAction::BackToMain => {
                self.view = ViewMode::Main;
                self.scroll_y = 0.0;
                self.hovered = None;
                self.inline_editing = false;
                self.position_and_resize();
                self.invalidate();
            }
            HitAction::TriggerUpdate => {
                if let UpdateUiState::Available(manifest) = self.update_state.clone() {
                    self.start_update_download(manifest);
                }
            }
            HitAction::ToggleVrMode => self.toggle_vr_manual(),
            HitAction::ToggleAutostartWindows => {
                let target = !self.config.autostart_with_windows;
                match self.autostart.set_enabled(target) {
                    Ok(()) => {
                        self.config.autostart_with_windows = target;
                        self.save_config_now();
                    }
                    Err(err) => append_log(&format!("autostart toggle error: {err}")),
                }
                self.invalidate();
            }
            HitAction::ToggleAutostartVr => {
                self.config.autostart_with_vr_games = !self.config.autostart_with_vr_games;
                self.save_config_now();
                self.invalidate();
            }
            HitAction::ToggleWifiScan => {
                self.config.wifi_disable_bg_scan = !self.config.wifi_disable_bg_scan;
                self.config.wifi_media_streaming_mode = self.config.wifi_disable_bg_scan;
                self.save_config_now();
                self.invalidate();
            }
            HitAction::ToggleTimerHalfMs => {
                self.config.timer_half_ms_enabled = !self.config.timer_half_ms_enabled;
                self.save_config_now();
                self.invalidate();
            }
            HitAction::ToggleHighPriority => {
                self.config.boost_vr_priority = !self.config.boost_vr_priority;
                self.save_config_now();
                self.invalidate();
            }
            HitAction::ToggleWslShutdown => {
                self.config.shutdown_wsl_on_vr = !self.config.shutdown_wsl_on_vr;
                self.save_config_now();
                self.invalidate();
            }
            HitAction::ToggleService(idx) => {
                if let Some(item) = self.config.services.get_mut(idx) {
                    item.enabled = !item.enabled;
                    self.save_config_now();
                    self.invalidate();
                }
            }
            HitAction::ToggleProcess(idx) => {
                if let Some(item) = self.config.processes.get_mut(idx) {
                    item.enabled = !item.enabled;
                    self.save_config_now();
                    self.invalidate();
                }
            }
            HitAction::FocusInlineAdd => {
                self.inline_editing = true;
                let layout = self.layout();
                let scale = dpi_scale(self.flyout_hwnd);
                self.sync_inline_edit_position(&layout, scale);
                self.invalidate();
            }
            HitAction::CycleHysteresis => {
                self.config.cycle_hysteresis();
                self.save_config_now();
                self.invalidate();
            }
            HitAction::CycleLanguage => {
                self.config.language = self.config.language.next();
                self.save_config_now();
                self.sync_tray();
                self.invalidate();
            }
            HitAction::CheckUpdatesManual => {
                if let UpdateUiState::Available(manifest) = self.update_state.clone() {
                    self.start_update_download(manifest);
                } else {
                    self.trigger_update_check();
                }
            }
            HitAction::OpenConfigToml => {
                let _ = save_config(&self.config);
                let _ = open_path_in_default_app(&config_file_path());
                self.hide_flyout();
            }
            HitAction::EmergencyRestore => {
                let ports = EnginePorts {
                    services: &self.services,
                    processes: &self.processes,
                    wlan: &self.wlan,
                    timer: &self.timer,
                    wsl: &self.wsl,
                    store: &self.store,
                    clock: &self.clock,
                    observer: &SilentObserver,
                };
                let _ = self
                    .engine
                    .deactivate(DeactivateReason::EmergencyRestore, &ports);
                self.refresh_telemetry();
                self.sync_tray();
                self.invalidate();
                append_log("emergency system restore executed");
            }
            HitAction::OpenLogs => {
                append_log("opened log file from settings");
                let _ = open_path_in_default_app(&log_file_path());
                self.hide_flyout();
            }
        }
    }

    fn commit_inline_entry(&mut self) {
        if self.edit_hwnd.is_invalid() {
            return;
        }
        let mut buf = [0u16; 256];
        let len = unsafe { GetWindowTextW(self.edit_hwnd, &mut buf) } as usize;
        let text = String::from_utf16_lossy(&buf[..len.min(buf.len())]);
        let empty = to_wide_null("");
        let _ = unsafe { SetWindowTextW(self.edit_hwnd, PCWSTR(empty.as_ptr())) };
        self.inline_editing = false;
        let _ = unsafe { ShowWindow(self.edit_hwnd, SW_HIDE) };
        let _ = unsafe { SetFocus(self.flyout_hwnd) };

        if !text.trim().is_empty() {
            match self.config.add_inline_entry(&text) {
                Ok(added) => {
                    append_log(&format!("added inline target: {added:?}"));
                    self.save_config_now();
                    self.position_and_resize();
                }
                Err(err) => append_log(&format!("inline add rejected: {err}")),
            }
        }
        self.invalidate();
    }

    fn process_bg_events(&mut self) {
        while let Ok(ev) = self.bg_rx.try_recv() {
            match ev {
                BgEvent::VrDetected(detected) => {
                    let cfg = self.config.clone();
                    let changed = {
                        let ports = EnginePorts {
                            services: &self.services,
                            processes: &self.processes,
                            wlan: &self.wlan,
                            timer: &self.timer,
                            wsl: &self.wsl,
                            store: &self.store,
                            clock: &self.clock,
                            observer: &SilentObserver,
                        };
                        self.engine
                            .on_vr_detection_tick(&cfg, detected, &ports)
                            .unwrap_or(false)
                    };
                    if changed {
                        self.refresh_telemetry();
                        self.sync_tray();
                        if self.visible {
                            self.invalidate();
                        }
                    }
                }
                BgEvent::UpdateChecked(Ok(UpdateAvailability::Available(manifest))) => {
                    append_log(&format!("update available: v{}", manifest.version));
                    self.update_state = UpdateUiState::Available(manifest);
                    self.sync_tray();
                    if self.visible {
                        self.invalidate();
                    }
                }
                BgEvent::UpdateChecked(Ok(UpdateAvailability::UpToDate)) => {
                    self.update_state = UpdateUiState::UpToDate;
                    self.sync_tray();
                    if self.visible {
                        self.invalidate();
                    }
                }
                BgEvent::UpdateChecked(Err(msg)) => {
                    append_log(&format!("update check failed: {msg}"));
                    if self.update_state == UpdateUiState::Checking {
                        self.update_state = UpdateUiState::Error(msg);
                    }
                    if self.visible {
                        self.invalidate();
                    }
                }
                BgEvent::UpdateProgress { version, percent } => {
                    self.update_state = UpdateUiState::Downloading { version, percent };
                    if self.visible {
                        self.invalidate();
                    }
                }
                BgEvent::UpdateReady(Ok(installer_path)) => {
                    append_log(&format!(
                        "verified update installer ready: {}",
                        installer_path.display()
                    ));
                    if self.engine.is_active() {
                        let ports = EnginePorts {
                            services: &self.services,
                            processes: &self.processes,
                            wlan: &self.wlan,
                            timer: &self.timer,
                            wsl: &self.wsl,
                            store: &self.store,
                            clock: &self.clock,
                            observer: &SilentObserver,
                        };
                        let _ = self
                            .engine
                            .deactivate(DeactivateReason::UpdateInstall, &ports);
                    }
                    match launch_silent_installer_upgrade(&installer_path) {
                        Ok(()) => {
                            self.stop_threads.store(true, Ordering::SeqCst);
                            unsafe { PostQuitMessage(0) };
                        }
                        Err(err) => {
                            append_log(&format!("installer launch error: {err}"));
                            self.update_state = UpdateUiState::Error(err.to_string());
                            self.invalidate();
                        }
                    }
                }
                BgEvent::UpdateReady(Err(msg)) => {
                    append_log(&format!("update download/verify failed: {msg}"));
                    self.update_state = UpdateUiState::Error(msg);
                    if self.visible {
                        self.invalidate();
                    }
                }
            }
        }
    }

    fn shutdown_cleanly(&mut self) {
        self.stop_threads.store(true, Ordering::SeqCst);
        if self.engine.is_active() {
            let ports = EnginePorts {
                services: &self.services,
                processes: &self.processes,
                wlan: &self.wlan,
                timer: &self.timer,
                wsl: &self.wsl,
                store: &self.store,
                clock: &self.clock,
                observer: &SilentObserver,
            };
            let _ = self.engine.deactivate(DeactivateReason::AppExit, &ports);
        }
        if !self.edit_font.is_invalid() {
            let _ = unsafe { DeleteObject(self.edit_font) };
        }
        if !self.edit_bg_brush.is_invalid() {
            let _ = unsafe { DeleteObject(self.edit_bg_brush) };
        }
    }
}

fn capture_window_bmp(hwnd: HWND, out_path: &Path) -> bool {
    let mut rect = RECT::default();
    if unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rect) }.is_err() {
        return false;
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width <= 0 || height <= 0 {
        return false;
    }
    let screen_dc = unsafe { GetDC(HWND::default()) };
    let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
    let bmp = unsafe { CreateCompatibleBitmap(screen_dc, width, height) };
    let old = unsafe { SelectObject(mem_dc, bmp) };
    let printed = unsafe {
        PrintWindow(
            hwnd,
            mem_dc,
            windows::Win32::Storage::Xps::PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT),
        )
    }
    .as_bool();

    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let stride = (width as usize) * 4;
    let img_bytes = stride * (height as usize);
    let mut pixels = vec![0u8; img_bytes];
    let lines = unsafe {
        GetDIBits(
            mem_dc,
            bmp,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };

    let _ = unsafe { SelectObject(mem_dc, old) };
    let _ = unsafe { DeleteObject(bmp) };
    let _ = unsafe { DeleteDC(mem_dc) };
    let _ = unsafe { ReleaseDC(HWND::default(), screen_dc) };

    if !printed || lines == 0 {
        return false;
    }

    let file_size = 54u32 + (img_bytes as u32);
    let mut out = Vec::with_capacity(file_size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(img_bytes as u32).to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&pixels);
    fs::write(out_path, out).is_ok()
}

unsafe extern "system" fn edit_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_KEYDOWN {
        let vk = wparam.0 as u16;
        if vk == VK_RETURN.0 {
            APP_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut()
                    && let Some(state) = guard.as_mut()
                {
                    state.commit_inline_entry();
                }
            });
            return LRESULT(0);
        }
        if vk == VK_ESCAPE.0 {
            APP_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut()
                    && let Some(state) = guard.as_mut()
                {
                    state.inline_editing = false;
                    let _ = unsafe { ShowWindow(state.edit_hwnd, SW_HIDE) };
                    let _ = unsafe { SetFocus(state.flyout_hwnd) };
                    state.invalidate();
                }
            });
            return LRESULT(0);
        }
    }
    let orig = ORIG_EDIT_PROC.with(|cell| *cell.borrow());
    unsafe { CallWindowProcW(orig, hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn flyout_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let show_msg = APP_STATE.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.show_msg_id))
            .unwrap_or(0)
    });
    if show_msg != 0 && msg == show_msg {
        APP_STATE.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut()
                && let Some(state) = guard.as_mut()
            {
                state.show_flyout(ViewMode::Main);
            }
        });
        return LRESULT(0);
    }

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_CTLCOLOREDIT => APP_STATE.with(|cell| {
            if let Ok(guard) = cell.try_borrow()
                && let Some(state) = guard.as_ref()
            {
                let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut _);
                let (fg, bg) = if state.palette.dark {
                    (
                        colorref_from_rgb(244, 244, 246),
                        colorref_from_rgb(38, 38, 42),
                    )
                } else {
                    (
                        colorref_from_rgb(24, 24, 28),
                        colorref_from_rgb(236, 236, 240),
                    )
                };
                unsafe {
                    SetTextColor(hdc, fg);
                    SetBkColor(hdc, bg);
                }
                return LRESULT(state.edit_bg_brush.0 as isize);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = unsafe { BeginPaint(hwnd, &mut ps) };
            APP_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut()
                    && let Some(state) = guard.as_mut()
                {
                    let mut rc = RECT::default();
                    let _ = unsafe {
                        windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc)
                    };
                    let width_px = (rc.right - rc.left).max(1) as u32;
                    let height_px = (rc.bottom - rc.top).max(1) as u32;
                    let dpi = current_dpi(hwnd);
                    let layout = state.layout();
                    let loc = state.locale();
                    let str_tbl = strings(loc);
                    let vm = RenderViewModel {
                        layout: &layout,
                        palette: state.palette,
                        strings: str_tbl,
                        locale: loc,
                        config: &state.config,
                        engine_status: state.engine.status(),
                        telemetry: &state.telemetry,
                        update_state: &state.update_state,
                        hovered: state.hovered,
                        inline_editing: state.inline_editing,
                        scroll_y: state.scroll_y,
                    };
                    if state.renderer.is_none() {
                        state.renderer = FlyoutRenderer::new().ok();
                    }
                    if let Some(renderer) = state.renderer.as_mut() {
                        let _ = renderer.paint(hwnd, width_px, height_px, dpi, &vm);
                    }
                }
            });
            let _ = unsafe { EndPaint(hwnd, &ps) };
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = unsafe { TrackMouseEvent(&mut tme) };
            APP_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut()
                    && let Some(state) = guard.as_mut()
                {
                    let scale = dpi_scale(hwnd);
                    let x = f32::from(loword_i16(lparam)) / scale;
                    let y = f32::from(hiword_i16(lparam)) / scale;
                    let layout = state.layout();
                    let hit = hit_test(&layout, x, y);
                    if state.hovered != hit {
                        state.hovered = hit;
                        state.invalidate();
                    }
                }
            });
            LRESULT(0)
        }
        0x02A3 => {
            APP_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut()
                    && let Some(state) = guard.as_mut()
                    && state.hovered.is_some()
                {
                    state.hovered = None;
                    state.invalidate();
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            APP_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut()
                    && let Some(state) = guard.as_mut()
                {
                    let scale = dpi_scale(hwnd);
                    let x = f32::from(loword_i16(lparam)) / scale;
                    let y = f32::from(hiword_i16(lparam)) / scale;
                    let layout = state.layout();
                    if let Some(action) = hit_test(&layout, x, y) {
                        if action != HitAction::FocusInlineAdd && state.inline_editing {
                            state.inline_editing = false;
                            let _ = unsafe { ShowWindow(state.edit_hwnd, SW_HIDE) };
                        }
                        state.handle_action(action);
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            APP_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut()
                    && let Some(state) = guard.as_mut()
                    && state.view == ViewMode::Settings
                {
                    let delta = ((wparam.0 >> 16) as i16) as f32;
                    let layout = state.layout();
                    let max_scroll = (layout.content_height - SETTINGS_MAX_HEIGHT_DIP).max(0.0);
                    state.scroll_y = (state.scroll_y - delta * 0.25).clamp(0.0, max_scroll);
                    let updated = state.layout();
                    let scale = dpi_scale(hwnd);
                    state.sync_inline_edit_position(&updated, scale);
                    state.invalidate();
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if (wparam.0 as u16) == VK_ESCAPE.0 {
                APP_STATE.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(state) = guard.as_mut()
                    {
                        if state.view == ViewMode::Settings {
                            state.handle_action(HitAction::BackToMain);
                        } else {
                            state.hide_flyout();
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let active_state = (wparam.0 & 0xFFFF) as u32;
            if active_state == WA_INACTIVE {
                APP_STATE.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(state) = guard.as_mut()
                    {
                        let focused = unsafe { GetFocus() };
                        if focused != state.edit_hwnd && state.verify_dir.is_none() {
                            state.hide_flyout();
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_TRAY_CALLBACK => {
            let event = (lparam.0 & 0xFFFF) as u32;
            if event == WM_LBUTTONUP || event == NIN_SELECT {
                APP_STATE.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(state) = guard.as_mut()
                    {
                        if state.visible {
                            state.hide_flyout();
                        } else {
                            state.show_flyout(ViewMode::Main);
                        }
                    }
                });
            } else if event == WM_RBUTTONUP || event == 0x007B {
                let cmd = APP_STATE.with(|cell| {
                    cell.try_borrow().ok().and_then(|g| {
                        g.as_ref()
                            .and_then(|s| s.tray.show_context_menu(strings(s.locale())))
                    })
                });
                if let Some(cmd_id) = cmd {
                    APP_STATE.with(|cell| {
                        if let Ok(mut guard) = cell.try_borrow_mut()
                            && let Some(state) = guard.as_mut()
                        {
                            match cmd_id {
                                MENU_ID_TOGGLE_VR => state.toggle_vr_manual(),
                                MENU_ID_SETTINGS => state.show_flyout(ViewMode::Settings),
                                MENU_ID_RESTORE => state.handle_action(HitAction::EmergencyRestore),
                                MENU_ID_QUIT => {
                                    state.shutdown_cleanly();
                                    unsafe { PostQuitMessage(0) };
                                }
                                _ => {}
                            }
                        }
                    });
                }
            }
            LRESULT(0)
        }
        WM_BG_EVENT => {
            APP_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut()
                    && let Some(state) = guard.as_mut()
                {
                    state.process_bg_events();
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_REFRESH_ID {
                APP_STATE.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(state) = guard.as_mut()
                        && state.visible
                    {
                        state.reload_config_if_modified();
                        state.refresh_telemetry();
                        state.invalidate();
                    }
                });
            }
            LRESULT(0)
        }
        WM_VERIFY_STEP => {
            APP_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut()
                    && let Some(state) = guard.as_mut()
                    && let Some(dir) = state.verify_dir.clone()
                {
                    match state.verify_phase {
                        0 => {
                            let _ = fs::create_dir_all(&dir);
                            state.update_state = UpdateUiState::Available(UpdateManifest {
                                version: "0.2.0".to_owned(),
                                tag: "v0.2.0".to_owned(),
                                installer_url: "https://github.com/moracabanas/vr-pulse/releases/download/v0.2.0/vr-pulse-setup-x64.exe".to_owned(),
                                installer_sha256: "0".repeat(64),
                                published_at: "2026-12-30T05:00:00Z".to_owned(),
                                notes_es: None,
                                notes_en: None,
                            });
                            state.show_flyout(ViewMode::Main);
                            state.verify_phase = 1;
                            let hwnd_raw = state.flyout_hwnd.0 as usize;
                            thread::spawn(move || {
                                thread::sleep(Duration::from_millis(400));
                                let _ = unsafe {
                                    PostMessageW(
                                        HWND(hwnd_raw as *mut _),
                                        WM_VERIFY_STEP,
                                        WPARAM(0),
                                        LPARAM(0),
                                    )
                                };
                            });
                        }
                        1 => {
                            let _ = capture_window_bmp(state.flyout_hwnd, &dir.join("flyout_main.bmp"));
                            state.show_flyout(ViewMode::Settings);
                            state.verify_phase = 2;
                            let hwnd_raw = state.flyout_hwnd.0 as usize;
                            thread::spawn(move || {
                                thread::sleep(Duration::from_millis(400));
                                let _ = unsafe {
                                    PostMessageW(
                                        HWND(hwnd_raw as *mut _),
                                        WM_VERIFY_STEP,
                                        WPARAM(0),
                                        LPARAM(0),
                                    )
                                };
                            });
                        }
                        _ => {
                            let _ = capture_window_bmp(state.flyout_hwnd, &dir.join("flyout_settings.bmp"));
                            state.shutdown_cleanly();
                            unsafe { PostQuitMessage(0) };
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            APP_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut()
                    && let Some(state) = guard.as_mut()
                {
                    state.palette = Palette::for_system();
                    apply_win11_backdrop(hwnd, state.palette.dark);
                    if !state.edit_bg_brush.is_invalid() {
                        let _ = unsafe { DeleteObject(state.edit_bg_brush) };
                    }
                    state.edit_bg_brush = create_edit_brush(state.palette.dark);
                    state.sync_tray();
                    if state.visible {
                        state.invalidate();
                    }
                }
            });
            LRESULT(0)
        }
        WM_DPICHANGED => {
            APP_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut()
                    && let Some(state) = guard.as_mut()
                    && state.visible
                {
                    state.position_and_resize();
                    state.invalidate();
                }
            });
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION | WM_CLOSE => {
            APP_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut()
                    && let Some(state) = guard.as_mut()
                {
                    state.shutdown_cleanly();
                }
            });
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub fn run_app(verify_capture_dir: Option<PathBuf>) -> Result<(), String> {
    let hinstance = unsafe { GetModuleHandleW(None) }
        .map_err(|err| format!("GetModuleHandleW failed: {err}"))?;
    let show_msg_id = unsafe { RegisterWindowMessageW(w!("VRPulseActivateFlyout")) };

    let class_name = w!("VRPulseFlyoutWindow");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(flyout_wnd_proc),
        hInstance: hinstance.into(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe { RegisterClassExW(&wc) };

    let flyout_hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name,
            w!("VR Pulse"),
            WS_POPUP | WS_CLIPSIBLINGS,
            0,
            0,
            FLYOUT_WIDTH_DIP as i32,
            214,
            HWND::default(),
            None,
            hinstance,
            None,
        )
    }
    .map_err(|err| format!("CreateWindowExW flyout failed: {err}"))?;

    let palette = Palette::for_system();
    apply_win11_backdrop(flyout_hwnd, palette.dark);

    let edit_hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("EDIT"),
            w!(""),
            WS_CHILD | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            16,
            16,
            240,
            20,
            flyout_hwnd,
            None,
            hinstance,
            None,
        )
    }
    .unwrap_or_default();

    let edit_font = unsafe {
        CreateFontW(
            -13,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            w!("Segoe UI Variable Text"),
        )
    };
    let edit_bg_brush = create_edit_brush(palette.dark);

    if !edit_hwnd.is_invalid() {
        unsafe {
            let _ = SendMessageW(
                edit_hwnd,
                WM_SETFONT,
                WPARAM(edit_font.0 as usize),
                LPARAM(1),
            );
            let prev = SetWindowLongPtrW(
                edit_hwnd,
                GWLP_WNDPROC,
                edit_subclass_proc as *const () as isize,
            );
            let prev_proc: WNDPROC = std::mem::transmute(prev);
            ORIG_EDIT_PROC.with(|cell| {
                *cell.borrow_mut() = prev_proc;
            });
            let _ = GetWindowLongPtrW(edit_hwnd, GWLP_WNDPROC);
        }
    }

    let mut config = load_or_create_config().unwrap_or_default();
    let config_mtime = fs::metadata(config_file_path())
        .ok()
        .and_then(|m| m.modified().ok());

    let autostart = WinAutostartAdapter;
    if let Ok(actual_autostart) = autostart.is_enabled() {
        config.autostart_with_windows = actual_autostart;
    }

    let (bg_tx, bg_rx) = mpsc::channel::<BgEvent>();
    let detector_enabled = Arc::new(AtomicBool::new(config.autostart_with_vr_games));
    let vr_active_flag = Arc::new(AtomicBool::new(false));
    let custom_vr_shared = Arc::new(Mutex::new(config.custom_vr_executables.clone()));
    let stop_threads = Arc::new(AtomicBool::new(false));

    let mut state = SharedState {
        config,
        engine: VrSessionEngine::new(),
        telemetry: TelemetrySnapshot::default(),
        update_state: UpdateUiState::Idle,
        view: ViewMode::Main,
        hovered: None,
        scroll_y: 0.0,
        visible: false,
        inline_editing: false,
        config_mtime,
        palette,
        system_is_spanish: detect_system_is_spanish(),
        renderer: None,
        tray: TrayController::new(flyout_hwnd),
        flyout_hwnd,
        edit_hwnd,
        edit_font,
        edit_bg_brush,
        bg_rx,
        bg_tx: bg_tx.clone(),
        detector_enabled: Arc::clone(&detector_enabled),
        vr_active_flag: Arc::clone(&vr_active_flag),
        custom_vr_shared: Arc::clone(&custom_vr_shared),
        stop_threads: Arc::clone(&stop_threads),
        services: WinServiceAdapter,
        processes: WinProcessAdapter,
        wlan: WinWlanAdapter::new(),
        timer: WinTimerAdapter::new(),
        wsl: WinWslAdapter,
        autostart,
        store: FileStateStore::default(),
        telemetry_port: WinTelemetryAdapter,
        clock: SystemClock,
        show_msg_id,
        verify_dir: verify_capture_dir.clone(),
        verify_phase: 0,
    };

    {
        let recovered = {
            let ports = EnginePorts {
                services: &state.services,
                processes: &state.processes,
                wlan: &state.wlan,
                timer: &state.timer,
                wsl: &state.wsl,
                store: &state.store,
                clock: &state.clock,
                observer: &SilentObserver,
            };
            state.engine.recover_orphaned_snapshot(&ports)
        };
        if let Ok(Some(sum)) = recovered {
            append_log(&format!(
                "recovered orphaned VR snapshot on startup (restored {} services)",
                sum.restored_services
            ));
        }
    }

    state.refresh_telemetry();
    state.sync_tray();
    trim_working_set();

    let hwnd_raw = flyout_hwnd.0 as usize;
    let check_updates_auto =
        state.config.check_updates_automatically && verify_capture_dir.is_none();

    APP_STATE.with(|cell| {
        *cell.borrow_mut() = Some(state);
    });

    if verify_capture_dir.is_none() {
        let det_tx = bg_tx.clone();
        let det_enabled = Arc::clone(&detector_enabled);
        let det_custom = Arc::clone(&custom_vr_shared);
        let det_stop = Arc::clone(&stop_threads);
        thread::spawn(move || {
            let detector = HybridVrDetector::default();
            while !det_stop.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_secs(2));
                if det_stop.load(Ordering::SeqCst) {
                    break;
                }
                if !det_enabled.load(Ordering::SeqCst) {
                    continue;
                }
                let custom_list = det_custom.lock().map(|g| g.clone()).unwrap_or_default();
                let found = detector.detect_active_session(&custom_list);
                let _ = det_tx.send(BgEvent::VrDetected(found));
                let _ = unsafe {
                    PostMessageW(HWND(hwnd_raw as *mut _), WM_BG_EVENT, WPARAM(0), LPARAM(0))
                };
            }
        });

        if check_updates_auto {
            let upd_tx = bg_tx;
            let upd_vr = Arc::clone(&vr_active_flag);
            let upd_stop = Arc::clone(&stop_threads);
            thread::spawn(move || {
                let mut next_check = Instant::now() + Duration::from_secs(15);
                while !upd_stop.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_secs(2));
                    if upd_stop.load(Ordering::SeqCst) {
                        break;
                    }
                    if Instant::now() >= next_check && !upd_vr.load(Ordering::SeqCst) {
                        let res = check_github_update(APP_VERSION).map_err(|err| err.to_string());
                        let _ = upd_tx.send(BgEvent::UpdateChecked(res));
                        let _ = unsafe {
                            PostMessageW(
                                HWND(hwnd_raw as *mut _),
                                WM_BG_EVENT,
                                WPARAM(0),
                                LPARAM(0),
                            )
                        };
                        next_check = Instant::now() + Duration::from_secs(6 * 3600);
                    }
                }
            });
        }
    } else {
        let _ = unsafe { PostMessageW(flyout_hwnd, WM_VERIFY_STEP, WPARAM(0), LPARAM(0)) };
    }

    let _ = unsafe { SetTimer(flyout_hwnd, TIMER_REFRESH_ID, 2500, None) };

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) }.as_bool() {
        let _ = unsafe { TranslateMessage(&msg) };
        unsafe { DispatchMessageW(&msg) };
    }

    APP_STATE.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut()
            && let Some(mut st) = guard.take()
        {
            st.shutdown_cleanly();
        }
    });
    let _ = unsafe { DestroyWindow(flyout_hwnd) };
    Ok(())
}
