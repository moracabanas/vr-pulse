use crate::layout::{ComputedLayout, HEADER_HEIGHT_DIP, HitAction, RectF, ViewMode};
use crate::theme::Palette;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use vr_pulse_core::APP_VERSION;
use vr_pulse_core::config::{AppConfig, LanguagePreference};
use vr_pulse_core::engine::EngineStatus;
use vr_pulse_core::i18n::{Locale, Strings};
use vr_pulse_core::ports::TelemetrySnapshot;
use vr_pulse_core::updater::UpdateManifest;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
    D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory,
    IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::{PCWSTR, w};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateUiState {
    Idle,
    Checking,
    UpToDate,
    Available(UpdateManifest),
    Downloading { version: String, percent: u8 },
    Error(String),
}

pub struct RenderViewModel<'a> {
    pub layout: &'a ComputedLayout,
    pub palette: Palette,
    pub strings: &'a Strings,
    pub locale: Locale,
    pub config: &'a AppConfig,
    pub engine_status: &'a EngineStatus,
    pub telemetry: &'a TelemetrySnapshot,
    pub update_state: &'a UpdateUiState,
    pub hovered: Option<HitAction>,
    pub inline_editing: bool,
    pub scroll_y: f32,
}

pub struct FlyoutRenderer {
    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    render_target: Option<ID2D1HwndRenderTarget>,
    font_title: IDWriteTextFormat,
    font_label: IDWriteTextFormat,
    font_label_semi: IDWriteTextFormat,
    font_meta: IDWriteTextFormat,
    font_mono: IDWriteTextFormat,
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

fn make_text_format(
    factory: &IDWriteFactory,
    family: PCWSTR,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    size: f32,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
) -> windows::core::Result<IDWriteTextFormat> {
    let fmt = unsafe {
        factory.CreateTextFormat(
            family,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-US"),
        )?
    };
    unsafe {
        fmt.SetTextAlignment(align)?;
        fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
    }
    Ok(fmt)
}

impl FlyoutRenderer {
    pub fn new() -> windows::core::Result<Self> {
        let d2d_factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };

        let font_title = make_text_format(
            &dwrite_factory,
            w!("Segoe UI Variable Text"),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            14.0,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let font_label = make_text_format(
            &dwrite_factory,
            w!("Segoe UI Variable Text"),
            DWRITE_FONT_WEIGHT_NORMAL,
            13.0,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let font_label_semi = make_text_format(
            &dwrite_factory,
            w!("Segoe UI Variable Text"),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            13.5,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let font_meta = make_text_format(
            &dwrite_factory,
            w!("Segoe UI Variable Text"),
            DWRITE_FONT_WEIGHT_NORMAL,
            11.5,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let font_mono = make_text_format(
            &dwrite_factory,
            w!("Cascadia Mono"),
            DWRITE_FONT_WEIGHT_BOLD,
            11.0,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;

        Ok(Self {
            d2d_factory,
            dwrite_factory,
            render_target: None,
            font_title,
            font_label,
            font_label_semi,
            font_meta,
            font_mono,
        })
    }

    pub fn release_target(&mut self) {
        self.render_target = None;
    }

    fn ensure_target(
        &mut self,
        hwnd: HWND,
        width_px: u32,
        height_px: u32,
        dpi: f32,
    ) -> windows::core::Result<ID2D1HwndRenderTarget> {
        if let Some(rt) = &self.render_target {
            let size = D2D_SIZE_U {
                width: width_px.max(1),
                height: height_px.max(1),
            };
            unsafe {
                rt.Resize(&size)?;
                rt.SetDpi(dpi, dpi);
            }
            return Ok(rt.clone());
        }

        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: dpi,
            dpiY: dpi,
            ..Default::default()
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U {
                width: width_px.max(1),
                height: height_px.max(1),
            },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        let rt = unsafe {
            self.d2d_factory
                .CreateHwndRenderTarget(&rt_props, &hwnd_props)?
        };
        unsafe {
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }
        self.render_target = Some(rt.clone());
        Ok(rt)
    }

    pub fn paint(
        &mut self,
        hwnd: HWND,
        width_px: u32,
        height_px: u32,
        dpi: f32,
        vm: &RenderViewModel<'_>,
    ) -> windows::core::Result<()> {
        let rt = self.ensure_target(hwnd, width_px, height_px, dpi)?;
        let pal = vm.palette;
        let layout = vm.layout;

        unsafe {
            rt.BeginDraw();
            rt.SetTransform(&Matrix3x2::identity());
            rt.Clear(Some(&pal.surface));
        }

        let brush_text = make_brush(&rt, pal.text_primary)?;
        let brush_muted = make_brush(&rt, pal.text_muted)?;
        let brush_hover = make_brush(&rt, pal.hover)?;
        let brush_divider = make_brush(&rt, pal.divider)?;
        let brush_border = make_brush(&rt, pal.border)?;
        let brush_accent = make_brush(&rt, pal.accent)?;
        let brush_accent_surface = make_brush(&rt, pal.accent_surface)?;
        let brush_accent_text = make_brush(&rt, pal.accent_text)?;
        let brush_success = make_brush(&rt, pal.success)?;
        let brush_switch_off = make_brush(&rt, pal.switch_off_border)?;
        let brush_thumb_on = make_brush(&rt, pal.switch_thumb_on)?;
        let brush_chip_bg = make_brush(&rt, pal.chip_selected_bg)?;
        let brush_chip_border = make_brush(&rt, pal.chip_selected_border)?;
        let brush_input_bg = make_brush(&rt, pal.input_bg)?;

        let vr_active = matches!(vm.engine_status, EngineStatus::Active { .. });

        match layout.view {
            ViewMode::Main => {
                let icon_brush = if vr_active {
                    &brush_success
                } else {
                    &brush_text
                };
                draw_vr_glyph(&rt, 14.0, 17.0, 18.0, 14.0, icon_brush);
                draw_text(
                    &rt,
                    vm.strings.app_title,
                    &self.font_title,
                    RectF::new(40.0, 0.0, 185.0, HEADER_HEIGHT_DIP),
                    &brush_text,
                );

                if let Some(pill) = layout.update_pill_rect {
                    let pill_rr = rounded_rect(pill, 13.0);
                    unsafe {
                        rt.FillRoundedRectangle(&pill_rr, &brush_accent_surface);
                        rt.DrawRoundedRectangle(&pill_rr, &brush_accent, 1.0, None);
                    }
                    let pill_text = match vm.update_state {
                        UpdateUiState::Available(manifest) => {
                            format!("↑ {}", manifest.version.trim_start_matches('v'))
                        }
                        UpdateUiState::Downloading { percent, .. } => format!("{percent}%"),
                        _ => String::new(),
                    };
                    draw_text(&rt, &pill_text, &self.font_mono, pill, &brush_accent);
                }

                let gear = layout.gear_or_back_rect;
                if vm.hovered == Some(HitAction::OpenSettings) {
                    unsafe {
                        rt.FillRoundedRectangle(&rounded_rect(gear, 7.0), &brush_hover);
                    }
                }
                draw_gear_glyph(
                    &rt,
                    (gear.left + gear.right) * 0.5,
                    (gear.top + gear.bottom) * 0.5,
                    if vm.hovered == Some(HitAction::OpenSettings) {
                        &brush_text
                    } else {
                        &brush_muted
                    },
                );

                draw_hairline(&rt, 0.0, HEADER_HEIGHT_DIP, layout.width, &brush_divider);

                if let Some(hero) = find_hit(layout, HitAction::ToggleVrMode) {
                    if vm.hovered == Some(HitAction::ToggleVrMode) {
                        unsafe {
                            rt.FillRoundedRectangle(&rounded_rect(hero, 8.0), &brush_hover);
                        }
                    }
                    draw_text(
                        &rt,
                        vm.strings.vr_mode,
                        &self.font_label_semi,
                        RectF::new(
                            hero.left + 10.0,
                            hero.top + 6.0,
                            hero.right - 64.0,
                            hero.top + 28.0,
                        ),
                        &brush_text,
                    );
                    let meta = format_hero_meta(vm);
                    draw_text(
                        &rt,
                        &meta,
                        &self.font_meta,
                        RectF::new(
                            hero.left + 10.0,
                            hero.top + 28.0,
                            hero.right - 64.0,
                            hero.top + 48.0,
                        ),
                        &brush_muted,
                    );
                    draw_switch(
                        &rt,
                        hero.right - 50.0,
                        hero.top + (hero.height() - 20.0) * 0.5,
                        vr_active,
                        if vr_active {
                            &brush_success
                        } else {
                            &brush_accent
                        },
                        &brush_switch_off,
                        &brush_thumb_on,
                    );
                    draw_hairline(
                        &rt,
                        16.0,
                        hero.bottom + 5.0,
                        layout.width - 16.0,
                        &brush_divider,
                    );
                }

                let cb_style = CheckboxStyle {
                    font: &self.font_label,
                    text: &brush_text,
                    hover: &brush_hover,
                    accent: &brush_accent,
                    accent_text: &brush_accent_text,
                    off_border: &brush_switch_off,
                };

                if let Some(row1) = find_hit(layout, HitAction::ToggleAutostartWindows) {
                    draw_checkbox_row(
                        &rt,
                        row1,
                        vm.strings.autostart_windows,
                        vm.config.autostart_with_windows,
                        vm.hovered == Some(HitAction::ToggleAutostartWindows),
                        &cb_style,
                    );
                }

                if let Some(row2) = find_hit(layout, HitAction::ToggleAutostartVr) {
                    draw_checkbox_row(
                        &rt,
                        row2,
                        vm.strings.autostart_vr,
                        vm.config.autostart_with_vr_games,
                        vm.hovered == Some(HitAction::ToggleAutostartVr),
                        &cb_style,
                    );
                }
            }
            ViewMode::Settings => {
                let clip = D2D_RECT_F {
                    left: 0.0,
                    top: HEADER_HEIGHT_DIP,
                    right: layout.width,
                    bottom: layout.height,
                };
                unsafe {
                    rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                }

                let toggle_specs = [
                    (
                        HitAction::ToggleWifiScan,
                        vm.strings.wifi_block_scan,
                        vm.config.wifi_disable_bg_scan,
                    ),
                    (
                        HitAction::ToggleTimerHalfMs,
                        vm.strings.timer_half_ms,
                        vm.config.timer_half_ms_enabled,
                    ),
                    (
                        HitAction::ToggleHighPriority,
                        vm.strings.vr_high_priority,
                        vm.config.boost_vr_priority,
                    ),
                    (
                        HitAction::ToggleWslShutdown,
                        vm.strings.wsl_shutdown,
                        vm.config.shutdown_wsl_on_vr,
                    ),
                ];

                for (action, label, on) in toggle_specs {
                    if let Some(rect) = find_hit(layout, action) {
                        if vm.hovered == Some(action) {
                            unsafe {
                                rt.FillRoundedRectangle(&rounded_rect(rect, 8.0), &brush_hover);
                            }
                        }
                        draw_text(
                            &rt,
                            label,
                            &self.font_label,
                            RectF::new(rect.left + 10.0, rect.top, rect.right - 58.0, rect.bottom),
                            &brush_text,
                        );
                        draw_switch(
                            &rt,
                            rect.right - 50.0,
                            rect.top + (rect.height() - 20.0) * 0.5,
                            on,
                            &brush_accent,
                            &brush_switch_off,
                            &brush_thumb_on,
                        );
                    }
                }

                let section_y = HEADER_HEIGHT_DIP + 8.0 - vm.scroll_y + 160.0;
                draw_hairline(
                    &rt,
                    16.0,
                    section_y + 3.0,
                    layout.width - 16.0,
                    &brush_divider,
                );
                draw_text(
                    &rt,
                    vm.strings.section_pause_targets,
                    &self.font_meta,
                    RectF::new(16.0, section_y + 9.0, layout.width - 16.0, section_y + 28.0),
                    &brush_muted,
                );

                for chip in &layout.chips {
                    let rr = rounded_rect(chip.rect, 6.0);
                    if chip.enabled {
                        unsafe {
                            rt.FillRoundedRectangle(&rr, &brush_chip_bg);
                            rt.DrawRoundedRectangle(&rr, &brush_chip_border, 1.0, None);
                        }
                    } else {
                        if vm.hovered == Some(chip.action) {
                            unsafe {
                                rt.FillRoundedRectangle(&rr, &brush_hover);
                            }
                        }
                        unsafe {
                            rt.DrawRoundedRectangle(&rr, &brush_border, 1.0, None);
                        }
                    }
                    let chip_fmt = make_text_format(
                        &self.dwrite_factory,
                        w!("Segoe UI Variable Text"),
                        if chip.enabled {
                            DWRITE_FONT_WEIGHT_SEMI_BOLD
                        } else {
                            DWRITE_FONT_WEIGHT_NORMAL
                        },
                        11.5,
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                    )?;
                    draw_text(
                        &rt,
                        &chip.label,
                        &chip_fmt,
                        chip.rect,
                        if chip.enabled {
                            &brush_text
                        } else {
                            &brush_muted
                        },
                    );
                }

                if let Some(input_rect) = layout.inline_input_rect {
                    let rr = rounded_rect(input_rect, 7.0);
                    unsafe {
                        rt.FillRoundedRectangle(&rr, &brush_input_bg);
                        rt.DrawRoundedRectangle(
                            &rr,
                            if vm.inline_editing {
                                &brush_accent
                            } else {
                                &brush_border
                            },
                            1.0,
                            None,
                        );
                    }
                    if !vm.inline_editing {
                        draw_text(
                            &rt,
                            vm.strings.add_placeholder,
                            &self.font_meta,
                            RectF::new(
                                input_rect.left + 10.0,
                                input_rect.top,
                                input_rect.right - 58.0,
                                input_rect.bottom,
                            ),
                            &brush_muted,
                        );
                        let right_fmt = make_text_format(
                            &self.dwrite_factory,
                            w!("Segoe UI Variable Text"),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            11.0,
                            DWRITE_TEXT_ALIGNMENT_TRAILING,
                        )?;
                        draw_text(
                            &rt,
                            "Enter ↵",
                            &right_fmt,
                            RectF::new(
                                input_rect.right - 64.0,
                                input_rect.top,
                                input_rect.right - 10.0,
                                input_rect.bottom,
                            ),
                            &brush_muted,
                        );
                    }
                    draw_hairline(
                        &rt,
                        16.0,
                        input_rect.bottom + 6.0,
                        layout.width - 16.0,
                        &brush_divider,
                    );
                }

                let lang_text = match vm.config.language {
                    LanguagePreference::Auto => match vm.locale {
                        Locale::Es => "Auto (ES) ›".to_owned(),
                        Locale::En => "Auto (EN) ›".to_owned(),
                    },
                    LanguagePreference::Es => "Español ›".to_owned(),
                    LanguagePreference::En => "English ›".to_owned(),
                };
                let delay_text = format!("{} s ›", vm.config.hysteresis_seconds);
                let update_right = match vm.update_state {
                    UpdateUiState::Idle => "›".to_owned(),
                    UpdateUiState::Checking => vm.strings.checking_updates.to_owned(),
                    UpdateUiState::UpToDate => vm.strings.up_to_date.to_owned(),
                    UpdateUiState::Available(manifest) => {
                        format!("↑ {} ›", manifest.version.trim_start_matches('v'))
                    }
                    UpdateUiState::Downloading { percent, .. } => {
                        format!("{} {percent}%", vm.strings.downloading_update)
                    }
                    UpdateUiState::Error(_) => "Error ›".to_owned(),
                };

                let right_fmt = make_text_format(
                    &self.dwrite_factory,
                    w!("Segoe UI Variable Text"),
                    DWRITE_FONT_WEIGHT_NORMAL,
                    12.0,
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
                )?;

                let action_specs = [
                    (
                        HitAction::CycleHysteresis,
                        vm.strings.exit_delay,
                        delay_text,
                    ),
                    (
                        HitAction::CycleLanguage,
                        vm.strings.language_label,
                        lang_text,
                    ),
                    (
                        HitAction::CheckUpdatesManual,
                        vm.strings.check_updates,
                        update_right,
                    ),
                    (
                        HitAction::OpenConfigToml,
                        vm.strings.open_config,
                        "↗".to_owned(),
                    ),
                    (
                        HitAction::EmergencyRestore,
                        vm.strings.restore_system,
                        "›".to_owned(),
                    ),
                    (HitAction::OpenLogs, vm.strings.open_logs, "↗".to_owned()),
                ];

                for (action, label, value) in action_specs {
                    if let Some(rect) = find_hit(layout, action) {
                        if vm.hovered == Some(action) {
                            unsafe {
                                rt.FillRoundedRectangle(&rounded_rect(rect, 8.0), &brush_hover);
                            }
                        }
                        draw_text(
                            &rt,
                            label,
                            &self.font_label,
                            RectF::new(rect.left + 10.0, rect.top, rect.right - 108.0, rect.bottom),
                            &brush_text,
                        );
                        let val_brush = if action == HitAction::CheckUpdatesManual
                            && matches!(vm.update_state, UpdateUiState::Available(_))
                        {
                            &brush_accent
                        } else {
                            &brush_muted
                        };
                        draw_text(
                            &rt,
                            &value,
                            &right_fmt,
                            RectF::new(
                                rect.right - 126.0,
                                rect.top,
                                rect.right - 10.0,
                                rect.bottom,
                            ),
                            val_brush,
                        );
                    }
                }

                unsafe {
                    rt.PopAxisAlignedClip();
                }

                let back = layout.gear_or_back_rect;
                if vm.hovered == Some(HitAction::BackToMain) {
                    unsafe {
                        rt.FillRoundedRectangle(&rounded_rect(back, 7.0), &brush_hover);
                    }
                }
                draw_back_arrow(
                    &rt,
                    (back.left + back.right) * 0.5,
                    (back.top + back.bottom) * 0.5,
                    &brush_text,
                );
                draw_text(
                    &rt,
                    vm.strings.settings_title,
                    &self.font_title,
                    RectF::new(46.0, 0.0, 220.0, HEADER_HEIGHT_DIP),
                    &brush_text,
                );
                let ver_label = format!("v{APP_VERSION}");
                draw_text(
                    &rt,
                    &ver_label,
                    &right_fmt,
                    RectF::new(
                        layout.width - 96.0,
                        0.0,
                        layout.width - 14.0,
                        HEADER_HEIGHT_DIP,
                    ),
                    &brush_muted,
                );
                draw_hairline(&rt, 0.0, HEADER_HEIGHT_DIP, layout.width, &brush_divider);
            }
        }

        let outer_border = rounded_rect(
            RectF::new(0.5, 0.5, layout.width - 0.5, layout.height - 0.5),
            12.0,
        );
        unsafe {
            rt.DrawRoundedRectangle(&outer_border, &brush_border, 1.0, None);
            if rt.EndDraw(None, None).is_err() {
                self.render_target = None;
            }
        }
        Ok(())
    }
}

fn format_hero_meta(vm: &RenderViewModel<'_>) -> String {
    match vm.engine_status {
        EngineStatus::Inactive => format!(
            "{} · {:.1} {}",
            vm.strings.status_inactive, vm.telemetry.free_ram_gb, vm.strings.free_suffix
        ),
        EngineStatus::Active {
            paused_count,
            wifi_scan_blocked,
            ..
        } => {
            if *wifi_scan_blocked {
                format!(
                    "{} · {} {} · {}",
                    vm.strings.status_active,
                    paused_count,
                    vm.strings.paused_suffix,
                    vm.strings.wifi_scan_off
                )
            } else {
                format!(
                    "{} · {} {} · {:.1} {}",
                    vm.strings.status_active,
                    paused_count,
                    vm.strings.paused_suffix,
                    vm.telemetry.free_ram_gb,
                    vm.strings.free_suffix
                )
            }
        }
    }
}

fn find_hit(layout: &ComputedLayout, action: HitAction) -> Option<RectF> {
    layout
        .hits
        .iter()
        .find(|item| item.action == action)
        .map(|item| item.rect)
}

fn make_brush(
    rt: &ID2D1HwndRenderTarget,
    color: D2D1_COLOR_F,
) -> windows::core::Result<ID2D1SolidColorBrush> {
    unsafe { rt.CreateSolidColorBrush(&color, None) }
}

fn draw_text(
    rt: &ID2D1HwndRenderTarget,
    text: &str,
    format: &IDWriteTextFormat,
    rect: RectF,
    brush: &ID2D1SolidColorBrush,
) {
    let wide = to_wide(text);
    let bounds = d2d_rect(rect);
    unsafe {
        rt.DrawText(
            &wide,
            format,
            &bounds,
            brush,
            windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

fn draw_hairline(
    rt: &ID2D1HwndRenderTarget,
    x0: f32,
    y: f32,
    x1: f32,
    brush: &ID2D1SolidColorBrush,
) {
    unsafe {
        rt.DrawLine(
            D2D_POINT_2F { x: x0, y },
            D2D_POINT_2F { x: x1, y },
            brush,
            1.0,
            None,
        );
    }
}

fn draw_switch(
    rt: &ID2D1HwndRenderTarget,
    x: f32,
    y: f32,
    on: bool,
    brush_on: &ID2D1SolidColorBrush,
    brush_off_border: &ID2D1SolidColorBrush,
    brush_thumb_on: &ID2D1SolidColorBrush,
) {
    let track = rounded_rect(RectF::new(x, y, x + 40.0, y + 20.0), 10.0);
    if on {
        unsafe {
            rt.FillRoundedRectangle(&track, brush_on);
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: x + 30.0,
                        y: y + 10.0,
                    },
                    radiusX: 6.2,
                    radiusY: 6.2,
                },
                brush_thumb_on,
            );
        }
    } else {
        unsafe {
            rt.DrawRoundedRectangle(&track, brush_off_border, 1.5, None);
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: x + 10.0,
                        y: y + 10.0,
                    },
                    radiusX: 5.8,
                    radiusY: 5.8,
                },
                brush_off_border,
            );
        }
    }
}

struct CheckboxStyle<'a> {
    font: &'a IDWriteTextFormat,
    text: &'a ID2D1SolidColorBrush,
    hover: &'a ID2D1SolidColorBrush,
    accent: &'a ID2D1SolidColorBrush,
    accent_text: &'a ID2D1SolidColorBrush,
    off_border: &'a ID2D1SolidColorBrush,
}

fn draw_checkbox_row(
    rt: &ID2D1HwndRenderTarget,
    rect: RectF,
    label: &str,
    checked: bool,
    hovered: bool,
    style: &CheckboxStyle<'_>,
) {
    if hovered {
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(rect, 8.0), style.hover);
        }
    }
    let bx = rect.left + 10.0;
    let by = rect.top + (rect.height() - 16.0) * 0.5;
    let box_rr = rounded_rect(RectF::new(bx, by, bx + 16.0, by + 16.0), 4.0);
    if checked {
        unsafe {
            rt.FillRoundedRectangle(&box_rr, style.accent);
            rt.DrawLine(
                D2D_POINT_2F {
                    x: bx + 3.8,
                    y: by + 8.3,
                },
                D2D_POINT_2F {
                    x: bx + 6.8,
                    y: by + 11.4,
                },
                style.accent_text,
                1.8,
                None,
            );
            rt.DrawLine(
                D2D_POINT_2F {
                    x: bx + 6.5,
                    y: by + 11.4,
                },
                D2D_POINT_2F {
                    x: bx + 12.4,
                    y: by + 4.8,
                },
                style.accent_text,
                1.8,
                None,
            );
        }
    } else {
        unsafe {
            rt.DrawRoundedRectangle(&box_rr, style.off_border, 1.5, None);
        }
    }
    draw_text(
        rt,
        label,
        style.font,
        RectF::new(bx + 26.0, rect.top, rect.right - 10.0, rect.bottom),
        style.text,
    );
}

fn draw_vr_glyph(
    rt: &ID2D1HwndRenderTarget,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    brush: &ID2D1SolidColorBrush,
) {
    let visor = rounded_rect(RectF::new(x, y, x + w, y + h), 3.5);
    unsafe {
        rt.DrawRoundedRectangle(&visor, brush, 1.6, None);
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: x + w * 0.32,
                    y: y + h * 0.5,
                },
                radiusX: 1.8,
                radiusY: 1.8,
            },
            brush,
        );
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: x + w * 0.68,
                    y: y + h * 0.5,
                },
                radiusX: 1.8,
                radiusY: 1.8,
            },
            brush,
        );
    }
}

fn draw_gear_glyph(rt: &ID2D1HwndRenderTarget, cx: f32, cy: f32, brush: &ID2D1SolidColorBrush) {
    unsafe {
        rt.DrawEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: 5.0,
                radiusY: 5.0,
            },
            brush,
            1.6,
            None,
        );
        rt.DrawEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: 1.8,
                radiusY: 1.8,
            },
            brush,
            1.4,
            None,
        );
        for step in 0..8 {
            let angle = (step as f32) * std::f32::consts::FRAC_PI_4;
            let cos = angle.cos();
            let sin = angle.sin();
            rt.DrawLine(
                D2D_POINT_2F {
                    x: cx + cos * 5.2,
                    y: cy + sin * 5.2,
                },
                D2D_POINT_2F {
                    x: cx + cos * 7.6,
                    y: cy + sin * 7.6,
                },
                brush,
                1.7,
                None,
            );
        }
    }
}

fn draw_back_arrow(rt: &ID2D1HwndRenderTarget, cx: f32, cy: f32, brush: &ID2D1SolidColorBrush) {
    unsafe {
        rt.DrawLine(
            D2D_POINT_2F { x: cx - 5.5, y: cy },
            D2D_POINT_2F { x: cx + 5.5, y: cy },
            brush,
            1.6,
            None,
        );
        rt.DrawLine(
            D2D_POINT_2F { x: cx - 5.5, y: cy },
            D2D_POINT_2F {
                x: cx - 1.0,
                y: cy - 4.5,
            },
            brush,
            1.6,
            None,
        );
        rt.DrawLine(
            D2D_POINT_2F { x: cx - 5.5, y: cy },
            D2D_POINT_2F {
                x: cx - 1.0,
                y: cy + 4.5,
            },
            brush,
            1.6,
            None,
        );
    }
}
