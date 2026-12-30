use crate::edit_control;
use crate::flyout::{self, Windows, with_state};
use crate::layout::{HitAction, ViewMode};
use crate::pause_page::{PageInput, PageRow};
use crate::placement::{Screen, screen_under_cursor};
use crate::renderer::UpdateUiState;
use crate::session::SessionEvent;
use crate::state::FlyoutState;
use crate::theme::Palette;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};
use vr_pulse_core::catalog::{Catalog, CatalogEntry, TargetRef};
use vr_pulse_core::config::{AppConfig, LanguagePreference};
use vr_pulse_core::engine::{EngineStatus, TriggerSource};
use vr_pulse_core::ports::TelemetrySnapshot;
use vr_pulse_core::progress::{SessionStep, StepProgress};
use vr_pulse_core::updater::UpdateManifest;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, DispatchMessageW, GetWindowRect, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};

const PW_RENDERFULLCONTENT: u32 = 2;
const SETTLE_TIME: Duration = Duration::from_millis(70);
const SETTLE_LIMIT: Duration = Duration::from_secs(2);
const LONG_SERVICE_NAME: &str = "Un servicio con un nombre larguísimo que no cabe en su columna";
const MEGABYTE: u64 = 1024 * 1024;

type Scene = (&'static str, fn(&Windows));

const SCENES: &[Scene] = &[
    ("main-idle", |_| {}),
    ("main-update-available", |_| {
        with_state(|state| state.update_state = UpdateUiState::Available(sample_update()));
    }),
    ("main-turning-on", |_| show_step(pause("WSearch"), 5, 13)),
    ("main-turning-off", |_| {
        finish(active_status(7, &[]));
        show_step(resume("ApolloService"), 8, 11);
    }),
    ("main-active", |_| finish(active_status(7, &[]))),
    ("main-active-with-failure", |_| {
        finish(active_status(6, &["WSearch"]));
    }),
    ("main-inactive-with-failure", |_| {
        apply(SessionEvent::Finished {
            op: 0,
            status: EngineStatus::Inactive,
            failed_restores: vec![TargetRef::service("WSearch")],
        });
    }),
    ("settings", |_| {
        with_state(|state| state.go_to(ViewMode::Settings));
    }),
    ("pause-list", |_| open_page()),
    ("pause-list-pending-removal", |_| {
        open_page();
        with_state(|state| state.run_action(HitAction::AskRemoval(0), 0));
    }),
    ("pause-list-many-scrolled", |_| {
        with_state(|state| add_many_targets(&mut state.config));
        open_page();
        with_state(|state| state.on_wheel(-1500.0));
        with_state(|state| state.on_wheel(120.0));
    }),
    ("pause-list-long-name-pending-removal", |_| {
        with_state(|state| add_many_targets(&mut state.config));
        open_page();
        with_state(|state| state.on_wheel(-1500.0));
        with_state(|state| {
            let long_row = state.page_rows().iter().position(
                |row| matches!(row, PageRow::Target(item) if item.label == LONG_SERVICE_NAME),
            );
            if let Some(row) = long_row {
                state.run_action(HitAction::AskRemoval(row), 0);
            }
        });
    }),
    ("search-running", |windows| search(windows, "ste")),
    ("search-already-added", |windows| search(windows, "par")),
    ("search-everything", |windows| {
        search(windows, "ste");
        widen();
        page_input(|generation| PageInput::InstalledLoaded {
            generation,
            apps: installed_apps(),
        });
    }),
    ("search-everything-loading", |windows| {
        search(windows, "notion");
        widen();
    }),
    ("search-no-results", |windows| search(windows, "zzz")),
    ("search-vr-executable", |windows| {
        search(windows, "vr:hlvr");
    }),
];

const VARIANTS: &[(&str, LanguagePreference, bool)] = &[
    ("es-dark", LanguagePreference::Es, true),
    ("en-dark", LanguagePreference::En, true),
    ("es-light", LanguagePreference::Es, false),
];

pub fn run(out_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(out_dir).map_err(|err| format!("create {}: {err}", out_dir.display()))?;
    let windows = flyout::create_windows()?;
    let _ = unsafe { EnableWindow(windows.flyout, false) };
    let screen = screen_under_cursor();
    for (variant, language, dark) in VARIANTS {
        for (scene, arrange) in SCENES {
            flyout::install_state(Some(fixture_state(screen, *language, *dark)));
            with_state(|state| state.show(ViewMode::Main));
            arrange(&windows);
            pump_messages();
            with_state(|state| {
                state.session.settle_bar();
                state.repaint();
            });
            if !pump_messages() {
                return Err(format!("{variant}-{scene} never stops repainting"));
            }
            let path = out_dir.join(format!("{variant}-{scene}.bmp"));
            save_window_bmp(windows.flyout, &path)?;
            with_state(FlyoutState::hide);
        }
    }
    flyout::install_state(None);
    let _ = unsafe { DestroyWindow(windows.flyout) };
    Ok(())
}

fn fixture_state(screen: Screen, language: LanguagePreference, dark: bool) -> FlyoutState {
    let mut config = AppConfig {
        language,
        ..AppConfig::default()
    };
    let _ = config.add_catalog_entry(&entry(TargetRef::service("gemini"), "gemini", 1, 0));
    let palette = if dark {
        Palette::dark()
    } else {
        Palette::light()
    };
    let mut state = FlyoutState::new(config, palette, true, None);
    state.fixed_screen = Some(screen);
    state.telemetry = TelemetrySnapshot {
        free_ram_gb: 21.4,
        app_ram_mb: 5.0,
        wifi_bg_scan_blocked: false,
    };
    state
}

fn entry(target: TargetRef, name: &str, instances: u32, megabytes: u64) -> CatalogEntry {
    CatalogEntry {
        target,
        display_name: name.to_owned(),
        running: instances > 0,
        instances,
        memory_bytes: megabytes * MEGABYTE,
    }
}

fn service(id: &str, name: &str, megabytes: u64) -> CatalogEntry {
    entry(
        TargetRef::service(id),
        name,
        u32::from(megabytes > 0),
        megabytes,
    )
}

fn fixture_catalog() -> Catalog {
    Catalog::new(
        vec![
            service("Parsec", "Parsec", 24),
            service("ApolloService", "Apollo Service", 31),
            service("MISS", "Moonlight Internet Streaming", 8),
            service("GSv6FwdSvc", "GameStream IPv6 Forwarder", 4),
            service("CloudflareWARP", "Cloudflare WARP", 90),
            service("WSearch", "Windows Search", 62),
            service("MixedRealityLinkSvc", "Mixed Reality Link", 12),
            service("Steam Client Service", "Steam Client Service", 20),
            service("SteamCompat", "Steam Compatibility Helper", 0),
            service("LongNamedBackgroundService", LONG_SERVICE_NAME, 1),
            service("Background01", "Background service 01", 1),
            service("Background02", "Background service 02", 1),
        ],
        vec![
            entry(TargetRef::app("steam.exe"), "Steam", 9, 1126),
            entry(
                TargetRef::app("SteelSeriesGGClientWithAVeryLongExecutableName.exe"),
                "SteelSeries GG Client for Windows, Professional Edition",
                14,
                345,
            ),
            entry(TargetRef::app("parsecd.exe"), "parsecd", 2, 51),
        ],
    )
}

fn installed_apps() -> Vec<CatalogEntry> {
    vec![
        entry(TargetRef::app("steamlink.exe"), "Steam Link", 0, 0),
        entry(
            TargetRef::app("SteamworksHelper.exe"),
            "Steamworks SDK",
            0,
            0,
        ),
    ]
}

fn add_many_targets(config: &mut AppConfig) {
    let _ = config.add_catalog_entry(&service("LongNamedBackgroundService", LONG_SERVICE_NAME, 1));
    for index in 1..=20 {
        let _ = config.add_catalog_entry(&service(
            &format!("Background{index:02}"),
            &format!("Background service {index:02}"),
            1,
        ));
    }
}

fn sample_update() -> UpdateManifest {
    UpdateManifest {
        version: "0.3.0".to_owned(),
        tag: "v0.3.0".to_owned(),
        installer_url: String::new(),
        installer_sha256: String::new(),
        published_at: String::new(),
        notes_es: None,
        notes_en: None,
    }
}

fn active_status(paused_count: usize, failed: &[&str]) -> EngineStatus {
    EngineStatus::Active {
        trigger: TriggerSource::Manual,
        activated_epoch_ms: 0,
        paused_count,
        wifi_scan_blocked: true,
        timer_half_ms: true,
        failed: failed.iter().map(|id| TargetRef::service(*id)).collect(),
    }
}

fn pause(id: &str) -> SessionStep {
    SessionStep::Pause(TargetRef::service(id))
}

fn resume(id: &str) -> SessionStep {
    SessionStep::Resume(TargetRef::service(id))
}

fn apply(event: SessionEvent) {
    with_state(|state| {
        state.session.apply(event);
    });
}

fn show_step(step: SessionStep, index: usize, total: usize) {
    apply(SessionEvent::Step(StepProgress { step, index, total }));
}

fn finish(status: EngineStatus) {
    apply(SessionEvent::Finished {
        op: 0,
        status,
        failed_restores: Vec::new(),
    });
}

fn page_input(input: impl FnOnce(u64) -> PageInput) {
    with_state(|state| {
        let input = input(state.page_generation());
        state.page_input(input);
    });
}

fn open_page() {
    with_state(|state| state.go_to(ViewMode::PauseList));
    page_input(|generation| PageInput::CatalogLoaded {
        generation,
        catalog: fixture_catalog(),
    });
}

fn search(windows: &Windows, query: &str) {
    open_page();
    edit_control::set_text(windows.edit, query);
    pump_messages();
}

fn widen() {
    with_state(|state| {
        let has_widen_row = state
            .page_rows()
            .iter()
            .any(|row| matches!(row, PageRow::WidenSearch { .. }));
        if has_widen_row {
            state.run_action(HitAction::WidenSearch, 0);
        }
    });
}

fn pump_messages() -> bool {
    let started = Instant::now();
    while started.elapsed() < SETTLE_TIME {
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if started.elapsed() > SETTLE_LIMIT {
                return false;
            }
        }
        let _ = unsafe { DwmFlush() };
    }
    true
}

fn save_window_bmp(hwnd: HWND, path: &Path) -> Result<(), String> {
    let (width, height, pixels) =
        read_window_pixels(hwnd).ok_or_else(|| format!("could not read {}", path.display()))?;
    fs::write(path, encode_bmp(width, height, &pixels))
        .map_err(|err| format!("write {}: {err}", path.display()))
}

fn read_window_pixels(hwnd: HWND) -> Option<(i32, i32, Vec<u8>)> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width <= 0 || height <= 0 {
        return None;
    }
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
    let copied = unsafe {
        let screen_dc = GetDC(HWND::default());
        let memory_dc = CreateCompatibleDC(screen_dc);
        let bitmap = CreateCompatibleBitmap(screen_dc, width, height);
        let previous = SelectObject(memory_dc, bitmap);
        let printed =
            PrintWindow(hwnd, memory_dc, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)).as_bool();
        let lines = GetDIBits(
            memory_dc,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        SelectObject(memory_dc, previous);
        let _ = DeleteObject(bitmap);
        let _ = DeleteDC(memory_dc);
        ReleaseDC(HWND::default(), screen_dc);
        printed && lines > 0
    };
    copied.then_some((width, height, pixels))
}

fn encode_bmp(width: i32, height: i32, pixels: &[u8]) -> Vec<u8> {
    const HEADER_BYTES: u32 = 54;
    let image_bytes = pixels.len() as u32;
    let mut out = Vec::with_capacity(HEADER_BYTES as usize + pixels.len());
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(HEADER_BYTES + image_bytes).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&HEADER_BYTES.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&image_bytes.to_le_bytes());
    for value in [2835i32, 2835, 0, 0] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(pixels);
    out
}
