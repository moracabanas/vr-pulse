use crate::layout::{
    ComputedLayout, HitAction, LayoutInput, MAX_HEIGHT_DIP, PAGE_LIST_TOP_DIP, PageGeometry,
    ViewMode, compute_layout, hit_test, page_height_for,
};
use crate::live_host::{BgEvent, LiveHost};
use crate::pause_page::{PageEffect, PageInput, PageRow, PausePage};
use crate::placement::{Screen, screen_under_cursor, usable_height_dip};
use crate::renderer::{FlyoutRenderer, RenderViewModel, UpdateUiState};
use crate::session::SessionEvent;
use crate::session_view::{SessionMirror, SessionPhase, SwitchIntent, hero_view};
use crate::theme::Palette;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use vr_pulse_core::config::AppConfig;
use vr_pulse_core::engine::EngineStatus;
use vr_pulse_core::i18n::{Locale, Strings, strings};
use vr_pulse_core::ports::TelemetrySnapshot;
use vr_pulse_core::updater::UpdateAvailability;
use vr_pulse_win::paths::{config_file_path, log_file_path};
use vr_pulse_win::shell_open::open_path_in_default_app;
use vr_pulse_win::updater_net::launch_silent_installer_upgrade;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP};

const WHEEL_DIP_PER_UNIT: f32 = 0.5;
const TRAY_ECHO_WINDOW: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Place,
    Show,
    Hide,
    Focus,
    SyncEdit,
    SetEditText(String),
    Repaint,
    StartAnimation,
    StopAnimation,
    TrimMemory,
    QuitLoop,
}

pub struct FlyoutState {
    pub config: AppConfig,
    pub session: SessionMirror,
    pub telemetry: TelemetrySnapshot,
    pub update_state: UpdateUiState,
    pub palette: Palette,
    pub system_is_spanish: bool,
    pub visible: bool,
    pub host: Option<LiveHost>,
    pub fixed_screen: Option<Screen>,
    pub effects: Vec<Effect>,
    view: ViewMode,
    hovered: Option<HitAction>,
    last_mouse: Option<(f32, f32)>,
    settings_scroll: f32,
    page: Option<PausePage>,
    page_height: f32,
    page_generation: u64,
    max_height: f32,
    animating: bool,
    pending_installer: Option<PathBuf>,
    last_tray_click: Option<Instant>,
    renderer: Option<FlyoutRenderer>,
}

impl FlyoutState {
    pub fn new(
        config: AppConfig,
        palette: Palette,
        system_is_spanish: bool,
        host: Option<LiveHost>,
    ) -> Self {
        Self {
            config,
            session: SessionMirror::default(),
            telemetry: TelemetrySnapshot::default(),
            update_state: UpdateUiState::Idle,
            palette,
            system_is_spanish,
            visible: false,
            host,
            fixed_screen: None,
            effects: Vec::new(),
            view: ViewMode::Main,
            hovered: None,
            last_mouse: None,
            settings_scroll: 0.0,
            page: None,
            page_height: 0.0,
            page_generation: 0,
            max_height: MAX_HEIGHT_DIP,
            animating: false,
            pending_installer: None,
            last_tray_click: None,
            renderer: None,
        }
    }

    pub fn locale(&self) -> Locale {
        Locale::resolve(self.config.language, self.system_is_spanish)
    }

    pub fn strings(&self) -> &'static Strings {
        strings(self.locale())
    }

    pub fn view(&self) -> ViewMode {
        self.view
    }

    pub fn page_generation(&self) -> u64 {
        self.page_generation
    }

    pub fn page_rows(&self) -> &[PageRow] {
        self.page.as_ref().map_or(&[], PausePage::rows)
    }

    pub fn screen(&self) -> Screen {
        self.fixed_screen.unwrap_or_else(screen_under_cursor)
    }

    pub fn layout(&self) -> ComputedLayout {
        compute_layout(&LayoutInput {
            view: self.view,
            has_update_pill: matches!(
                self.update_state,
                UpdateUiState::Available(_) | UpdateUiState::Downloading { .. }
            ),
            scroll_y: match &self.page {
                Some(page) => page.scroll(),
                None => self.settings_scroll,
            },
            max_height: self.max_height,
            page: self.page.as_ref().map(|page| PageGeometry {
                rows: page.rows(),
                height: self.page_height,
            }),
        })
    }

    pub fn repaint(&mut self) {
        if self.visible {
            self.effects.push(Effect::Repaint);
        }
    }

    fn log(&self, line: &str) {
        if let Some(host) = &self.host {
            host.log(line);
        }
    }

    pub fn sync_tray(&mut self) {
        let text = self.strings();
        let active = self.session.is_active();
        let update = match &self.update_state {
            UpdateUiState::Available(manifest) => Some(manifest.version.clone()),
            UpdateUiState::Downloading { version, .. } => Some(version.clone()),
            _ => None,
        };
        if let Some(host) = &mut self.host {
            host.sync_tray(active, update.as_deref(), text);
        }
    }

    pub fn refresh_telemetry(&mut self) {
        let wifi_scan_blocked = matches!(
            self.session.status,
            EngineStatus::Active {
                wifi_scan_blocked: true,
                ..
            }
        );
        if let Some(host) = &self.host {
            self.telemetry = host.sample_telemetry(wifi_scan_blocked);
        }
    }

    fn save_config(&mut self) {
        if let Some(host) = &mut self.host {
            host.save_config(&self.config);
        }
    }

    fn reload_config(&mut self) {
        let reloaded = self
            .host
            .as_mut()
            .and_then(LiveHost::reload_config_if_modified);
        if let Some(config) = reloaded {
            self.config = config;
            self.sync_tray();
            self.page_input(PageInput::ConfigChanged);
            self.effects.push(Effect::SyncEdit);
        }
    }

    pub fn on_refresh_timer(&mut self) {
        if self.visible {
            self.reload_config();
            self.refresh_telemetry();
            self.repaint();
        }
    }

    pub fn show(&mut self, view: ViewMode) {
        self.reload_config();
        if self.host.is_some() {
            self.palette = Palette::for_system();
        }
        self.refresh_telemetry();
        self.visible = true;
        self.session.settle_bar();
        self.arrange(view);
        self.effects.extend([Effect::Show, Effect::Focus]);
        self.sync_animation();
    }

    pub fn hide(&mut self) {
        if !self.visible {
            return;
        }
        self.visible = false;
        self.close_page();
        self.hovered = None;
        self.last_mouse = None;
        if let Some(renderer) = &mut self.renderer {
            renderer.release_target();
        }
        self.sync_animation();
        self.effects
            .extend([Effect::Hide, Effect::SyncEdit, Effect::TrimMemory]);
    }

    fn close_page(&mut self) {
        self.page = None;
        self.page_generation += 1;
    }

    pub fn go_to(&mut self, view: ViewMode) {
        self.arrange(view);
        self.effects.push(Effect::Focus);
    }

    fn arrange(&mut self, view: ViewMode) {
        self.close_page();
        self.view = view;
        self.settings_scroll = 0.0;
        self.hovered = None;
        self.refresh_max_height();
        if view == ViewMode::PauseList {
            let mut page = PausePage::open(self.page_generation, 0.0, &self.config);
            self.page_height = page_height_for(page.rows(), self.max_height);
            page.set_viewport(self.page_height - PAGE_LIST_TOP_DIP);
            if let Some(host) = &self.host {
                host.load_catalog(page.generation());
            }
            self.page = Some(page);
        }
        self.effects.extend([
            Effect::SetEditText(String::new()),
            Effect::Place,
            Effect::SyncEdit,
        ]);
        self.repaint();
    }

    fn refresh_max_height(&mut self) {
        self.max_height = usable_height_dip(self.screen()).min(MAX_HEIGHT_DIP);
    }

    pub fn on_monitor_changed(&mut self) {
        if !self.visible {
            return;
        }
        self.refresh_max_height();
        let height = self.page_height.min(self.max_height);
        if let Some(page) = &mut self.page {
            page.set_viewport(height - PAGE_LIST_TOP_DIP);
        }
        self.effects.extend([Effect::Place, Effect::SyncEdit]);
        self.repaint();
    }

    pub fn on_theme_changed(&mut self) {
        if self.host.is_some() {
            self.palette = Palette::for_system();
        }
        self.sync_tray();
        self.effects.push(Effect::SyncEdit);
        self.repaint();
    }

    pub fn page_input(&mut self, input: PageInput) {
        let Some(page) = &mut self.page else {
            return;
        };
        let generation = page.generation();
        for effect in page.reduce(input, &mut self.config) {
            match effect {
                PageEffect::SaveConfig => self.save_config(),
                PageEffect::ClearSearchField => {
                    self.effects.push(Effect::SetEditText(String::new()));
                }
                PageEffect::LoadInstalledApps => {
                    if let Some(host) = &self.host {
                        host.load_installed_apps(generation);
                    }
                }
                PageEffect::LeavePage => {
                    self.go_to(ViewMode::Settings);
                    return;
                }
                PageEffect::Log(line) => self.log(&line),
            }
        }
        self.refresh_hover();
        self.repaint();
    }

    fn refresh_hover(&mut self) {
        self.hovered = self
            .last_mouse
            .and_then(|(x, y)| hit_test(&self.layout(), x, y));
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) {
        if self.last_mouse == Some((x, y)) {
            return;
        }
        self.last_mouse = Some((x, y));
        let before = self.hovered;
        self.refresh_hover();
        if self.hovered != before {
            if let Some(HitAction::AddHit(row)) = self.hovered {
                self.page_input(PageInput::HoverHit(row));
            }
            self.repaint();
        }
    }

    pub fn on_mouse_leave(&mut self) {
        self.last_mouse = None;
        if self.hovered.take().is_some() {
            self.repaint();
        }
    }

    pub fn on_click(&mut self, x: f32, y: f32, at_ms: u32) {
        match hit_test(&self.layout(), x, y) {
            Some(action) => self.run_action(action, at_ms),
            None => self.page_input(PageInput::ClickElsewhere),
        }
    }

    pub fn on_wheel(&mut self, delta: f32) {
        let distance = -delta * WHEEL_DIP_PER_UNIT;
        match self.view {
            ViewMode::Main => {}
            ViewMode::Settings => {
                let max_scroll = self.layout().max_scroll;
                self.settings_scroll = (self.settings_scroll + distance).clamp(0.0, max_scroll);
                self.refresh_hover();
                self.repaint();
            }
            ViewMode::PauseList => self.page_input(PageInput::ScrollBy(distance)),
        }
    }

    pub fn on_key(&mut self, key: u16) {
        let input = [
            (VK_ESCAPE, PageInput::Escape),
            (VK_RETURN, PageInput::Submit),
            (VK_UP, PageInput::MoveHighlight(-1)),
            (VK_DOWN, PageInput::MoveHighlight(1)),
        ]
        .into_iter()
        .find(|(candidate, _)| candidate.0 == key)
        .map(|(_, input)| input);
        let Some(input) = input else {
            return;
        };
        match self.view {
            ViewMode::PauseList => self.page_input(input),
            ViewMode::Settings if key == VK_ESCAPE.0 => self.go_to(ViewMode::Main),
            ViewMode::Main if key == VK_ESCAPE.0 => self.hide(),
            _ => {}
        }
    }

    pub fn on_deactivated(&mut self) {
        if self.host.is_some() {
            self.hide();
        }
    }

    pub fn on_tray_click(&mut self) {
        let now = Instant::now();
        let echo = self
            .last_tray_click
            .is_some_and(|last| now.duration_since(last) < TRAY_ECHO_WINDOW);
        self.last_tray_click = Some(now);
        if echo {
            return;
        }
        if self.visible {
            self.hide();
        } else {
            self.show(ViewMode::Main);
        }
    }

    pub fn toggle_vr(&mut self) {
        self.run_switch_intent(self.session.switch_intent());
    }

    fn run_switch_intent(&mut self, intent: SwitchIntent) {
        let Some(host) = &self.host else {
            return;
        };
        match intent {
            SwitchIntent::TurnOn => {
                let op = host.session().turn_on();
                self.session.started(SessionPhase::TurningOn, op);
            }
            SwitchIntent::TurnOff => {
                let op = host.session().turn_off();
                self.session.started(SessionPhase::TurningOff, op);
            }
            SwitchIntent::Cancel => {
                host.session().cancel_activation();
                self.session.cancelling();
            }
            SwitchIntent::Ignore => return,
        }
        self.sync_animation();
        self.repaint();
    }

    pub fn emergency_restore(&mut self) {
        if let Some(host) = &self.host {
            let op = host.session().emergency_restore();
            self.session.superseded_by(op);
            self.sync_animation();
            self.repaint();
        }
    }

    fn sync_animation(&mut self) {
        let wanted = self.visible && self.session.bar_is_moving();
        if wanted == self.animating {
            return;
        }
        self.animating = wanted;
        self.effects.push(if wanted {
            Effect::StartAnimation
        } else {
            Effect::StopAnimation
        });
    }

    pub fn on_animation_frame(&mut self) {
        self.session.advance_bar();
        self.sync_animation();
        self.repaint();
    }

    pub fn run_action(&mut self, action: HitAction, at_ms: u32) {
        match action {
            HitAction::OpenSettings | HitAction::BackToSettings => self.go_to(ViewMode::Settings),
            HitAction::BackToMain => self.go_to(ViewMode::Main),
            HitAction::OpenPauseList => self.go_to(ViewMode::PauseList),
            HitAction::TriggerUpdate => self.download_available_update(),
            HitAction::CheckUpdatesManual => {
                if matches!(self.update_state, UpdateUiState::Available(_)) {
                    self.download_available_update();
                } else {
                    self.check_updates();
                }
            }
            HitAction::ToggleVrMode => self.toggle_vr(),
            HitAction::EmergencyRestore => self.emergency_restore(),
            HitAction::ToggleAutostartWindows => {
                let target = !self.config.autostart_with_windows;
                if self
                    .host
                    .as_ref()
                    .is_some_and(|host| host.set_autostart(target))
                {
                    self.change_config(|config| config.autostart_with_windows = target);
                }
            }
            HitAction::ToggleAutostartVr => self.change_config(|config| {
                config.autostart_with_vr_games = !config.autostart_with_vr_games;
            }),
            HitAction::ToggleWifiScan => self.change_config(|config| {
                config.wifi_disable_bg_scan = !config.wifi_disable_bg_scan;
                config.wifi_media_streaming_mode = config.wifi_disable_bg_scan;
            }),
            HitAction::ToggleTimerHalfMs => self.change_config(|config| {
                config.timer_half_ms_enabled = !config.timer_half_ms_enabled;
            }),
            HitAction::ToggleHighPriority => self.change_config(|config| {
                config.boost_vr_priority = !config.boost_vr_priority;
            }),
            HitAction::ToggleWslShutdown => self.change_config(|config| {
                config.shutdown_wsl_on_vr = !config.shutdown_wsl_on_vr;
            }),
            HitAction::CycleHysteresis => self.change_config(AppConfig::cycle_hysteresis),
            HitAction::CycleLanguage => {
                self.change_config(|config| config.language = config.language.next());
                self.sync_tray();
            }
            HitAction::OpenConfigToml => {
                self.save_config();
                self.open_file(config_file_path());
            }
            HitAction::OpenLogs => {
                self.log("opened log file from settings");
                self.open_file(log_file_path());
            }
            HitAction::FocusSearch => {
                self.page_input(PageInput::ClickElsewhere);
                self.effects.push(Effect::Focus);
            }
            HitAction::ToggleTarget(row) => self.page_input(PageInput::ToggleTarget(row)),
            HitAction::AskRemoval(row) => self.page_input(PageInput::AskRemoval { row, at_ms }),
            HitAction::CancelRemoval => self.page_input(PageInput::ClickElsewhere),
            HitAction::ConfirmRemoval => self.page_input(PageInput::ConfirmRemoval { at_ms }),
            HitAction::AddHit(row) => self.page_input(PageInput::AddHit(row)),
            HitAction::WidenSearch => self.page_input(PageInput::Widen),
            HitAction::AddVrExecutable => self.page_input(PageInput::AddVrExecutable),
        }
    }

    fn change_config(&mut self, change: impl FnOnce(&mut AppConfig)) {
        change(&mut self.config);
        self.save_config();
        self.repaint();
    }

    fn open_file(&mut self, path: PathBuf) {
        if self.host.is_some() {
            let _ = open_path_in_default_app(&path);
            self.hide();
        }
    }

    fn check_updates(&mut self) {
        let busy = matches!(
            self.update_state,
            UpdateUiState::Checking | UpdateUiState::Downloading { .. }
        );
        if let Some(host) = &self.host
            && !busy
        {
            host.check_updates();
            self.update_state = UpdateUiState::Checking;
            self.repaint();
        }
    }

    fn download_available_update(&mut self) {
        if let UpdateUiState::Available(manifest) = &self.update_state
            && let Some(host) = &self.host
        {
            let manifest = manifest.clone();
            let version = manifest.version.clone();
            host.download_update(manifest);
            self.set_update_state(UpdateUiState::Downloading {
                version,
                percent: 0,
            });
        }
    }

    fn set_update_state(&mut self, update_state: UpdateUiState) {
        self.update_state = update_state;
        self.sync_tray();
        self.repaint();
    }

    pub fn drain_events(&mut self) {
        while let Some(event) = self.host.as_ref().and_then(LiveHost::next_event) {
            self.on_event(event);
        }
    }

    fn on_event(&mut self, event: BgEvent) {
        match event {
            BgEvent::Session(SessionEvent::ReadyForUpdate) => self.launch_installer(),
            BgEvent::Session(event) => self.on_session_event(event),
            BgEvent::UpdateChecked(Ok(UpdateAvailability::Available(manifest))) => {
                self.log(&format!("update available: v{}", manifest.version));
                self.set_update_state(UpdateUiState::Available(manifest));
            }
            BgEvent::UpdateChecked(Ok(UpdateAvailability::UpToDate)) => {
                self.set_update_state(UpdateUiState::UpToDate);
            }
            BgEvent::UpdateChecked(Err(message)) => {
                self.log(&format!("update check failed: {message}"));
                if self.update_state == UpdateUiState::Checking {
                    self.set_update_state(UpdateUiState::Error(message));
                }
            }
            BgEvent::UpdateProgress { version, percent } => {
                self.update_state = UpdateUiState::Downloading { version, percent };
                self.repaint();
            }
            BgEvent::UpdateReady(Ok(installer)) => {
                self.log(&format!(
                    "verified update installer ready: {}",
                    installer.display()
                ));
                self.pending_installer = Some(installer);
                if let Some(host) = &self.host {
                    let op = host.session().prepare_update();
                    self.session.superseded_by(op);
                    self.repaint();
                }
            }
            BgEvent::UpdateReady(Err(message)) => {
                self.log(&format!("update download/verify failed: {message}"));
                self.set_update_state(UpdateUiState::Error(message));
            }
            BgEvent::CatalogLoaded {
                generation,
                catalog,
            } => self.page_input(PageInput::CatalogLoaded {
                generation,
                catalog,
            }),
            BgEvent::InstalledLoaded { generation, apps } => {
                self.page_input(PageInput::InstalledLoaded { generation, apps });
            }
        }
    }

    fn on_session_event(&mut self, event: SessionEvent) {
        let settled = matches!(event, SessionEvent::Finished { .. });
        let follow_up = self.session.apply(event);
        if settled {
            self.refresh_telemetry();
            self.sync_tray();
        }
        self.run_switch_intent(follow_up);
        if !self.visible {
            self.session.settle_bar();
        }
        self.sync_animation();
        self.repaint();
    }

    fn launch_installer(&mut self) {
        let (Some(installer), Some(host)) = (self.pending_installer.take(), &self.host) else {
            return;
        };
        match launch_silent_installer_upgrade(&installer) {
            Ok(()) => {
                host.stop_threads();
                self.effects.push(Effect::QuitLoop);
            }
            Err(err) => {
                host.session().resume_after_failed_update();
                host.log(&format!("installer launch error: {err}"));
                self.set_update_state(UpdateUiState::Error(err.to_string()));
            }
        }
    }

    pub fn paint(&mut self, hwnd: HWND, size: D2D_SIZE_U, dpi: f32) {
        let layout = self.layout();
        let locale = self.locale();
        let view_model = RenderViewModel {
            layout: &layout,
            palette: self.palette,
            strings: strings(locale),
            locale,
            config: &self.config,
            hero: hero_view(
                &self.session,
                &self.config,
                self.telemetry.free_ram_gb,
                strings(locale),
                locale,
            ),
            update_state: &self.update_state,
            hovered: self.hovered,
            page: self.page.as_ref(),
        };
        if self.renderer.is_none() {
            self.renderer = FlyoutRenderer::new().ok();
        }
        if let Some(renderer) = &mut self.renderer {
            let _ = renderer.paint(hwnd, size, dpi, &view_model);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vr_pulse_core::catalog::Catalog;

    fn hidden_state() -> FlyoutState {
        let mut state = FlyoutState::new(AppConfig::default(), Palette::dark(), true, None);
        state.fixed_screen = Some(Screen {
            work: windows::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            },
            scale: 1.0,
        });
        state
    }

    fn state() -> FlyoutState {
        let mut state = hidden_state();
        state.show(ViewMode::Main);
        state.effects.clear();
        state
    }

    #[test]
    fn escape_walks_back_from_the_page_to_a_hidden_window() {
        let mut state = state();
        state.run_action(HitAction::OpenPauseList, 0);
        assert_eq!(state.view(), ViewMode::PauseList);
        state.on_key(VK_ESCAPE.0);
        assert_eq!(state.view(), ViewMode::Settings);
        state.on_key(VK_ESCAPE.0);
        assert_eq!(state.view(), ViewMode::Main);
        state.on_key(VK_ESCAPE.0);
        assert!(!state.visible);
        assert!(state.effects.contains(&Effect::Hide));
    }

    #[test]
    fn the_window_is_shown_before_it_takes_the_focus() {
        let mut state = hidden_state();
        state.show(ViewMode::Settings);
        let position = |wanted: Effect| state.effects.iter().position(|item| *item == wanted);
        assert!(position(Effect::Place) < position(Effect::Show));
        assert!(position(Effect::Show) < position(Effect::Focus));
    }

    #[test]
    fn the_page_height_never_changes_while_searching() {
        let mut state = state();
        state.go_to(ViewMode::PauseList);
        let height = state.layout().height;
        let generation = state.page_generation();
        state.page_input(PageInput::CatalogLoaded {
            generation,
            catalog: Catalog::default(),
        });
        for query in ["s", "st", "zzzz", ""] {
            state.effects.clear();
            state.page_input(PageInput::QueryChanged(query.to_owned()));
            assert_eq!(state.layout().height, height);
            assert!(!state.effects.contains(&Effect::Place));
        }
    }

    #[test]
    fn hiding_drops_the_page_and_ignores_late_results() {
        let mut state = state();
        state.go_to(ViewMode::PauseList);
        let generation = state.page_generation();
        state.hide();
        assert!(state.page.is_none());
        assert_ne!(state.page_generation(), generation);
        state.page_input(PageInput::CatalogLoaded {
            generation,
            catalog: Catalog::default(),
        });
        assert!(state.page.is_none());
    }

    #[test]
    fn the_animation_timer_only_runs_while_visible_and_moving() {
        let mut state = state();
        let step = |index| {
            SessionEvent::Step(vr_pulse_core::progress::StepProgress {
                step: vr_pulse_core::progress::SessionStep::TuneWifi,
                index,
                total: 4,
            })
        };
        state.on_session_event(step(1));
        assert!(state.effects.contains(&Effect::StartAnimation));
        for _ in 0..60 {
            state.on_animation_frame();
        }
        assert!(state.effects.contains(&Effect::StopAnimation));
        state.on_session_event(step(2));
        state.effects.clear();
        state.hide();
        assert!(state.effects.contains(&Effect::StopAnimation));
        state.effects.clear();
        state.on_session_event(step(3));
        assert!(state.effects.is_empty());
    }

    #[test]
    fn one_physical_tray_click_toggles_once() {
        let mut state = hidden_state();
        state.on_tray_click();
        state.on_tray_click();
        assert!(state.visible);
    }
}
