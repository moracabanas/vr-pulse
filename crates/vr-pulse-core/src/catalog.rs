use crate::config::AppConfig;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;

pub const MAX_SEARCH_HITS: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetKind {
    App,
    Service,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetRef {
    pub kind: TargetKind,
    pub id: String,
}

impl TargetRef {
    pub fn app(id: impl Into<String>) -> Self {
        Self {
            kind: TargetKind::App,
            id: id.into(),
        }
    }

    pub fn service(id: impl Into<String>) -> Self {
        Self {
            kind: TargetKind::Service,
            id: id.into(),
        }
    }

    pub fn matches(&self, kind: TargetKind, id: &str) -> bool {
        self.kind == kind && self.id.eq_ignore_ascii_case(id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntry {
    pub target: TargetRef,
    pub display_name: String,
    pub running: bool,
    pub instances: u32,
    pub memory_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchScope {
    Running,
    Everything,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    Present,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub entry: CatalogEntry,
    pub already_added: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    entries: Vec<CatalogEntry>,
}

impl Catalog {
    pub fn new(services: Vec<CatalogEntry>, running_apps: Vec<CatalogEntry>) -> Self {
        let mut entries = services;
        entries.extend(running_apps);
        Self { entries }
    }

    pub fn merge_installed_apps(&mut self, installed: Vec<CatalogEntry>) {
        for entry in installed {
            if self.find(&entry.target).is_none() {
                self.entries.push(entry);
            }
        }
    }

    pub fn find(&self, target: &TargetRef) -> Option<&CatalogEntry> {
        self.entries
            .iter()
            .find(|entry| target.matches(entry.target.kind, &entry.target.id))
    }

    pub fn presence(&self, target: &TargetRef) -> Presence {
        let services_known = self
            .entries
            .iter()
            .any(|entry| entry.target.kind == TargetKind::Service);
        if target.kind == TargetKind::Service && services_known && self.find(target).is_none() {
            Presence::Missing
        } else {
            Presence::Present
        }
    }

    pub fn search(&self, query: &str, scope: SearchScope, config: &AppConfig) -> Vec<SearchHit> {
        let folded_query = fold(query);
        let tokens: Vec<&str> = folded_query.split_whitespace().collect();
        if tokens.is_empty() {
            return Vec::new();
        }
        let mut ranked: Vec<(MatchRank, &CatalogEntry)> = self
            .entries
            .iter()
            .filter(|entry| scope == SearchScope::Everything || entry.running)
            .filter(|entry| !is_protected(&entry.target) && !config.is_vr_target(&entry.target))
            .filter_map(|entry| rank_entry(entry, &tokens).map(|rank| (rank, entry)))
            .collect();
        ranked.sort_by_cached_key(|(rank, entry)| {
            (
                Reverse(entry.running),
                *rank,
                entry.display_name.chars().count(),
                Reverse(entry.memory_bytes),
                fold(&entry.display_name),
                fold(&entry.target.id),
            )
        });
        ranked
            .into_iter()
            .take(MAX_SEARCH_HITS)
            .map(|(_, entry)| SearchHit {
                entry: entry.clone(),
                already_added: config.contains_target(&entry.target),
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum MatchRank {
    Exact,
    NamePrefix,
    WordPrefix,
    Substring,
}

fn rank_entry(entry: &CatalogEntry, tokens: &[&str]) -> Option<MatchRank> {
    let name = fold(&entry.display_name);
    let id = fold(&entry.target.id);
    tokens
        .iter()
        .map(|token| rank_text(&name, token).min_some(rank_text(&id, token)))
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .max()
}

trait MinSome {
    fn min_some(self, other: Self) -> Self;
}

impl MinSome for Option<MatchRank> {
    fn min_some(self, other: Self) -> Self {
        match (self, other) {
            (Some(left), Some(right)) => Some(left.min(right)),
            (left, right) => left.or(right),
        }
    }
}

fn rank_text(text: &str, token: &str) -> Option<MatchRank> {
    if text.strip_suffix(".exe").unwrap_or(text) == token {
        Some(MatchRank::Exact)
    } else if text.starts_with(token) {
        Some(MatchRank::NamePrefix)
    } else if text
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word.starts_with(token))
    {
        Some(MatchRank::WordPrefix)
    } else if text.contains(token) {
        Some(MatchRank::Substring)
    } else {
        None
    }
}

fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            other => other,
        })
        .collect()
}

const PROTECTED_APPS: &[&str] = &[
    "[system process]",
    "system",
    "registry",
    "memory compression",
    "secure system",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "svchost.exe",
    "dwm.exe",
    "explorer.exe",
    "fontdrvhost.exe",
    "sihost.exe",
    "taskhostw.exe",
    "conhost.exe",
    "ctfmon.exe",
    "dllhost.exe",
    "audiodg.exe",
    "logonui.exe",
    "spoolsv.exe",
    "msmpeng.exe",
    "nissrv.exe",
    "wudfhost.exe",
    "wmiprvse.exe",
    "wlanext.exe",
    "dashost.exe",
    "runtimebroker.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "searchhost.exe",
    "applicationframehost.exe",
    "vr-pulse.exe",
    "vrserver.exe",
    "vrmonitor.exe",
    "vrcompositor.exe",
    "vrdashboard.exe",
    "vrwebhelper.exe",
    "vrstartup.exe",
    "vrserverhelper.exe",
    "vrservice.exe",
    "vrprismhost.exe",
    "virtualdesktop.streamer.exe",
    "virtualdesktop.service.exe",
    "virtualdesktop.server.exe",
    "ovrserver_x64.exe",
    "ovrredir.exe",
    "ovrservicelauncher.exe",
    "oculusdash.exe",
    "oculus-runtime.exe",
    "alvr dashboard.exe",
    "alvr_server.exe",
    "alvr_dashboard.exe",
];

const PROTECTED_SERVICES: &[&str] = &[
    "audioendpointbuilder",
    "audiosrv",
    "bfe",
    "brokerinfrastructure",
    "bthserv",
    "coremessagingregistrar",
    "cryptsvc",
    "dcomlaunch",
    "dhcp",
    "dnscache",
    "eventlog",
    "gpsvc",
    "lsm",
    "mpssvc",
    "netman",
    "netprofm",
    "nlasvc",
    "nsi",
    "ovrservice",
    "plugplay",
    "power",
    "profsvc",
    "rpceptmapper",
    "rpcss",
    "samss",
    "schedule",
    "staterepository",
    "systemeventsbroker",
    "timebrokersvc",
    "usermanager",
    "virtualdesktop.service.exe",
    "wcmsvc",
    "windefend",
    "winmgmt",
    "wlansvc",
];

pub fn is_protected(target: &TargetRef) -> bool {
    let list = match target.kind {
        TargetKind::App => PROTECTED_APPS,
        TargetKind::Service => PROTECTED_SERVICES,
    };
    list.iter()
        .any(|item| item.eq_ignore_ascii_case(target.id.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(target: TargetRef, name: &str, running: bool, memory_mb: u64) -> CatalogEntry {
        CatalogEntry {
            target,
            display_name: name.to_owned(),
            running,
            instances: u32::from(running),
            memory_bytes: memory_mb * 1024 * 1024,
        }
    }

    fn sample() -> Catalog {
        let mut catalog = Catalog::new(
            vec![
                entry(
                    TargetRef::service("Steam Client Service"),
                    "Steam Client Service",
                    true,
                    20,
                ),
                entry(TargetRef::service("WSearch"), "Windows Search", true, 60),
                entry(TargetRef::service("Spooler"), "Print Spooler", false, 0),
                entry(
                    TargetRef::service("RpcSs"),
                    "Remote Procedure Call",
                    true,
                    9,
                ),
            ],
            vec![
                entry(TargetRef::app("steam.exe"), "Steam", true, 158),
                entry(
                    TargetRef::app("GeminiAppLauncher.exe"),
                    "Gemini Launcher",
                    true,
                    17,
                ),
                entry(TargetRef::app("vrserver.exe"), "SteamVR Server", true, 90),
            ],
        );
        catalog.merge_installed_apps(vec![
            entry(TargetRef::app("Steam.exe"), "Steam", false, 0),
            entry(TargetRef::app("notion.exe"), "Notión", false, 0),
        ]);
        catalog
    }

    fn ids(hits: &[SearchHit]) -> Vec<&str> {
        hits.iter()
            .map(|hit| hit.entry.target.id.as_str())
            .collect()
    }

    #[test]
    fn typing_gemini_finds_the_real_executable() {
        let hits = sample().search("gemini", SearchScope::Running, &AppConfig::default());
        assert_eq!(ids(&hits), ["GeminiAppLauncher.exe"]);
        assert!(!hits[0].already_added);
    }

    #[test]
    fn running_scope_hides_stopped_items_until_widened() {
        let cfg = AppConfig::default();
        let catalog = sample();
        assert!(
            catalog
                .search("spooler", SearchScope::Running, &cfg)
                .is_empty()
        );
        assert_eq!(
            ids(&catalog.search("spooler", SearchScope::Everything, &cfg)),
            ["Spooler"]
        );
        assert_eq!(
            ids(&catalog.search("notion", SearchScope::Everything, &cfg)),
            ["notion.exe"]
        );
    }

    #[test]
    fn protected_and_vr_runtime_items_never_appear() {
        let mut cfg = AppConfig::default();
        let catalog = sample();
        for query in ["rpc", "remote", "vrserver", "server"] {
            assert!(
                catalog
                    .search(query, SearchScope::Everything, &cfg)
                    .is_empty()
            );
        }
        cfg.custom_vr_executables
            .push("GEMINIAPPLAUNCHER.exe".into());
        assert!(
            catalog
                .search("gemini", SearchScope::Running, &cfg)
                .is_empty()
        );
    }

    #[test]
    fn best_match_comes_first_and_running_copy_wins_over_installed() {
        let hits = sample().search("ste", SearchScope::Everything, &AppConfig::default());
        assert_eq!(ids(&hits), ["steam.exe", "Steam Client Service"]);
        assert!(hits[0].entry.running);
    }

    #[test]
    fn the_main_app_comes_before_its_heavier_helpers() {
        let catalog = Catalog::new(
            Vec::new(),
            vec![
                entry(
                    TargetRef::app("steamwebhelper.exe"),
                    "Steam Client WebHelper",
                    true,
                    972,
                ),
                entry(TargetRef::app("steam.exe"), "Steam", true, 158),
                entry(
                    TargetRef::app("GeminiCrashpadHandler.exe"),
                    "Gemini Crashpad Handler",
                    true,
                    30,
                ),
                entry(
                    TargetRef::app("GeminiAppLauncher.exe"),
                    "Gemini Launcher",
                    true,
                    17,
                ),
            ],
        );
        let cfg = AppConfig::default();
        for (query, first) in [
            ("ste", "steam.exe"),
            ("steam", "steam.exe"),
            ("gem", "GeminiAppLauncher.exe"),
        ] {
            assert_eq!(
                ids(&catalog.search(query, SearchScope::Running, &cfg))[0],
                first
            );
        }
    }

    #[test]
    fn every_token_must_match_and_accents_are_ignored() {
        let cfg = AppConfig::default();
        let catalog = sample();
        assert_eq!(
            ids(&catalog.search("STEAM serv", SearchScope::Running, &cfg)),
            ["Steam Client Service"]
        );
        assert_eq!(
            catalog
                .search("NOTIÓN", SearchScope::Everything, &cfg)
                .len(),
            1
        );
        assert!(
            catalog
                .search("   ", SearchScope::Everything, &cfg)
                .is_empty()
        );
    }

    #[test]
    fn configured_items_are_flagged_as_added() {
        let hits = sample().search("search", SearchScope::Running, &AppConfig::default());
        assert_eq!(ids(&hits), ["WSearch"]);
        assert!(hits[0].already_added);
    }

    #[test]
    fn only_unknown_services_are_reported_missing() {
        let catalog = sample();
        assert_eq!(
            catalog.presence(&TargetRef::service("gemini")),
            Presence::Missing
        );
        assert_eq!(
            catalog.presence(&TargetRef::service("wsearch")),
            Presence::Present
        );
        assert_eq!(
            catalog.presence(&TargetRef::app("portable.exe")),
            Presence::Present
        );
        assert_eq!(
            Catalog::default().presence(&TargetRef::service("gemini")),
            Presence::Present
        );
    }
}
