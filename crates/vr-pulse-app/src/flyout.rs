use crate::edit_control::{self, EditLook};
use crate::layout::{FLYOUT_WIDTH_DIP, MAIN_VIEW_HEIGHT_DIP, ViewMode};
use crate::live_host::LiveHost;
use crate::placement::{corner_box, window_dpi, window_scale};
use crate::session::SessionHandle;
use crate::state::{Effect, FlyoutState};
use crate::theme::Palette;
use crate::tray::{
    MENU_ID_QUIT, MENU_ID_RESTORE, MENU_ID_SETTINGS, MENU_ID_TOGGLE_VR, WM_TRAY_CALLBACK,
    show_context_menu,
};
use std::cell::{Cell, RefCell};
use std::ptr;
use std::sync::Arc;
use vr_pulse_win::paths::detect_system_is_spanish;
use vr_pulse_win::telemetry::trim_working_set;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U;
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, HDC, InvalidateRect, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::Shell::NIN_SELECT;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EN_CHANGE, GetClientRect,
    GetMessageTime, GetMessageW, HWND_TOPMOST, IDC_ARROW, KillTimer, LoadCursorW, MSG,
    PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SW_HIDE, SW_SHOW,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow,
    TranslateMessage, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CONTEXTMENU,
    WM_CTLCOLOREDIT, WM_DPICHANGED, WM_ENDSESSION, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_QUERYENDSESSION, WM_RBUTTONUP, WM_SETTINGCHANGE,
    WM_TIMER, WNDCLASSEXW, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};
use windows::core::w;

const WM_BG_EVENT: u32 = WM_APP + 2;
const WM_EDIT_KEY: u32 = WM_APP + 3;
const WM_EDIT_CHANGED: u32 = WM_APP + 4;
const TIMER_REFRESH_ID: usize = 101;
const TIMER_ANIMATION_ID: usize = 102;
const REFRESH_INTERVAL_MS: u32 = 2500;
const FRAME_INTERVAL_MS: u32 = 15;
const DWMSBT_TRANSIENTWINDOW: DWM_SYSTEMBACKDROP_TYPE = DWM_SYSTEMBACKDROP_TYPE(3);

#[derive(Clone, Copy)]
pub struct Windows {
    pub flyout: HWND,
    pub edit: HWND,
}

thread_local! {
    static STATE: RefCell<Option<FlyoutState>> = const { RefCell::new(None) };
    static WINDOWS: Cell<Option<Windows>> = const { Cell::new(None) };
    static EXIT_SESSION: RefCell<Option<Arc<SessionHandle>>> = const { RefCell::new(None) };
    static SHOW_MESSAGE: Cell<u32> = const { Cell::new(0) };
}

#[derive(Debug, PartialEq, Eq)]
enum Access<R> {
    Done(R),
    Busy,
    Missing,
}

fn access_state<R>(run: impl FnOnce(&mut FlyoutState) -> R) -> Access<R> {
    let (result, effects) = {
        let outcome = STATE.with(|cell| {
            let Ok(mut guard) = cell.try_borrow_mut() else {
                return Access::Busy;
            };
            match guard.as_mut() {
                Some(state) => {
                    let result = run(state);
                    Access::Done((result, std::mem::take(&mut state.effects)))
                }
                None => Access::Missing,
            }
        });
        match outcome {
            Access::Done(done) => done,
            Access::Busy => return Access::Busy,
            Access::Missing => return Access::Missing,
        }
    };
    for effect in effects {
        run_effect(effect);
    }
    Access::Done(result)
}

pub fn with_state<R>(run: impl FnOnce(&mut FlyoutState) -> R) -> Option<R> {
    match access_state(run) {
        Access::Done(result) => Some(result),
        Access::Busy | Access::Missing => None,
    }
}

pub fn install_state(state: Option<FlyoutState>) -> Option<FlyoutState> {
    STATE.with(|cell| {
        cell.try_borrow_mut()
            .ok()
            .and_then(|mut guard| std::mem::replace(&mut *guard, state))
    })
}

fn run_effect(effect: Effect) {
    let Some(Windows { flyout, edit }) = WINDOWS.get() else {
        return;
    };
    match effect {
        Effect::Place => {
            if let Some(target) = with_state(|state| {
                let layout = state.layout();
                corner_box(state.screen(), layout.width, layout.height)
            }) {
                let _ = unsafe {
                    SetWindowPos(
                        flyout,
                        HWND_TOPMOST,
                        target.x,
                        target.y,
                        target.width,
                        target.height,
                        SWP_NOACTIVATE,
                    )
                };
            }
        }
        Effect::Show => {
            let Some((live, dark)) = with_state(|state| (state.host.is_some(), state.palette.dark))
            else {
                return;
            };
            apply_backdrop(flyout, dark);
            unsafe {
                if live {
                    let _ = ShowWindow(flyout, SW_SHOW);
                    let _ = SetForegroundWindow(flyout);
                } else {
                    let _ = ShowWindow(flyout, SW_SHOWNOACTIVATE);
                }
            }
        }
        Effect::Hide => {
            let _ = unsafe { ShowWindow(flyout, SW_HIDE) };
        }
        Effect::Focus => {
            let target = with_state(|state| {
                (state.visible && state.host.is_some()).then(|| {
                    if state.view() == ViewMode::PauseList {
                        edit
                    } else {
                        flyout
                    }
                })
            });
            if let Some(Some(target)) = target {
                let _ = unsafe { SetFocus(target) };
            }
        }
        Effect::SyncEdit => sync_edit(flyout, edit),
        Effect::SetEditText(text) => {
            if edit_control::text(edit) != text {
                edit_control::set_text(edit, &text);
            }
        }
        Effect::Repaint => {
            let _ = unsafe { InvalidateRect(flyout, None, false) };
        }
        Effect::StartAnimation => {
            unsafe { SetTimer(flyout, TIMER_ANIMATION_ID, FRAME_INTERVAL_MS, None) };
        }
        Effect::StopAnimation => {
            let _ = unsafe { KillTimer(flyout, TIMER_ANIMATION_ID) };
        }
        Effect::TrimMemory => trim_working_set(),
        Effect::QuitLoop => unsafe { PostQuitMessage(0) },
    }
}

fn sync_edit(flyout: HWND, edit: HWND) {
    let Some((field, look)) = with_state(|state| {
        let field = state.visible.then(|| state.layout().search_rect).flatten();
        let look = EditLook {
            text: edit_control::colorref(state.palette.text_primary),
            background: edit_control::colorref(state.palette.input_bg),
            placeholder_color: edit_control::colorref(state.palette.text_muted),
            placeholder: state.strings().search_placeholder.encode_utf16().collect(),
        };
        (field, look)
    }) else {
        return;
    };
    match field {
        Some(field) => {
            edit_control::set_look(edit, look);
            edit_control::place(edit, field, window_scale(flyout));
        }
        None => edit_control::hide(edit),
    }
}

fn set_dwm_attribute<T>(
    hwnd: HWND,
    attribute: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE,
    value: &T,
) {
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            attribute,
            ptr::from_ref(value).cast(),
            std::mem::size_of::<T>() as u32,
        )
    };
}

fn apply_backdrop(hwnd: HWND, dark: bool) {
    set_dwm_attribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &i32::from(dark));
    let corner: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
    set_dwm_attribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner);
    set_dwm_attribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &DWMSBT_TRANSIENTWINDOW);
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) };
}

fn low_word(value: usize) -> u32 {
    (value & 0xFFFF) as u32
}

fn high_word_signed(value: usize) -> i16 {
    ((value >> 16) & 0xFFFF) as i16
}

fn mouse_dip(hwnd: HWND, lparam: LPARAM) -> (f32, f32) {
    let scale = window_scale(hwnd);
    (
        f32::from(low_word(lparam.0 as usize) as i16) / scale,
        f32::from(high_word_signed(lparam.0 as usize)) / scale,
    )
}

fn paint(hwnd: HWND) {
    let mut paint = PAINTSTRUCT::default();
    let mut client = RECT::default();
    unsafe {
        let _ = BeginPaint(hwnd, &mut paint);
        let _ = GetClientRect(hwnd, &mut client);
    }
    let size = D2D_SIZE_U {
        width: (client.right - client.left).max(1) as u32,
        height: (client.bottom - client.top).max(1) as u32,
    };
    let access = access_state(|state| state.paint(hwnd, size, window_dpi(hwnd)));
    unsafe {
        let _ = EndPaint(hwnd, &paint);
        if access == Access::Busy {
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
}

fn open_tray_menu(hwnd: HWND) {
    let Some(strings) = with_state(|state| state.strings()) else {
        return;
    };
    let Some(command) = show_context_menu(hwnd, strings) else {
        return;
    };
    match command {
        MENU_ID_TOGGLE_VR => {
            with_state(FlyoutState::toggle_vr);
        }
        MENU_ID_SETTINGS => {
            with_state(|state| state.show(ViewMode::Settings));
        }
        MENU_ID_RESTORE => {
            with_state(FlyoutState::emergency_restore);
        }
        MENU_ID_QUIT => {
            with_state(FlyoutState::hide);
            unsafe { PostQuitMessage(0) };
        }
        _ => {}
    }
}

fn restore_system_now() {
    let session = EXIT_SESSION.with(|cell| cell.try_borrow().ok().and_then(|held| held.clone()));
    if let Some(session) = session {
        session.shutdown_and_join();
    }
}

fn track_mouse_leave(hwnd: HWND) {
    let mut request = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    let _ = unsafe { TrackMouseEvent(&mut request) };
}

fn handle_input(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> bool {
    let access = match msg {
        WM_MOUSEMOVE => {
            track_mouse_leave(hwnd);
            let (x, y) = mouse_dip(hwnd, lparam);
            access_state(|state| state.on_mouse_move(x, y))
        }
        WM_MOUSELEAVE => access_state(FlyoutState::on_mouse_leave),
        WM_LBUTTONUP => {
            let (x, y) = mouse_dip(hwnd, lparam);
            let at_ms = unsafe { GetMessageTime() }.cast_unsigned();
            access_state(|state| state.on_click(x, y, at_ms))
        }
        WM_MOUSEWHEEL => {
            let delta = f32::from(high_word_signed(wparam.0));
            access_state(|state| state.on_wheel(delta))
        }
        WM_KEYDOWN | WM_EDIT_KEY => access_state(|state| state.on_key(wparam.0 as u16)),
        WM_EDIT_CHANGED => {
            let query = WINDOWS
                .get()
                .map(|windows| edit_control::text(windows.edit))
                .unwrap_or_default();
            access_state(|state| {
                state.page_input(crate::pause_page::PageInput::QueryChanged(query));
            })
        }
        WM_ACTIVATE if low_word(wparam.0) == WA_INACTIVE => {
            access_state(FlyoutState::on_deactivated)
        }
        WM_ACTIVATE => access_state(|state| state.effects.push(Effect::Focus)),
        WM_BG_EVENT => access_state(FlyoutState::drain_events),
        WM_TIMER if wparam.0 == TIMER_REFRESH_ID => access_state(FlyoutState::on_refresh_timer),
        WM_TIMER if wparam.0 == TIMER_ANIMATION_ID => access_state(FlyoutState::on_animation_frame),
        WM_SETTINGCHANGE => {
            let dark = access_state(|state| {
                state.on_theme_changed();
                state.palette.dark
            });
            match dark {
                Access::Done(dark) => {
                    apply_backdrop(hwnd, dark);
                    Access::Done(())
                }
                Access::Busy => Access::Busy,
                Access::Missing => Access::Missing,
            }
        }
        WM_DPICHANGED => access_state(FlyoutState::on_monitor_changed),
        WM_TRAY_CALLBACK => match low_word(lparam.0 as usize) {
            WM_LBUTTONUP | NIN_SELECT => access_state(FlyoutState::on_tray_click),
            WM_RBUTTONUP | WM_CONTEXTMENU => {
                open_tray_menu(hwnd);
                Access::Done(())
            }
            _ => Access::Done(()),
        },
        _ if msg == SHOW_MESSAGE.get() && msg != 0 => {
            access_state(|state| state.show(ViewMode::Main))
        }
        _ => return false,
    };
    if access == Access::Busy && msg != WM_TIMER {
        let _ = unsafe { PostMessageW(hwnd, msg, wparam, lparam) };
    }
    true
}

unsafe extern "system" fn flyout_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND | WM_QUERYENDSESSION => LRESULT(1),
        WM_CTLCOLOREDIT => edit_control::paint_colors(HDC(wparam.0 as *mut _)),
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_COMMAND if (wparam.0 >> 16) as u32 == EN_CHANGE => {
            let _ = unsafe { PostMessageW(hwnd, WM_EDIT_CHANGED, WPARAM(0), LPARAM(0)) };
            LRESULT(0)
        }
        WM_ENDSESSION if wparam.0 == 0 => LRESULT(0),
        WM_ENDSESSION | WM_CLOSE => {
            restore_system_now();
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ if handle_input(hwnd, msg, wparam, lparam) => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub fn create_windows() -> Result<Windows, String> {
    let instance = unsafe { GetModuleHandleW(None) }
        .map_err(|err| format!("GetModuleHandleW failed: {err}"))?;
    let class_name = w!("VRPulseFlyoutWindow");
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(flyout_wnd_proc),
        hInstance: instance.into(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe { RegisterClassExW(&class) };
    let flyout = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name,
            w!("VR Pulse"),
            WS_POPUP | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
            0,
            0,
            FLYOUT_WIDTH_DIP as i32,
            MAIN_VIEW_HEIGHT_DIP as i32,
            HWND::default(),
            None,
            instance,
            None,
        )
    }
    .map_err(|err| format!("CreateWindowExW flyout failed: {err}"))?;
    let edit = edit_control::create(flyout, instance.into(), WM_EDIT_KEY)
        .map_err(|err| format!("CreateWindowExW search field failed: {err}"))?;
    let windows = Windows { flyout, edit };
    WINDOWS.set(Some(windows));
    Ok(windows)
}

pub fn run_app() -> Result<(), String> {
    SHOW_MESSAGE.set(unsafe { RegisterWindowMessageW(w!("VRPulseActivateFlyout")) });
    let windows = create_windows()?;
    let (host, config) = LiveHost::start(windows.flyout, WM_BG_EVENT)?;
    let session = Arc::clone(host.session());
    EXIT_SESSION.with(|cell| *cell.borrow_mut() = Some(Arc::clone(&session)));

    let mut state = FlyoutState::new(
        config,
        Palette::for_system(),
        detect_system_is_spanish(),
        Some(host),
    );
    state.refresh_telemetry();
    state.sync_tray();
    install_state(Some(state));
    trim_working_set();

    unsafe { SetTimer(windows.flyout, TIMER_REFRESH_ID, REFRESH_INTERVAL_MS, None) };
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) }.0 > 0 {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    let state = install_state(None);
    if let Some(host) = state.as_ref().and_then(|state| state.host.as_ref()) {
        host.stop_threads();
    }
    session.shutdown_and_join();
    drop(state);
    let _ = unsafe { DestroyWindow(windows.flyout) };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::placement::Screen;
    use vr_pulse_core::config::AppConfig;
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
    use windows::Win32::UI::WindowsAndMessaging::{PM_REMOVE, PeekMessageW, SendMessageW};

    fn pump() {
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE) }.as_bool() {
            unsafe { DispatchMessageW(&msg) };
        }
    }

    #[test]
    fn input_that_arrives_while_the_state_is_busy_is_handled_later() {
        let windows = create_windows().unwrap();
        let mut state = FlyoutState::new(AppConfig::default(), Palette::dark(), true, None);
        state.fixed_screen = Some(Screen {
            work: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            },
            scale: 1.0,
        });
        state.visible = true;
        install_state(Some(state));
        with_state(|state| state.go_to(ViewMode::PauseList));
        pump();

        with_state(|_| edit_control::set_text(windows.edit, "ste"));
        let send_escape = || unsafe {
            SendMessageW(
                windows.flyout,
                WM_KEYDOWN,
                WPARAM(usize::from(VK_ESCAPE.0)),
                LPARAM(0),
            )
        };
        with_state(|state| {
            send_escape();
            assert_eq!(state.view(), ViewMode::PauseList);
        });
        pump();
        assert_eq!(edit_control::text(windows.edit), "");
        assert_eq!(with_state(|state| state.view()), Some(ViewMode::PauseList));

        with_state(|_| send_escape());
        pump();
        assert_eq!(with_state(|state| state.view()), Some(ViewMode::Settings));
        install_state(None);
        let _ = unsafe { DestroyWindow(windows.flyout) };
    }
}
