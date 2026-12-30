use crate::icons::{TrayIconState, create_tray_hicon};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use vr_pulse_core::i18n::Strings;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos, HICON, MF_SEPARATOR,
    MF_STRING, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    TrackPopupMenuEx, WM_APP,
};
use windows::core::PCWSTR;

pub const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const TRAY_ICON_ID: u32 = 1;

pub const MENU_ID_TOGGLE_VR: u32 = 1001;
pub const MENU_ID_SETTINGS: u32 = 1002;
pub const MENU_ID_RESTORE: u32 = 1003;
pub const MENU_ID_QUIT: u32 = 1004;

pub struct TrayController {
    hwnd: HWND,
    current_icon: Option<HICON>,
    last_state: Option<TrayIconState>,
    added: bool,
}

fn fill_tip(buf: &mut [u16; 128], text: &str) {
    buf.fill(0);
    for (idx, unit) in OsStr::new(text).encode_wide().take(127).enumerate() {
        buf[idx] = unit;
    }
}

fn to_wide_null(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

impl TrayController {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            current_icon: None,
            last_state: None,
            added: false,
        }
    }

    pub fn sync(&mut self, vr_active: bool, update_version: Option<&str>, strings: &Strings) {
        let state = TrayIconState::current(vr_active, update_version.is_some());
        let icon_changed = self.last_state != Some(state) || self.current_icon.is_none();
        if icon_changed {
            let new_icon = create_tray_hicon(state);
            if let Some(old) = self.current_icon.replace(new_icon.unwrap_or_default())
                && !old.is_invalid()
            {
                let _ = unsafe { DestroyIcon(old) };
            }
            self.last_state = Some(state);
        }

        let tip = if let Some(ver) = update_version {
            format!(
                "{} v{}",
                strings.tray_update_prefix,
                ver.trim_start_matches('v')
            )
        } else if vr_active {
            strings.tray_active.to_owned()
        } else {
            strings.tray_idle.to_owned()
        };

        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: self.current_icon.unwrap_or_default(),
            ..Default::default()
        };
        fill_tip(&mut nid.szTip, &tip);

        if !self.added {
            if unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool() {
                nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let _ = unsafe { Shell_NotifyIconW(NIM_SETVERSION, &nid) };
                self.added = true;
            }
        } else {
            let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
        }
    }

    pub fn show_context_menu(&self, strings: &Strings) -> Option<u32> {
        let menu = unsafe { CreatePopupMenu() }.ok()?;
        let items = [
            (MENU_ID_TOGGLE_VR, strings.menu_toggle_vr),
            (MENU_ID_SETTINGS, strings.menu_settings),
            (MENU_ID_RESTORE, strings.menu_restore),
        ];
        for (id, label) in items {
            let wide = to_wide_null(label);
            let _ = unsafe { AppendMenuW(menu, MF_STRING, id as usize, PCWSTR(wide.as_ptr())) };
        }
        let _ = unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) };
        let quit_w = to_wide_null(strings.menu_quit);
        let _ = unsafe {
            AppendMenuW(
                menu,
                MF_STRING,
                MENU_ID_QUIT as usize,
                PCWSTR(quit_w.as_ptr()),
            )
        };

        let mut pt = POINT::default();
        let _ = unsafe { GetCursorPos(&mut pt) };
        let _ = unsafe { SetForegroundWindow(self.hwnd) };
        let cmd = unsafe {
            TrackPopupMenuEx(
                menu,
                (TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD).0,
                pt.x,
                pt.y,
                self.hwnd,
                None,
            )
        };
        let _ = unsafe { DestroyMenu(menu) };
        if cmd.0 > 0 { Some(cmd.0 as u32) } else { None }
    }
}

impl Drop for TrayController {
    fn drop(&mut self) {
        if self.added {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_ICON_ID,
                ..Default::default()
            };
            let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
        }
        if let Some(icon) = self.current_icon.take()
            && !icon.is_invalid()
        {
            let _ = unsafe { DestroyIcon(icon) };
        }
    }
}
