use crate::layout::RectF;
use std::cell::{Cell, RefCell};
use std::ptr;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CreateFontW, CreateSolidBrush, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, EndPaint, FillRect, HBRUSH, HDC, HFONT,
    InvalidateRect, PAINTSTRUCT, SelectObject, SetBkColor, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::Controls::{
    BPBF_TOPDOWNDIB, BeginBufferedPaint, BufferedPaintInit, BufferedPaintSetAlpha, EM_GETSEL,
    EM_LIMITTEXT, EM_REPLACESEL, EM_SETSEL, EM_UNDO, EndBufferedPaint,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, ES_AUTOHSCROLL, GWLP_WNDPROC, GetClientRect,
    GetParent, GetWindowTextLengthW, GetWindowTextW, PRF_CLIENT, PostMessageW, SW_HIDE, SW_SHOWNA,
    SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetWindowLongPtrW, SetWindowPos, SetWindowTextW,
    ShowWindow, WINDOW_STYLE, WM_CHAR, WM_CLEAR, WM_CONTEXTMENU, WM_CUT, WM_IME_CHAR,
    WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KILLFOCUS,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT,
    WM_PASTE, WM_PRINTCLIENT, WM_SETFOCUS, WM_SETFONT, WM_SETTEXT, WM_TIMER, WM_UNDO, WNDPROC,
    WS_CHILD,
};
use windows::core::{PCWSTR, w};

const FONT_SIZE_DIP: f32 = 12.0;
const FIELD_HEIGHT_DIP: f32 = 18.0;
const TEXT_INSET_LEFT_DIP: f32 = 31.0;
const TEXT_INSET_RIGHT_DIP: f32 = 10.0;
const MAX_QUERY_UNITS: usize = 120;
const CHAR_SELECT_ALL: u32 = 0x01;
const CHAR_TAB: u32 = 0x09;
const CHAR_ENTER: u32 = 0x0D;
const CHAR_ESCAPE: u32 = 0x1B;
const CHAR_CTRL_BACKSPACE: u32 = 0x7F;
const LEFT_BUTTON_DOWN: usize = 0x0001;

#[derive(Clone, PartialEq, Default)]
pub struct EditLook {
    pub text: COLORREF,
    pub background: COLORREF,
    pub placeholder_color: COLORREF,
    pub placeholder: Vec<u16>,
}

thread_local! {
    static ORIGINAL_PROC: Cell<WNDPROC> = const { Cell::new(None) };
    static KEY_MESSAGE: Cell<u32> = const { Cell::new(0) };
    static LOOK: RefCell<EditLook> = RefCell::new(EditLook::default());
    static BACKGROUND: Cell<HBRUSH> = const { Cell::new(HBRUSH(ptr::null_mut())) };
    static FONT: Cell<(i32, HFONT)> = const { Cell::new((0, HFONT(ptr::null_mut()))) };
}

pub fn colorref(color: D2D1_COLOR_F) -> COLORREF {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
    COLORREF(channel(color.r) | (channel(color.g) << 8) | (channel(color.b) << 16))
}

fn to_wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn create(parent: HWND, instance: HINSTANCE, key_message: u32) -> windows::core::Result<HWND> {
    let _ = unsafe { BufferedPaintInit() };
    KEY_MESSAGE.set(key_message);
    let edit = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("EDIT"),
            w!(""),
            WS_CHILD | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            0,
            0,
            10,
            10,
            parent,
            None,
            instance,
            None,
        )
    }?;
    unsafe {
        SendMessageW(edit, EM_LIMITTEXT, WPARAM(MAX_QUERY_UNITS), LPARAM(0));
        let previous = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize);
        ORIGINAL_PROC.set(std::mem::transmute::<isize, WNDPROC>(previous));
    }
    Ok(edit)
}

pub fn set_look(edit: HWND, look: EditLook) {
    let changed = LOOK.with_borrow_mut(|current| {
        if *current == look && !BACKGROUND.get().is_invalid() {
            return false;
        }
        let old = BACKGROUND.replace(unsafe { CreateSolidBrush(look.background) });
        if !old.is_invalid() {
            let _ = unsafe { DeleteObject(old) };
        }
        *current = look;
        true
    });
    if changed {
        let _ = unsafe { InvalidateRect(edit, None, false) };
    }
}

pub fn text_rect(field: RectF) -> RectF {
    let top = field.top + (field.height() - FIELD_HEIGHT_DIP) * 0.5;
    RectF::new(
        field.left + TEXT_INSET_LEFT_DIP,
        top,
        field.right - TEXT_INSET_RIGHT_DIP,
        top + FIELD_HEIGHT_DIP,
    )
}

pub fn font_height(scale: f32) -> i32 {
    -((FONT_SIZE_DIP * scale).round() as i32)
}

pub fn place(edit: HWND, field: RectF, scale: f32) {
    apply_font(edit, scale);
    let rect = text_rect(field);
    let px = |value: f32| (value * scale).round() as i32;
    unsafe {
        let _ = SetWindowPos(
            edit,
            HWND::default(),
            px(rect.left),
            px(rect.top),
            px(rect.right) - px(rect.left),
            px(rect.bottom) - px(rect.top),
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let _ = ShowWindow(edit, SW_SHOWNA);
    }
}

pub fn hide(edit: HWND) {
    let _ = unsafe { ShowWindow(edit, SW_HIDE) };
}

fn apply_font(edit: HWND, scale: f32) {
    let height = font_height(scale);
    let (current_height, old_font) = FONT.get();
    if current_height == height {
        return;
    }
    let font = unsafe {
        CreateFontW(
            height,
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
            u32::from(CLEARTYPE_QUALITY.0),
            0,
            w!("Segoe UI Variable Text"),
        )
    };
    if font.is_invalid() {
        return;
    }
    FONT.set((height, font));
    unsafe {
        SendMessageW(edit, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
        if !old_font.is_invalid() {
            let _ = DeleteObject(old_font);
        }
    }
}

pub fn text(edit: HWND) -> String {
    let mut buffer = [0u16; MAX_QUERY_UNITS + 8];
    let length = unsafe { GetWindowTextW(edit, &mut buffer) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..length.min(buffer.len())])
}

pub fn set_text(edit: HWND, value: &str) {
    let wide = to_wide_null(value);
    unsafe {
        let _ = SetWindowTextW(edit, PCWSTR(wide.as_ptr()));
        SendMessageW(
            edit,
            EM_SETSEL,
            WPARAM(wide.len() - 1),
            LPARAM(wide.len() as isize - 1),
        );
    }
}

pub fn paint_colors(dc: HDC) -> LRESULT {
    LOOK.with_borrow(|look| unsafe {
        SetTextColor(dc, look.text);
        SetBkColor(dc, look.background);
    });
    LRESULT(BACKGROUND.get().0 as isize)
}

fn call_original(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match ORIGINAL_PROC.get() {
        Some(original) => unsafe { CallWindowProcW(Some(original), hwnd, msg, wparam, lparam) },
        None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn paint_opaque(hwnd: HWND) {
    let mut client = RECT::default();
    let mut paint = PAINTSTRUCT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut client);
        let target = BeginPaint(hwnd, &mut paint);
        let mut dc = HDC::default();
        let buffer = BeginBufferedPaint(target, &client, BPBF_TOPDOWNDIB, None, &mut dc);
        if buffer != 0 {
            FillRect(dc, &client, BACKGROUND.get());
            call_original(
                hwnd,
                WM_PRINTCLIENT,
                WPARAM(dc.0 as usize),
                LPARAM(PRF_CLIENT as isize),
            );
            if GetWindowTextLengthW(hwnd) == 0 {
                paint_placeholder(dc, client);
            }
            let _ = BufferedPaintSetAlpha(buffer, None, 255);
            let _ = EndBufferedPaint(buffer, true);
        }
        let _ = EndPaint(hwnd, &paint);
    }
}

fn paint_placeholder(dc: HDC, mut client: RECT) {
    LOOK.with_borrow(|look| unsafe {
        let previous = SelectObject(dc, FONT.get().1);
        SetTextColor(dc, look.placeholder_color);
        SetBkMode(dc, TRANSPARENT);
        DrawTextW(
            dc,
            &mut look.placeholder.clone(),
            &mut client,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
        SelectObject(dc, previous);
    });
}

fn draws_outside_paint(msg: u32, wparam: WPARAM) -> bool {
    match msg {
        WM_MOUSEMOVE => wparam.0 & LEFT_BUTTON_DOWN != 0,
        EM_SETSEL
        | EM_REPLACESEL
        | EM_UNDO
        | WM_KEYDOWN
        | WM_CHAR
        | WM_LBUTTONDOWN
        | WM_LBUTTONUP
        | WM_LBUTTONDBLCLK
        | WM_SETFOCUS
        | WM_KILLFOCUS
        | WM_SETTEXT
        | WM_PASTE
        | WM_CUT
        | WM_CLEAR
        | WM_UNDO
        | WM_CONTEXTMENU
        | WM_TIMER
        | WM_IME_CHAR
        | WM_IME_STARTCOMPOSITION
        | WM_IME_COMPOSITION
        | WM_IME_ENDCOMPOSITION => true,
        _ => false,
    }
}

pub fn word_start_before(text: &[u16], caret: usize) -> usize {
    let is_space = |unit: &u16| char::from_u32(u32::from(*unit)).is_some_and(char::is_whitespace);
    let before = &text[..caret.min(text.len())];
    let word_end = before
        .iter()
        .rposition(|unit| !is_space(unit))
        .map_or(0, |index| index + 1);
    before[..word_end]
        .iter()
        .rposition(is_space)
        .map_or(0, |index| index + 1)
}

fn delete_previous_word(hwnd: HWND) {
    let mut start = 0u32;
    let mut end = 0u32;
    unsafe {
        SendMessageW(
            hwnd,
            EM_GETSEL,
            WPARAM(ptr::addr_of_mut!(start) as usize),
            LPARAM(ptr::addr_of_mut!(end) as isize),
        );
        if start == end {
            let units: Vec<u16> = text(hwnd).encode_utf16().collect();
            let word_start = word_start_before(&units, end as usize);
            SendMessageW(hwnd, EM_SETSEL, WPARAM(word_start), LPARAM(end as isize));
        }
        SendMessageW(
            hwnd,
            EM_REPLACESEL,
            WPARAM(1),
            LPARAM(w!("").as_ptr() as isize),
        );
    }
}

fn post_to_parent(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) {
    if let Ok(parent) = unsafe { GetParent(hwnd) } {
        let _ = unsafe { PostMessageW(parent, msg, wparam, lparam) };
    }
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint_opaque(hwnd);
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            post_to_parent(hwnd, msg, wparam, lparam);
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let navigation = [VK_RETURN, VK_ESCAPE, VK_UP, VK_DOWN];
            if navigation.iter().any(|key| usize::from(key.0) == wparam.0) {
                post_to_parent(hwnd, KEY_MESSAGE.get(), wparam, LPARAM(0));
                return LRESULT(0);
            }
        }
        WM_CHAR => match wparam.0 as u32 {
            CHAR_ENTER | CHAR_ESCAPE | CHAR_TAB => return LRESULT(0),
            CHAR_SELECT_ALL => {
                unsafe { SendMessageW(hwnd, EM_SETSEL, WPARAM(0), LPARAM(-1)) };
                return LRESULT(0);
            }
            CHAR_CTRL_BACKSPACE => {
                delete_previous_word(hwnd);
                return LRESULT(0);
            }
            _ => {}
        },
        _ => {}
    }
    let result = call_original(hwnd, msg, wparam, lparam);
    if draws_outside_paint(msg, wparam) {
        let _ = unsafe { InvalidateRect(hwnd, None, false) };
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, GW_CHILD, GetWindow, HWND_MESSAGE, MSG, PM_REMOVE, PeekMessageW, WM_APP,
        WS_POPUP,
    };

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn previous_word_starts_after_the_last_gap() {
        for (text, caret, expected) in [
            ("steam client", 12, 6),
            ("steam client  ", 14, 6),
            ("steam", 5, 0),
            ("steam client", 8, 6),
            ("", 0, 0),
            ("   ", 3, 0),
        ] {
            assert_eq!(word_start_before(&units(text), caret), expected, "{text}");
        }
    }

    #[test]
    fn asking_for_the_text_while_painting_never_schedules_another_paint() {
        use windows::Win32::UI::WindowsAndMessaging::{WM_GETTEXT, WM_GETTEXTLENGTH};
        for msg in [WM_GETTEXT, WM_GETTEXTLENGTH, WM_PRINTCLIENT, EM_GETSEL] {
            assert!(!draws_outside_paint(msg, WPARAM(0)));
        }
        assert!(!draws_outside_paint(WM_MOUSEMOVE, WPARAM(0)));
        assert!(draws_outside_paint(WM_CHAR, WPARAM(0)));
    }

    #[test]
    fn the_font_follows_the_monitor_scale() {
        assert_eq!(font_height(1.0), -12);
        assert_eq!(font_height(1.5), -18);
        assert_eq!(font_height(2.0), -24);
    }

    #[test]
    fn a_real_edit_handles_shortcuts_and_forwards_navigation() {
        const KEYS: u32 = WM_APP + 40;
        unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            let parent = CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                300,
                60,
                HWND_MESSAGE,
                None,
                instance,
                None,
            )
            .unwrap();
            let edit = create(parent, instance, KEYS).unwrap();
            assert_eq!(GetWindow(parent, GW_CHILD).unwrap(), edit);
            let send = |msg, wparam: usize| SendMessageW(edit, msg, WPARAM(wparam), LPARAM(1));

            for unit in units("steam client") {
                send(WM_CHAR, usize::from(unit));
            }
            assert_eq!(text(edit), "steam client");
            send(WM_CHAR, CHAR_CTRL_BACKSPACE as usize);
            assert_eq!(text(edit), "steam ");
            send(WM_CHAR, CHAR_SELECT_ALL as usize);
            send(WM_CHAR, usize::from(b'x'));
            assert_eq!(text(edit), "x");
            send(WM_CHAR, CHAR_ENTER as usize);
            send(WM_CHAR, CHAR_ESCAPE as usize);
            assert_eq!(text(edit), "x");

            for key in [VK_DOWN, VK_RETURN, VK_ESCAPE] {
                send(WM_KEYDOWN, usize::from(key.0));
            }
            let mut forwarded = Vec::new();
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, parent, KEYS, KEYS, PM_REMOVE).as_bool() {
                forwarded.push(msg.wParam.0 as u16);
            }
            assert_eq!(forwarded, [VK_DOWN.0, VK_RETURN.0, VK_ESCAPE.0]);

            set_text(edit, "gem");
            send(WM_CHAR, usize::from(b'i'));
            assert_eq!(text(edit), "gemi");
            let _ = DestroyWindow(parent);
        }
    }
}
