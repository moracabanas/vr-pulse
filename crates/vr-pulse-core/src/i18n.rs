use crate::catalog::TargetKind;
use crate::config::LanguagePreference;
use crate::progress::SessionStep;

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
    pub count_of: &'static str,
    pub search_placeholder: &'static str,
    pub section_running: &'static str,
    pub section_all: &'static str,
    pub search_wider: &'static str,
    pub searching: &'static str,
    pub no_results: &'static str,
    pub already_added: &'static str,
    pub kind_app: &'static str,
    pub kind_service: &'static str,
    pub processes_suffix: &'static str,
    pub missing_target: &'static str,
    pub empty_list: &'static str,
    pub remove: &'static str,
    pub remove_question_prefix: &'static str,
    pub cancel: &'static str,
    pub cancelling: &'static str,
    pub failed_pause_suffix: &'static str,
    pub failed_resume_suffix: &'static str,
    pub vr_exe_prefix: &'static str,
    pub step_wifi: &'static str,
    pub step_timer: &'static str,
    pub step_priority: &'static str,
    pub step_wsl: &'static str,
    pub step_restore_wifi: &'static str,
    pub step_restore_timer: &'static str,
    pub step_restore_priority: &'static str,
    pub step_stop_service: &'static str,
    pub step_close_app: &'static str,
    pub step_start_service: &'static str,
    pub step_open_app: &'static str,
}

impl Strings {
    pub fn remove_question(&self, label: &str) -> String {
        format!("{} {label}?", self.remove_question_prefix)
    }

    pub fn step_text(&self, step: &SessionStep, label: &str) -> String {
        let verb = match step {
            SessionStep::Pause(target) => match target.kind {
                TargetKind::Service => self.step_stop_service,
                TargetKind::App => self.step_close_app,
            },
            SessionStep::Resume(target) => match target.kind {
                TargetKind::Service => self.step_start_service,
                TargetKind::App => self.step_open_app,
            },
            SessionStep::TuneWifi => return self.step_wifi.to_owned(),
            SessionStep::SetTimer => return self.step_timer.to_owned(),
            SessionStep::RaisePriority => return self.step_priority.to_owned(),
            SessionStep::ShutdownWsl => return self.step_wsl.to_owned(),
            SessionStep::RestoreWifi => return self.step_restore_wifi.to_owned(),
            SessionStep::RestoreTimer => return self.step_restore_timer.to_owned(),
            SessionStep::RestorePriority => return self.step_restore_priority.to_owned(),
        };
        format!("{verb} {label}")
    }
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
    count_of: "de",
    search_placeholder: "Buscar app o servicio…",
    section_running: "Abierto ahora",
    section_all: "Todo en este PC",
    search_wider: "Buscar también lo que no está abierto",
    searching: "Buscando…",
    no_results: "Sin resultados",
    already_added: "En la lista",
    kind_app: "App",
    kind_service: "Servicio",
    processes_suffix: "procesos",
    missing_target: "No existe en este PC",
    empty_list: "La lista está vacía",
    remove: "Quitar",
    remove_question_prefix: "¿Quitar",
    cancel: "Cancelar",
    cancelling: "Cancelando…",
    failed_pause_suffix: "sin pausar",
    failed_resume_suffix: "sin restaurar",
    vr_exe_prefix: "Activar Modo VR con",
    step_wifi: "Ajustando el Wi-Fi",
    step_timer: "Ajustando el timer",
    step_priority: "Subiendo la prioridad de VR",
    step_wsl: "Apagando WSL2",
    step_restore_wifi: "Restaurando el Wi-Fi",
    step_restore_timer: "Restaurando el timer",
    step_restore_priority: "Restaurando la prioridad",
    step_stop_service: "Deteniendo",
    step_close_app: "Cerrando",
    step_start_service: "Iniciando",
    step_open_app: "Abriendo",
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
    count_of: "of",
    search_placeholder: "Search apps or services…",
    section_running: "Running now",
    section_all: "Everything on this PC",
    search_wider: "Also search what is not running",
    searching: "Searching…",
    no_results: "No results",
    already_added: "In the list",
    kind_app: "App",
    kind_service: "Service",
    processes_suffix: "processes",
    missing_target: "Not found on this PC",
    empty_list: "The list is empty",
    remove: "Remove",
    remove_question_prefix: "Remove",
    cancel: "Cancel",
    cancelling: "Cancelling…",
    failed_pause_suffix: "not paused",
    failed_resume_suffix: "not restored",
    vr_exe_prefix: "Turn on VR Mode with",
    step_wifi: "Tuning Wi-Fi",
    step_timer: "Setting the timer",
    step_priority: "Raising VR priority",
    step_wsl: "Shutting down WSL2",
    step_restore_wifi: "Restoring Wi-Fi",
    step_restore_timer: "Restoring the timer",
    step_restore_priority: "Restoring priority",
    step_stop_service: "Stopping",
    step_close_app: "Closing",
    step_start_service: "Starting",
    step_open_app: "Opening",
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::TargetRef;

    #[test]
    fn step_text_names_the_action_and_the_target_in_both_languages() {
        let stop = SessionStep::Pause(TargetRef::service("WSearch"));
        let open = SessionStep::Resume(TargetRef::app("qbittorrent.exe"));
        let es = strings(Locale::Es);
        let en = strings(Locale::En);
        assert_eq!(es.step_text(&stop, "Search"), "Deteniendo Search");
        assert_eq!(en.step_text(&stop, "Search"), "Stopping Search");
        assert_eq!(es.step_text(&open, "qBittorrent"), "Abriendo qBittorrent");
        assert_eq!(en.step_text(&SessionStep::TuneWifi, ""), "Tuning Wi-Fi");
        assert_eq!(es.remove_question("gemini"), "¿Quitar gemini?");
        assert_eq!(en.remove_question("gemini"), "Remove gemini?");
    }
}
