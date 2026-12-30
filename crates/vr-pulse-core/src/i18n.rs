use crate::config::LanguagePreference;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locale {
    Es,
    En,
}

impl Locale {
    pub fn resolve(pref: LanguagePreference, system_is_spanish: bool) -> Self {
        match pref {
            LanguagePreference::Auto => {
                if system_is_spanish {
                    Self::Es
                } else {
                    Self::En
                }
            }
            LanguagePreference::Es => Self::Es,
            LanguagePreference::En => Self::En,
        }
    }
}

pub struct Strings {
    pub app_title: &'static str,
    pub settings_title: &'static str,
    pub vr_mode: &'static str,
    pub status_inactive: &'static str,
    pub status_active: &'static str,
    pub free_suffix: &'static str,
    pub paused_suffix: &'static str,
    pub wifi_scan_off: &'static str,
    pub autostart_windows: &'static str,
    pub autostart_vr: &'static str,
    pub wifi_block_scan: &'static str,
    pub timer_half_ms: &'static str,
    pub vr_high_priority: &'static str,
    pub wsl_shutdown: &'static str,
    pub section_pause_targets: &'static str,
    pub add_placeholder: &'static str,
    pub exit_delay: &'static str,
    pub language_label: &'static str,
    pub open_config: &'static str,
    pub check_updates: &'static str,
    pub checking_updates: &'static str,
    pub up_to_date: &'static str,
    pub downloading_update: &'static str,
    pub restore_system: &'static str,
    pub open_logs: &'static str,
    pub menu_toggle_vr: &'static str,
    pub menu_settings: &'static str,
    pub menu_restore: &'static str,
    pub menu_quit: &'static str,
    pub tray_idle: &'static str,
    pub tray_active: &'static str,
    pub tray_update_prefix: &'static str,
}

pub fn strings(locale: Locale) -> &'static Strings {
    match locale {
        Locale::Es => &ES_STRINGS,
        Locale::En => &EN_STRINGS,
    }
}

static ES_STRINGS: Strings = Strings {
    app_title: "VR Pulse",
    settings_title: "Ajustes",
    vr_mode: "Modo VR",
    status_inactive: "Inactivo",
    status_active: "Activo",
    free_suffix: "GB libres",
    paused_suffix: "pausados",
    wifi_scan_off: "Wi-Fi Scan OFF",
    autostart_windows: "Iniciar con Windows",
    autostart_vr: "Auto-activar con VR",
    wifi_block_scan: "Bloquear escaneo Wi-Fi",
    timer_half_ms: "Timer 0,5 ms en VR",
    vr_high_priority: "Prioridad alta en VR",
    wsl_shutdown: "Apagar WSL2 al activar",
    section_pause_targets: "Pausar en Modo VR",
    add_placeholder: "Añadir servicio o .exe…",
    exit_delay: "Retraso al salir de VR",
    language_label: "Idioma",
    open_config: "Abrir config.toml",
    check_updates: "Buscar actualizaciones",
    checking_updates: "Comprobando…",
    up_to_date: "Al día",
    downloading_update: "Descargando",
    restore_system: "Restaurar estado del sistema",
    open_logs: "Abrir logs",
    menu_toggle_vr: "Activar / Desactivar Modo VR",
    menu_settings: "Ajustes",
    menu_restore: "Restaurar estado",
    menu_quit: "Salir",
    tray_idle: "VR Pulse",
    tray_active: "VR Pulse · Modo VR Activo",
    tray_update_prefix: "VR Pulse · Actualización",
};

static EN_STRINGS: Strings = Strings {
    app_title: "VR Pulse",
    settings_title: "Settings",
    vr_mode: "VR Mode",
    status_inactive: "Inactive",
    status_active: "Active",
    free_suffix: "GB free",
    paused_suffix: "paused",
    wifi_scan_off: "Wi-Fi Scan OFF",
    autostart_windows: "Start with Windows",
    autostart_vr: "Auto-enable for VR",
    wifi_block_scan: "Block Wi-Fi scanning",
    timer_half_ms: "0.5 ms timer in VR",
    vr_high_priority: "High priority in VR",
    wsl_shutdown: "Shut down WSL2 in VR",
    section_pause_targets: "Pause in VR Mode",
    add_placeholder: "Add service or .exe…",
    exit_delay: "VR exit delay",
    language_label: "Language",
    open_config: "Open config.toml",
    check_updates: "Check for updates",
    checking_updates: "Checking…",
    up_to_date: "Up to date",
    downloading_update: "Downloading",
    restore_system: "Restore system state",
    open_logs: "Open logs",
    menu_toggle_vr: "Toggle VR Mode",
    menu_settings: "Settings",
    menu_restore: "Restore state",
    menu_quit: "Quit",
    tray_idle: "VR Pulse",
    tray_active: "VR Pulse · VR Mode Active",
    tray_update_prefix: "VR Pulse · Update",
};
