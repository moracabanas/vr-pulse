use crate::theme::system_uses_light_taskbar;
use std::ptr;
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, GetDC, ReleaseDC,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrayIconState {
    pub vr_active: bool,
    pub update_available: bool,
    pub light_taskbar: bool,
}

impl TrayIconState {
    pub fn current(vr_active: bool, update_available: bool) -> Self {
        Self {
            vr_active,
            update_available,
            light_taskbar: system_uses_light_taskbar(),
        }
    }
}

#[derive(Clone, Copy)]
struct Rgba(u8, u8, u8, u8);

struct Canvas {
    buf: Vec<u8>,
    size: usize,
}

impl Canvas {
    fn new(size: usize) -> Self {
        Self {
            buf: vec![0u8; size * size * 4],
            size,
        }
    }

    fn set_pixel(&mut self, x: i32, y: i32, color: Rgba) {
        if x < 0 || y < 0 || x >= self.size as i32 || y >= self.size as i32 {
            return;
        }
        let idx = ((y as usize) * self.size + (x as usize)) * 4;
        if let Some(slot) = self.buf.get_mut(idx..idx + 4) {
            let alpha = f32::from(color.3) / 255.0;
            let inv = 1.0 - alpha;
            let old_b = f32::from(slot[0]);
            let old_g = f32::from(slot[1]);
            let old_r = f32::from(slot[2]);
            let old_a = f32::from(slot[3]) / 255.0;
            let out_a = alpha + old_a * inv;
            slot[0] = (f32::from(color.2) * alpha + old_b * inv).clamp(0.0, 255.0) as u8;
            slot[1] = (f32::from(color.1) * alpha + old_g * inv).clamp(0.0, 255.0) as u8;
            slot[2] = (f32::from(color.0) * alpha + old_r * inv).clamp(0.0, 255.0) as u8;
            slot[3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
        }
    }

    fn draw_filled_circle(&mut self, cx: f32, cy: f32, radius: f32, color: Rgba) {
        let min_x = (cx - radius - 1.0).floor() as i32;
        let max_x = (cx + radius + 1.0).ceil() as i32;
        let min_y = (cy - radius - 1.0).floor() as i32;
        let max_y = (cy + radius + 1.0).ceil() as i32;
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                let dist = (dx * dx + dy * dy).sqrt();
                if dist <= radius + 0.5 {
                    let cov = (radius + 0.5 - dist).clamp(0.0, 1.0);
                    let a = (f32::from(color.3) * cov) as u8;
                    self.set_pixel(x, y, Rgba(color.0, color.1, color.2, a));
                }
            }
        }
    }

    fn draw_rounded_rect_outline(
        &mut self,
        bounds: [f32; 4],
        radius: f32,
        stroke: f32,
        color: Rgba,
    ) {
        let [x0, y0, x1, y1] = bounds;
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hx = (x1 - x0) * 0.5 - radius;
        let hy = (y1 - y0) * 0.5 - radius;

        for y in 0..self.size as i32 {
            for x in 0..self.size as i32 {
                let px = (x as f32 + 0.5 - cx).abs() - hx;
                let py = (y as f32 + 0.5 - cy).abs() - hy;
                let outside = (px.max(0.0).powi(2) + py.max(0.0).powi(2)).sqrt();
                let inside = px.max(py).min(0.0);
                let sdf = outside + inside - radius;
                let edge = sdf.abs() - stroke * 0.5;
                if edge < 0.75 {
                    let cov = (0.75 - edge).clamp(0.0, 1.0);
                    let a = (f32::from(color.3) * cov) as u8;
                    self.set_pixel(x, y, Rgba(color.0, color.1, color.2, a));
                }
            }
        }
    }
}

fn render_icon_rgba(state: TrayIconState, size: usize) -> Vec<u8> {
    let mut canvas = Canvas::new(size);
    let fg = if state.vr_active {
        Rgba(46, 204, 113, 255)
    } else if state.light_taskbar {
        Rgba(28, 28, 32, 255)
    } else {
        Rgba(242, 244, 248, 255)
    };

    let scale = size as f32 / 32.0;
    canvas.draw_rounded_rect_outline(
        [3.0 * scale, 9.0 * scale, 29.0 * scale, 23.0 * scale],
        4.0 * scale,
        2.6 * scale,
        fg,
    );
    canvas.draw_filled_circle(11.0 * scale, 16.0 * scale, 2.3 * scale, fg);
    canvas.draw_filled_circle(21.0 * scale, 16.0 * scale, 2.3 * scale, fg);

    if state.vr_active {
        canvas.draw_filled_circle(
            25.5 * scale,
            25.5 * scale,
            5.2 * scale,
            Rgba(18, 20, 24, 235),
        );
        canvas.draw_filled_circle(
            25.5 * scale,
            25.5 * scale,
            3.8 * scale,
            Rgba(46, 204, 113, 255),
        );
    }

    if state.update_available {
        let bx = 25.0 * scale;
        let by = 7.0 * scale;
        canvas.draw_filled_circle(bx, by, 6.2 * scale, Rgba(46, 158, 255, 255));
        let white = Rgba(255, 255, 255, 255);
        for dy in -3..=3 {
            let py = (by + (dy as f32) * scale).round() as i32;
            let px = bx.round() as i32;
            canvas.set_pixel(px, py, white);
            canvas.set_pixel(px - 1, py, white);
        }
        for step in 1..=3 {
            let py = (by - (3 - step) as f32 * scale).round() as i32;
            let dx = (step as f32 * scale).round() as i32;
            let cx = bx.round() as i32;
            canvas.set_pixel(cx - dx, py, white);
            canvas.set_pixel(cx + dx - 1, py, white);
        }
    }

    canvas.buf
}

pub fn create_tray_hicon(state: TrayIconState) -> Option<HICON> {
    let size = 32usize;
    let pixels = render_icon_rgba(state, size);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size as i32,
            biHeight: -(size as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let hdc = unsafe { GetDC(HWND::default()) };
    let mut bits_ptr: *mut core::ffi::c_void = ptr::null_mut();
    let color_bmp = unsafe {
        CreateDIBSection(
            hdc,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits_ptr,
            HANDLE::default(),
            0,
        )
    }
    .ok()?;
    let _ = unsafe { ReleaseDC(HWND::default(), hdc) };

    if bits_ptr.is_null() {
        let _ = unsafe { DeleteObject(color_bmp) };
        return None;
    }

    unsafe {
        ptr::copy_nonoverlapping(pixels.as_ptr(), bits_ptr.cast::<u8>(), pixels.len());
    }

    let mask_bmp = unsafe { CreateBitmap(size as i32, size as i32, 1, 1, None) };
    let icon_info = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask_bmp,
        hbmColor: color_bmp,
    };
    let hicon = unsafe { CreateIconIndirect(&icon_info) }.ok();
    let _ = unsafe { DeleteObject(color_bmp) };
    let _ = unsafe { DeleteObject(mask_bmp) };
    hicon
}
