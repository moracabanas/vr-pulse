use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

const EDGE_MARGIN_DIP: f32 = 12.0;
const DEFAULT_DPI: f32 = 96.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    pub work: RECT,
    pub scale: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowBox {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub fn window_dpi(hwnd: HWND) -> f32 {
    match unsafe { GetDpiForWindow(hwnd) } {
        0 => DEFAULT_DPI,
        dpi => dpi as f32,
    }
}

pub fn window_scale(hwnd: HWND) -> f32 {
    window_dpi(hwnd) / DEFAULT_DPI
}

pub fn screen_under_cursor() -> Screen {
    let mut cursor = POINT::default();
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
    unsafe {
        let _ = GetCursorPos(&mut cursor);
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            info.rcWork = RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            };
        }
    }
    Screen {
        work: info.rcWork,
        scale: if dpi_x == 0 {
            1.0
        } else {
            dpi_x as f32 / DEFAULT_DPI
        },
    }
}

pub fn usable_height_dip(screen: Screen) -> f32 {
    (screen.work.bottom - screen.work.top) as f32 / screen.scale - EDGE_MARGIN_DIP * 2.0
}

pub fn corner_box(screen: Screen, width_dip: f32, height_dip: f32) -> WindowBox {
    let px = |value: f32| (value * screen.scale).round() as i32;
    let margin = px(EDGE_MARGIN_DIP);
    let (width, height) = (px(width_dip), px(height_dip));
    WindowBox {
        x: (screen.work.right - width - margin).max(screen.work.left + margin),
        y: (screen.work.bottom - height - margin).max(screen.work.top + margin),
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(bottom: i32, scale: f32) -> Screen {
        Screen {
            work: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom,
            },
            scale,
        }
    }

    #[test]
    fn a_window_of_the_maximum_height_always_fits_the_work_area() {
        for (bottom, scale) in [(1040, 1.0), (720, 1.5), (1040, 2.0), (600, 1.0)] {
            let screen = screen(bottom, scale);
            let placed = corner_box(screen, 328.0, usable_height_dip(screen));
            assert!(placed.y >= 0 && placed.y + placed.height <= bottom);
        }
    }
}
