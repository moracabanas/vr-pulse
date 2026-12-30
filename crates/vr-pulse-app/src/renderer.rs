use crate::format::{kind_and_id, memory};
use crate::layout::{
    ComputedLayout, HEADER_HEIGHT_DIP, HitAction, RectF, ViewMode, action_cells, confirm_cells,
    hero_cells, hit_cells, split_label, target_cells, targets_link_cells, toggle_cells,
};
use crate::paint::{Canvas, Fonts, SwitchLook};
use crate::pause_page::{PageRow, PausePage, TargetRow};
use crate::session_view::HeroView;
use crate::theme::Palette;
use vr_pulse_core::APP_VERSION;
use vr_pulse_core::catalog::{SearchHit, SearchScope};
use vr_pulse_core::config::{AppConfig, LanguagePreference};
use vr_pulse_core::i18n::{Locale, Strings};
use vr_pulse_core::updater::UpdateManifest;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory,
    ID2D1Factory, ID2D1HwndRenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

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
    pub hero: HeroView,
    pub update_state: &'a UpdateUiState,
    pub hovered: Option<HitAction>,
    pub page: Option<&'a PausePage>,
}

pub struct FlyoutRenderer {
    d2d_factory: ID2D1Factory,
    render_target: Option<ID2D1HwndRenderTarget>,
    fonts: Fonts,
}

impl FlyoutRenderer {
    pub fn new() -> windows::core::Result<Self> {
        Ok(Self {
            d2d_factory: unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? },
            render_target: None,
            fonts: Fonts::new()?,
        })
    }

    pub fn release_target(&mut self) {
        self.render_target = None;
    }

    fn ensure_target(
        &mut self,
        hwnd: HWND,
        size: D2D_SIZE_U,
        dpi: f32,
    ) -> windows::core::Result<ID2D1HwndRenderTarget> {
        if let Some(rt) = &self.render_target {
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
            pixelSize: size,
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
        size: D2D_SIZE_U,
        dpi: f32,
        vm: &RenderViewModel<'_>,
    ) -> windows::core::Result<()> {
        let rt = self.ensure_target(hwnd, size, dpi)?;
        let canvas = Canvas::new(&rt, &self.fonts, &vm.palette)?;
        let layout = vm.layout;

        unsafe {
            rt.BeginDraw();
            rt.SetTransform(&Matrix3x2::identity());
            rt.Clear(Some(&vm.palette.surface));
            rt.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: layout.viewport.left,
                    top: layout.viewport.top,
                    right: layout.viewport.right,
                    bottom: layout.viewport.bottom,
                },
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }
        let frame = Frame { canvas, vm };
        for divider in &layout.dividers {
            frame.canvas.divider(*divider, layout.width);
        }
        match layout.view {
            ViewMode::Main => frame.main_rows(),
            ViewMode::Settings => frame.settings_rows(),
            ViewMode::PauseList => frame.page_rows(),
        }
        unsafe { rt.PopAxisAlignedClip() };
        match layout.view {
            ViewMode::Main => frame.main_header(),
            ViewMode::Settings => {
                frame.titled_header(vm.strings.settings_title);
                frame.version();
            }
            ViewMode::PauseList => {
                frame.titled_header(vm.strings.section_pause_targets);
                frame.search_field();
            }
        }
        frame.canvas.outline(
            RectF::new(0.5, 0.5, layout.width - 0.5, layout.height - 0.5),
            12.0,
            1.0,
            &frame.canvas.brushes.border,
        );
        if unsafe { rt.EndDraw(None, None) }.is_err() {
            self.render_target = None;
        }
        Ok(())
    }
}

struct Frame<'a> {
    canvas: Canvas<'a>,
    vm: &'a RenderViewModel<'a>,
}

impl Frame<'_> {
    fn hovered(&self, action: HitAction) -> bool {
        self.vm.hovered == Some(action)
    }

    fn row(&self, action: HitAction) -> Option<RectF> {
        self.vm
            .layout
            .scrolled
            .iter()
            .find(|item| item.action == action)
            .map(|item| item.rect)
    }

    fn header_line(&self) {
        self.canvas.line(
            (0.0, HEADER_HEIGHT_DIP),
            (self.vm.layout.width, HEADER_HEIGHT_DIP),
            1.0,
            &self.canvas.brushes.divider,
        );
    }

    fn main_header(&self) {
        let (canvas, vm) = (&self.canvas, self.vm);
        let brushes = &canvas.brushes;
        let vr_is_on = vm.hero.switch_on && !vm.hero.busy;
        canvas.vr_glyph(
            RectF::new(14.0, 17.0, 32.0, 31.0),
            if vr_is_on {
                &brushes.success
            } else {
                &brushes.text
            },
        );
        canvas.text(
            vm.strings.app_title,
            &canvas.fonts.title,
            RectF::new(40.0, 0.0, 185.0, HEADER_HEIGHT_DIP),
            &brushes.text,
        );
        if let Some(pill) = vm.layout.update_pill_rect {
            canvas.fill(pill, 13.0, &brushes.accent_surface);
            canvas.outline(pill, 13.0, 1.0, &brushes.accent);
            let text = match vm.update_state {
                UpdateUiState::Available(manifest) => {
                    format!("↑ {}", manifest.version.trim_start_matches('v'))
                }
                UpdateUiState::Downloading { percent, .. } => format!("{percent}%"),
                _ => String::new(),
            };
            canvas.text(&text, &canvas.fonts.mono, pill, &brushes.accent);
        }
        let gear = vm.layout.nav_rect;
        let lit = self.hovered(HitAction::OpenSettings);
        if lit {
            canvas.fill(gear, 7.0, &brushes.hover);
        }
        canvas.gear_glyph(
            gear.center(),
            if lit { &brushes.text } else { &brushes.muted },
        );
        self.header_line();
    }

    fn main_rows(&self) {
        let (canvas, vm) = (&self.canvas, self.vm);
        if let Some(row) = self.row(HitAction::ToggleVrMode) {
            canvas.row_background(row, self.hovered(HitAction::ToggleVrMode));
            self.hero(row);
        }
        for (action, label, checked) in [
            (
                HitAction::ToggleAutostartWindows,
                vm.strings.autostart_windows,
                vm.config.autostart_with_windows,
            ),
            (
                HitAction::ToggleAutostartVr,
                vm.strings.autostart_vr,
                vm.config.autostart_with_vr_games,
            ),
        ] {
            if let Some(row) = self.row(action) {
                canvas.checkbox_row(row, label, checked, self.hovered(action));
            }
        }
    }

    fn hero(&self, row: RectF) {
        let (canvas, hero) = (&self.canvas, &self.vm.hero);
        let brushes = &canvas.brushes;
        let cells = hero_cells(row);
        canvas.text(
            self.vm.strings.vr_mode,
            &canvas.fonts.label_strong,
            cells.label,
            &brushes.text,
        );
        let tail_brush = if hero.tail_is_failure {
            &brushes.error
        } else {
            &brushes.muted
        };
        canvas.text_with_tail(
            (&hero.text, &brushes.muted),
            (&hero.tail, tail_brush),
            &canvas.fonts.meta,
            cells.meta,
        );
        let look = match (hero.switch_on, hero.busy) {
            (false, _) => SwitchLook::Off,
            (true, true) => SwitchLook::On,
            (true, false) => SwitchLook::OnActive,
        };
        canvas.switch(cells.switch, look, hero.busy);
        if let Some(fraction) = hero.bar {
            canvas.progress_bar(cells.bar, fraction);
        }
    }

    fn titled_header(&self, title: &str) {
        let (canvas, layout) = (&self.canvas, self.vm.layout);
        let back = layout.nav_rect;
        if self.hovered(HitAction::BackToMain) || self.hovered(HitAction::BackToSettings) {
            canvas.fill(back, 7.0, &canvas.brushes.hover);
        }
        canvas.back_glyph(back.center(), &canvas.brushes.text);
        canvas.text(
            title,
            &canvas.fonts.title,
            RectF::new(46.0, 0.0, layout.width - 100.0, HEADER_HEIGHT_DIP),
            &canvas.brushes.text,
        );
        self.header_line();
    }

    fn version(&self) {
        let width = self.vm.layout.width;
        self.canvas.text(
            &format!("v{APP_VERSION}"),
            &self.canvas.fonts.value,
            RectF::new(width - 96.0, 0.0, width - 14.0, HEADER_HEIGHT_DIP),
            &self.canvas.brushes.muted,
        );
    }

    fn settings_rows(&self) {
        let (canvas, vm) = (&self.canvas, self.vm);
        if let Some(row) = self.row(HitAction::OpenPauseList) {
            canvas.row_background(row, self.hovered(HitAction::OpenPauseList));
            let cells = targets_link_cells(row);
            canvas.text(
                vm.strings.section_pause_targets,
                &canvas.fonts.label,
                cells.label,
                &canvas.brushes.text,
            );
            let targets = vm.config.targets();
            let enabled = targets.iter().filter(|item| item.enabled).count();
            canvas.text(
                &format!("{enabled} {} {} ›", vm.strings.count_of, targets.len()),
                &canvas.fonts.value,
                cells.value,
                &canvas.brushes.muted,
            );
        }
        for (action, label, on) in [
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
        ] {
            if let Some(row) = self.row(action) {
                canvas.row_background(row, self.hovered(action));
                let cells = toggle_cells(row);
                canvas.text(
                    label,
                    &canvas.fonts.label,
                    cells.label,
                    &canvas.brushes.text,
                );
                canvas.switch(cells.switch, switch_look(on), false);
            }
        }
        self.settings_actions();
    }

    fn settings_actions(&self) {
        let (canvas, vm) = (&self.canvas, self.vm);
        let language = match (vm.config.language, vm.locale) {
            (LanguagePreference::Auto, Locale::Es) => "Auto (ES) ›",
            (LanguagePreference::Auto, Locale::En) => "Auto (EN) ›",
            (LanguagePreference::Es, _) => "Español ›",
            (LanguagePreference::En, _) => "English ›",
        };
        let update = match vm.update_state {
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
        let update_brush = match vm.update_state {
            UpdateUiState::Available(_) => &canvas.brushes.accent,
            UpdateUiState::Error(_) => &canvas.brushes.error,
            _ => &canvas.brushes.muted,
        };
        let muted = &canvas.brushes.muted;
        for (action, label, value, value_brush) in [
            (
                HitAction::CycleHysteresis,
                vm.strings.exit_delay,
                format!("{} s ›", vm.config.hysteresis_seconds),
                muted,
            ),
            (
                HitAction::CycleLanguage,
                vm.strings.language_label,
                language.to_owned(),
                muted,
            ),
            (
                HitAction::CheckUpdatesManual,
                vm.strings.check_updates,
                update,
                update_brush,
            ),
            (
                HitAction::OpenConfigToml,
                vm.strings.open_config,
                "↗".to_owned(),
                muted,
            ),
            (
                HitAction::EmergencyRestore,
                vm.strings.restore_system,
                "›".to_owned(),
                muted,
            ),
            (
                HitAction::OpenLogs,
                vm.strings.open_logs,
                "↗".to_owned(),
                muted,
            ),
        ] {
            if let Some(row) = self.row(action) {
                canvas.row_background(row, self.hovered(action));
                let cells = action_cells(row, value.chars().count() > 1);
                canvas.text(
                    label,
                    &canvas.fonts.label,
                    cells.label,
                    &canvas.brushes.text,
                );
                canvas.text(&value, &canvas.fonts.value, cells.value, value_brush);
            }
        }
    }

    fn search_field(&self) {
        let (canvas, vm) = (&self.canvas, self.vm);
        let Some(rect) = vm.layout.search_rect else {
            return;
        };
        let searching = vm.page.is_some_and(PausePage::has_query);
        canvas.fill(rect, 7.0, &canvas.brushes.input);
        canvas.outline(
            rect,
            7.0,
            1.0,
            if searching {
                &canvas.brushes.accent
            } else {
                &canvas.brushes.border
            },
        );
        canvas.search_glyph(
            (rect.left + 17.0, rect.center().1),
            if searching {
                &canvas.brushes.text
            } else {
                &canvas.brushes.muted
            },
        );
    }

    fn page_rows(&self) {
        let Some(page) = self.vm.page else {
            return;
        };
        let viewport = self.vm.layout.viewport;
        for (index, (row, rect)) in page.rows().iter().zip(&self.vm.layout.rows).enumerate() {
            if rect.bottom > viewport.top && rect.top < viewport.bottom {
                self.page_row(index, row, *rect);
            }
        }
    }

    fn page_row(&self, index: usize, row: &PageRow, rect: RectF) {
        let (canvas, strings) = (&self.canvas, self.vm.strings);
        let (fonts, brushes) = (canvas.fonts, &canvas.brushes);
        let message = |text: &str, brush| {
            canvas.text(text, &fonts.label, hit_cells(rect, false).label, brush);
        };
        match row {
            PageRow::Target(item) => self.target_row(index, item, rect),
            PageRow::ConfirmRemoval { label } => self.confirm_row(label, rect),
            PageRow::EmptyList => message(strings.empty_list, &brushes.muted),
            PageRow::Searching => message(strings.searching, &brushes.muted),
            PageRow::NoResults => message(strings.no_results, &brushes.muted),
            PageRow::Section(scope) => canvas.text(
                match scope {
                    SearchScope::Running => strings.section_running,
                    SearchScope::Everything => strings.section_all,
                },
                &fonts.meta,
                RectF::new(rect.left + 10.0, rect.top - 2.0, rect.right, rect.bottom),
                &brushes.muted,
            ),
            PageRow::Hit { hit, highlighted } => self.hit_row(hit, *highlighted, rect),
            PageRow::Divider => {}
            PageRow::WidenSearch { highlighted } => {
                canvas.row_background(rect, *highlighted || self.hovered(HitAction::WidenSearch));
                message(strings.search_wider, &brushes.accent);
            }
            PageRow::VrExecutable(Some(executable)) => {
                canvas.row_background(rect, true);
                message(
                    &format!("{} {executable}", strings.vr_exe_prefix),
                    &brushes.text,
                );
            }
            PageRow::VrExecutable(None) => {
                message(&format!("{}…", strings.vr_exe_prefix), &brushes.muted);
            }
        }
    }

    fn target_row(&self, index: usize, item: &TargetRow, rect: RectF) {
        let canvas = &self.canvas;
        let brushes = &canvas.brushes;
        canvas.row_background(rect, self.hovered(HitAction::ToggleTarget(index)));
        let cells = target_cells(rect, item.missing);
        let (name, sub) = split_label(cells.label);
        canvas.text(&item.label, &canvas.fonts.label, name, &brushes.text);
        if item.missing {
            canvas.text(
                self.vm.strings.missing_target,
                &canvas.fonts.sub,
                sub,
                &brushes.error,
            );
        } else {
            canvas.text(
                &kind_and_id(item.target.kind, &item.target.id, self.vm.strings),
                &canvas.fonts.sub,
                sub,
                &brushes.muted,
            );
        }
        if let Some(switch) = cells.switch {
            canvas.switch(switch, switch_look(item.enabled), false);
        }
        let cross_is_lit = self.hovered(HitAction::AskRemoval(index));
        if cross_is_lit {
            canvas.fill(cells.remove, 6.0, &brushes.hover);
        }
        canvas.cross_glyph(
            cells.remove.center(),
            if cross_is_lit {
                &brushes.text
            } else {
                &brushes.muted
            },
        );
    }

    fn confirm_row(&self, label: &str, rect: RectF) {
        let (canvas, strings) = (&self.canvas, self.vm.strings);
        let brushes = &canvas.brushes;
        let cells = confirm_cells(rect);
        canvas.row_background(rect, true);
        canvas.text(
            &strings.remove_question(label),
            &canvas.fonts.label,
            cells.label,
            &brushes.text,
        );
        canvas.fill(cells.cancel, 6.0, &brushes.button);
        if self.hovered(HitAction::CancelRemoval) {
            canvas.fill(cells.cancel, 6.0, &brushes.hover);
        }
        canvas.text(
            strings.cancel,
            &canvas.fonts.button,
            cells.cancel,
            &brushes.text,
        );
        canvas.fill(cells.confirm, 6.0, &brushes.error);
        if self.hovered(HitAction::ConfirmRemoval) {
            canvas.outline(cells.confirm, 6.0, 1.5, &brushes.text);
        }
        canvas.text(
            strings.remove,
            &canvas.fonts.button_strong,
            cells.confirm,
            &brushes.error_text,
        );
    }

    fn hit_row(&self, hit: &SearchHit, highlighted: bool, rect: RectF) {
        let (canvas, strings) = (&self.canvas, self.vm.strings);
        let brushes = &canvas.brushes;
        canvas.row_background(rect, highlighted);
        let entry = &hit.entry;
        let value = if hit.already_added {
            Some(strings.already_added.to_owned())
        } else {
            memory(entry.memory_bytes, self.vm.locale)
        };
        let cells = hit_cells(rect, value.is_some());
        let (name, sub) = split_label(cells.label);
        canvas.text(
            &entry.display_name,
            &canvas.fonts.label,
            name,
            if hit.already_added {
                &brushes.muted
            } else {
                &brushes.text
            },
        );
        let origin = kind_and_id(entry.target.kind, &entry.target.id, strings);
        let instances = if entry.instances > 1 {
            format!(" · {} {}", entry.instances, strings.processes_suffix)
        } else {
            String::new()
        };
        canvas.text_with_tail(
            (&origin, &brushes.muted),
            (&instances, &brushes.muted),
            &canvas.fonts.sub,
            sub,
        );
        if let Some(value) = value {
            canvas.text(&value, &canvas.fonts.value, cells.value, &brushes.muted);
        }
    }
}

fn switch_look(on: bool) -> SwitchLook {
    if on { SwitchLook::On } else { SwitchLook::Off }
}
