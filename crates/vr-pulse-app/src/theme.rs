use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegGetValueW,
};
use windows::core::w;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub surface: D2D1_COLOR_F,
    pub hover: D2D1_COLOR_F,
    pub border: D2D1_COLOR_F,
    pub divider: D2D1_COLOR_F,
    pub text_primary: D2D1_COLOR_F,
    pub text_muted: D2D1_COLOR_F,
    pub accent: D2D1_COLOR_F,
    pub accent_surface: D2D1_COLOR_F,
    pub accent_text: D2D1_COLOR_F,
    pub success: D2D1_COLOR_F,
    pub switch_off_border: D2D1_COLOR_F,
    pub switch_thumb_on: D2D1_COLOR_F,
    pub error: D2D1_COLOR_F,
    pub error_text: D2D1_COLOR_F,
    pub button_bg: D2D1_COLOR_F,
    pub input_bg: D2D1_COLOR_F,
}

const fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (r as f32) / 255.0,
        g: (g as f32) / 255.0,
        b: (b as f32) / 255.0,
        a,
    }
}

impl Palette {
    pub fn for_system() -> Self {
        if system_uses_light_apps() {
            Self::light()
        } else {
            Self::dark()
        }
    }

    pub const fn dark() -> Self {
        Self {
            dark: true,
            surface: rgba(28, 28, 30, 0.86),
            hover: rgba(255, 255, 255, 0.07),
            border: rgba(255, 255, 255, 0.11),
            divider: rgba(255, 255, 255, 0.08),
            text_primary: rgba(244, 244, 246, 1.0),
            text_muted: rgba(164, 166, 174, 1.0),
            accent: rgba(96, 205, 255, 1.0),
            accent_surface: rgba(96, 205, 255, 0.14),
            accent_text: rgba(20, 22, 26, 1.0),
            success: rgba(46, 204, 113, 1.0),
            switch_off_border: rgba(154, 156, 164, 0.85),
            switch_thumb_on: rgba(18, 20, 22, 1.0),
            error: rgba(255, 153, 164, 1.0),
            error_text: rgba(38, 8, 12, 1.0),
            button_bg: rgba(255, 255, 255, 0.09),
            input_bg: rgba(42, 42, 45, 1.0),
        }
    }

    pub const fn light() -> Self {
        Self {
            dark: false,
            surface: rgba(247, 247, 249, 0.90),
            hover: rgba(0, 0, 0, 0.055),
            border: rgba(0, 0, 0, 0.10),
            divider: rgba(0, 0, 0, 0.08),
            text_primary: rgba(24, 24, 28, 1.0),
            text_muted: rgba(98, 100, 108, 1.0),
            accent: rgba(0, 103, 192, 1.0),
            accent_surface: rgba(0, 103, 192, 0.10),
            accent_text: rgba(255, 255, 255, 1.0),
            success: rgba(16, 137, 62, 1.0),
            switch_off_border: rgba(112, 114, 122, 0.85),
            switch_thumb_on: rgba(255, 255, 255, 1.0),
            error: rgba(188, 28, 28, 1.0),
            error_text: rgba(255, 255, 255, 1.0),
            button_bg: rgba(0, 0, 0, 0.07),
            input_bg: rgba(236, 236, 240, 1.0),
        }
    }
}

fn read_personalize_dword(value_name: windows::core::PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let mut kind = REG_DWORD;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            value_name,
            RRF_RT_REG_DWORD,
            Some(&mut kind),
            Some(std::ptr::addr_of_mut!(value).cast()),
            Some(&mut size),
        )
    };
    if status.is_ok() { Some(value) } else { None }
}

pub fn system_uses_light_apps() -> bool {
    read_personalize_dword(w!("AppsUseLightTheme")).unwrap_or(0) != 0
}

pub fn system_uses_light_taskbar() -> bool {
    read_personalize_dword(w!("SystemUsesLightTheme")).unwrap_or(0) != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: D2D1_COLOR_F) -> f32 {
        let linear = |channel: f32| {
            if channel <= 0.040_45 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    fn contrast(first: D2D1_COLOR_F, second: D2D1_COLOR_F) -> f32 {
        let (one, two) = (luminance(first), luminance(second));
        (one.max(two) + 0.05) / (one.min(two) + 0.05)
    }

    #[test]
    fn every_text_colour_is_readable_in_both_themes() {
        for palette in [Palette::dark(), Palette::light()] {
            for (text, background) in [
                (palette.text_primary, palette.surface),
                (palette.text_muted, palette.surface),
                (palette.text_muted, palette.input_bg),
                (palette.accent, palette.surface),
                (palette.error, palette.surface),
                (palette.error_text, palette.error),
            ] {
                assert!(contrast(text, background) >= 4.5);
            }
        }
    }
}
