use crate::layout::RectF;
use crate::theme::Palette;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT, ID2D1HwndRenderTarget,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory,
    IDWriteFactory, IDWriteTextFormat,
};
use windows::core::{PCWSTR, w};

const UI_FONT: PCWSTR = w!("Segoe UI Variable Text");
const MONO_FONT: PCWSTR = w!("Cascadia Mono");
const BUSY_OPACITY: f32 = 0.45;

pub struct Fonts {
    factory: IDWriteFactory,
    pub title: IDWriteTextFormat,
    pub label: IDWriteTextFormat,
    pub label_strong: IDWriteTextFormat,
    pub meta: IDWriteTextFormat,
    pub sub: IDWriteTextFormat,
    pub value: IDWriteTextFormat,
    pub button: IDWriteTextFormat,
    pub button_strong: IDWriteTextFormat,
    pub mono: IDWriteTextFormat,
}

impl Fonts {
    pub fn new() -> windows::core::Result<Self> {
        let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let make = |family, weight, size, align| text_format(&factory, family, weight, size, align);
        let normal = DWRITE_FONT_WEIGHT_NORMAL;
        let strong = DWRITE_FONT_WEIGHT_SEMI_BOLD;
        let leading = DWRITE_TEXT_ALIGNMENT_LEADING;
        let centered = DWRITE_TEXT_ALIGNMENT_CENTER;
        Ok(Self {
            title: make(UI_FONT, strong, 14.0, leading)?,
            label: make(UI_FONT, normal, 13.0, leading)?,
            label_strong: make(UI_FONT, strong, 13.5, leading)?,
            meta: make(UI_FONT, normal, 11.5, leading)?,
            sub: make(UI_FONT, normal, 11.0, leading)?,
            value: make(UI_FONT, normal, 12.0, DWRITE_TEXT_ALIGNMENT_TRAILING)?,
            button: make(UI_FONT, normal, 12.0, centered)?,
            button_strong: make(UI_FONT, strong, 12.0, centered)?,
            mono: make(MONO_FONT, DWRITE_FONT_WEIGHT_BOLD, 11.0, centered)?,
            factory,
        })
    }

    fn width_of(&self, text: &str, format: &IDWriteTextFormat) -> f32 {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        let measured = unsafe {
            self.factory
                .CreateTextLayout(&to_wide(text), format, 4096.0, 64.0)
                .and_then(|layout| layout.GetMetrics(&mut metrics))
        };
        if measured.is_ok() {
            metrics.widthIncludingTrailingWhitespace
        } else {
            0.0
        }
    }
}

fn text_format(
    factory: &IDWriteFactory,
    family: PCWSTR,
    weight: DWRITE_FONT_WEIGHT,
    size: f32,
    align: DWRITE_TEXT_ALIGNMENT,
) -> windows::core::Result<IDWriteTextFormat> {
    let trimming = DWRITE_TRIMMING {
        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
        ..Default::default()
    };
    unsafe {
        let format = factory.CreateTextFormat(
            family,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-US"),
        )?;
        format.SetTextAlignment(align)?;
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        let ellipsis = factory.CreateEllipsisTrimmingSign(&format)?;
        format.SetTrimming(&trimming, &ellipsis)?;
        Ok(format)
    }
}

pub struct Brushes {
    pub text: ID2D1SolidColorBrush,
    pub muted: ID2D1SolidColorBrush,
    pub hover: ID2D1SolidColorBrush,
    pub divider: ID2D1SolidColorBrush,
    pub border: ID2D1SolidColorBrush,
    pub accent: ID2D1SolidColorBrush,
    pub accent_surface: ID2D1SolidColorBrush,
    pub accent_text: ID2D1SolidColorBrush,
    pub success: ID2D1SolidColorBrush,
    pub switch_off: ID2D1SolidColorBrush,
    pub thumb_on: ID2D1SolidColorBrush,
    pub error: ID2D1SolidColorBrush,
    pub error_text: ID2D1SolidColorBrush,
    pub button: ID2D1SolidColorBrush,
    pub input: ID2D1SolidColorBrush,
}

impl Brushes {
    fn new(rt: &ID2D1HwndRenderTarget, palette: &Palette) -> windows::core::Result<Self> {
        let make = |color: D2D1_COLOR_F| unsafe { rt.CreateSolidColorBrush(&color, None) };
        Ok(Self {
            text: make(palette.text_primary)?,
            muted: make(palette.text_muted)?,
            hover: make(palette.hover)?,
            divider: make(palette.divider)?,
            border: make(palette.border)?,
            accent: make(palette.accent)?,
            accent_surface: make(palette.accent_surface)?,
            accent_text: make(palette.accent_text)?,
            success: make(palette.success)?,
            switch_off: make(palette.switch_off_border)?,
            thumb_on: make(palette.switch_thumb_on)?,
            error: make(palette.error)?,
            error_text: make(palette.error_text)?,
            button: make(palette.button_bg)?,
            input: make(palette.input_bg)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchLook {
    Off,
    On,
    OnActive,
}

pub struct Canvas<'a> {
    pub rt: &'a ID2D1HwndRenderTarget,
    pub fonts: &'a Fonts,
    pub brushes: Brushes,
}

fn to_wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().collect()
}

fn d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn rounded_rect(r: RectF, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: d2d_rect(r),
        radiusX: radius,
        radiusY: radius,
    }
}

fn point(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

fn dot(x: f32, y: f32, radius: f32) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE {
        point: point(x, y),
        radiusX: radius,
        radiusY: radius,
    }
}

impl<'a> Canvas<'a> {
    pub fn new(
        rt: &'a ID2D1HwndRenderTarget,
        fonts: &'a Fonts,
        palette: &Palette,
    ) -> windows::core::Result<Self> {
        Ok(Self {
            rt,
            fonts,
            brushes: Brushes::new(rt, palette)?,
        })
    }

    pub fn text(
        &self,
        text: &str,
        format: &IDWriteTextFormat,
        rect: RectF,
        brush: &ID2D1SolidColorBrush,
    ) {
        unsafe {
            self.rt.DrawText(
                &to_wide(text),
                format,
                &d2d_rect(rect),
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    pub fn text_with_tail(
        &self,
        (text, text_brush): (&str, &ID2D1SolidColorBrush),
        (tail, tail_brush): (&str, &ID2D1SolidColorBrush),
        format: &IDWriteTextFormat,
        rect: RectF,
    ) {
        if tail.is_empty() {
            self.text(text, format, rect, text_brush);
            return;
        }
        let tail_width = self.fonts.width_of(tail, format).ceil();
        let text_width = self
            .fonts
            .width_of(text, format)
            .ceil()
            .min((rect.width() - tail_width).max(0.0));
        let split = rect.left + text_width;
        self.text(
            text,
            format,
            RectF::new(rect.left, rect.top, split, rect.bottom),
            text_brush,
        );
        self.text(
            tail,
            format,
            RectF::new(split, rect.top, rect.right, rect.bottom),
            tail_brush,
        );
    }

    pub fn fill(&self, rect: RectF, radius: f32, brush: &ID2D1SolidColorBrush) {
        unsafe {
            self.rt
                .FillRoundedRectangle(&rounded_rect(rect, radius), brush);
        }
    }

    pub fn outline(&self, rect: RectF, radius: f32, width: f32, brush: &ID2D1SolidColorBrush) {
        unsafe {
            self.rt
                .DrawRoundedRectangle(&rounded_rect(rect, radius), brush, width, None);
        }
    }

    pub fn line(&self, from: (f32, f32), to: (f32, f32), width: f32, brush: &ID2D1SolidColorBrush) {
        unsafe {
            self.rt
                .DrawLine(point(from.0, from.1), point(to.0, to.1), brush, width, None);
        }
    }

    pub fn row_background(&self, rect: RectF, lit: bool) {
        if lit {
            self.fill(rect, 8.0, &self.brushes.hover);
        }
    }

    pub fn divider(&self, y: f32, width: f32) {
        self.line((16.0, y), (width - 16.0, y), 1.0, &self.brushes.divider);
    }

    pub fn progress_bar(&self, rect: RectF, fraction: f32) {
        self.fill(rect, 1.5, &self.brushes.border);
        let filled = rect.width() * fraction.clamp(0.0, 1.0);
        if filled >= 1.0 {
            self.fill(
                RectF::new(rect.left, rect.top, rect.left + filled, rect.bottom),
                1.5,
                &self.brushes.accent,
            );
        }
    }

    pub fn switch(&self, rect: RectF, look: SwitchLook, busy: bool) {
        let track_brush = match look {
            SwitchLook::Off => &self.brushes.switch_off,
            SwitchLook::On => &self.brushes.accent,
            SwitchLook::OnActive => &self.brushes.success,
        };
        let opacity = if busy { BUSY_OPACITY } else { 1.0 };
        let (_, y) = rect.center();
        unsafe {
            track_brush.SetOpacity(opacity);
            if look == SwitchLook::Off {
                self.outline(rect, 10.0, 1.5, track_brush);
                self.rt
                    .FillEllipse(&dot(rect.left + 10.0, y, 5.8), track_brush);
            } else {
                self.fill(rect, 10.0, track_brush);
                self.rt
                    .FillEllipse(&dot(rect.right - 10.0, y, 6.2), &self.brushes.thumb_on);
            }
            track_brush.SetOpacity(1.0);
        }
    }

    pub fn checkbox_row(&self, rect: RectF, label: &str, checked: bool, hovered: bool) {
        self.row_background(rect, hovered);
        let bx = rect.left + 10.0;
        let by = rect.top + (rect.height() - 16.0) * 0.5;
        let square = RectF::new(bx, by, bx + 16.0, by + 16.0);
        if checked {
            self.fill(square, 4.0, &self.brushes.accent);
            let tick = &self.brushes.accent_text;
            self.line((bx + 3.8, by + 8.3), (bx + 6.8, by + 11.4), 1.8, tick);
            self.line((bx + 6.5, by + 11.4), (bx + 12.4, by + 4.8), 1.8, tick);
        } else {
            self.outline(square, 4.0, 1.5, &self.brushes.switch_off);
        }
        self.text(
            label,
            &self.fonts.label,
            RectF::new(bx + 26.0, rect.top, rect.right - 10.0, rect.bottom),
            &self.brushes.text,
        );
    }

    pub fn vr_glyph(&self, rect: RectF, brush: &ID2D1SolidColorBrush) {
        self.outline(rect, 3.5, 1.6, brush);
        let (_, y) = rect.center();
        for share in [0.32, 0.68] {
            unsafe {
                self.rt
                    .FillEllipse(&dot(rect.left + rect.width() * share, y, 1.8), brush);
            }
        }
    }

    pub fn gear_glyph(&self, (cx, cy): (f32, f32), brush: &ID2D1SolidColorBrush) {
        unsafe {
            self.rt.DrawEllipse(&dot(cx, cy, 5.0), brush, 1.6, None);
            self.rt.DrawEllipse(&dot(cx, cy, 1.8), brush, 1.4, None);
        }
        for step in 0..8 {
            let (sin, cos) = ((step as f32) * std::f32::consts::FRAC_PI_4).sin_cos();
            self.line(
                (cx + cos * 5.2, cy + sin * 5.2),
                (cx + cos * 7.6, cy + sin * 7.6),
                1.7,
                brush,
            );
        }
    }

    pub fn back_glyph(&self, (cx, cy): (f32, f32), brush: &ID2D1SolidColorBrush) {
        let tip = (cx - 5.5, cy);
        self.line(tip, (cx + 5.5, cy), 1.6, brush);
        self.line(tip, (cx - 1.0, cy - 4.5), 1.6, brush);
        self.line(tip, (cx - 1.0, cy + 4.5), 1.6, brush);
    }

    pub fn search_glyph(&self, (cx, cy): (f32, f32), brush: &ID2D1SolidColorBrush) {
        unsafe {
            self.rt
                .DrawEllipse(&dot(cx - 1.0, cy - 1.0, 4.0), brush, 1.4, None);
        }
        self.line((cx + 2.0, cy + 2.0), (cx + 5.4, cy + 5.4), 1.4, brush);
    }

    pub fn cross_glyph(&self, (cx, cy): (f32, f32), brush: &ID2D1SolidColorBrush) {
        self.line((cx - 3.5, cy - 3.5), (cx + 3.5, cy + 3.5), 1.3, brush);
        self.line((cx + 3.5, cy - 3.5), (cx - 3.5, cy + 3.5), 1.3, brush);
    }
}
