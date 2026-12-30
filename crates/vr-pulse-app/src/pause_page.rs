use vr_pulse_core::catalog::{Catalog, CatalogEntry, Presence, SearchHit, SearchScope, TargetRef};
use vr_pulse_core::config::{AppConfig, PauseTarget};

pub const PAGE_ROW_HEIGHT: f32 = 42.0;
pub const SECTION_HEIGHT: f32 = 26.0;
pub const DIVIDER_HEIGHT: f32 = 13.0;
pub const LIST_BOTTOM_PADDING: f32 = 8.0;
pub const REMOVAL_GUARD_MS: u32 = 400;

const VR_PREFIX: &str = "vr:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetRow {
    pub target: TargetRef,
    pub label: String,
    pub enabled: bool,
    pub missing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageRow {
    Target(TargetRow),
    ConfirmRemoval { label: String },
    EmptyList,
    Section(SearchScope),
    Hit { hit: SearchHit, highlighted: bool },
    Searching,
    NoResults,
    Divider,
    WidenSearch { highlighted: bool },
    VrExecutable(Option<String>),
}

impl PageRow {
    pub fn height(&self) -> f32 {
        match self {
            Self::Section(_) => SECTION_HEIGHT,
            Self::Divider => DIVIDER_HEIGHT,
            _ => PAGE_ROW_HEIGHT,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PageInput {
    ToggleTarget(usize),
    AskRemoval {
        row: usize,
        at_ms: u32,
    },
    ConfirmRemoval {
        at_ms: u32,
    },
    ClickElsewhere,
    QueryChanged(String),
    AddHit(usize),
    AddVrExecutable,
    Widen,
    MoveHighlight(isize),
    HoverHit(usize),
    Submit,
    Escape,
    ScrollBy(f32),
    ConfigChanged,
    CatalogLoaded {
        generation: u64,
        catalog: Catalog,
    },
    InstalledLoaded {
        generation: u64,
        apps: Vec<CatalogEntry>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageEffect {
    SaveConfig,
    ClearSearchField,
    LoadInstalledApps,
    LeavePage,
    Log(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Highlight {
    Hit(TargetRef),
    Widen,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingRemoval {
    target: TargetRef,
    asked_at_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InstalledApps {
    NotRequested,
    Loading,
    WaitingForCatalog(Vec<CatalogEntry>),
    Merged,
}

#[derive(Debug, Clone)]
pub struct PausePage {
    generation: u64,
    viewport: f32,
    query: String,
    scope: SearchScope,
    highlight: Option<Highlight>,
    pending_removal: Option<PendingRemoval>,
    catalog: Option<Catalog>,
    installed: InstalledApps,
    order: Vec<TargetRef>,
    order_frozen: bool,
    reveal: Option<TargetRef>,
    rows: Vec<PageRow>,
    scroll: f32,
}

impl PausePage {
    pub fn open(generation: u64, viewport: f32, config: &AppConfig) -> Self {
        let mut page = Self {
            generation,
            viewport,
            query: String::new(),
            scope: SearchScope::Running,
            highlight: None,
            pending_removal: None,
            catalog: None,
            installed: InstalledApps::NotRequested,
            order: Vec::new(),
            order_frozen: false,
            reveal: None,
            rows: Vec::new(),
            scroll: 0.0,
        };
        page.refresh(config);
        page
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn rows(&self) -> &[PageRow] {
        &self.rows
    }

    pub fn scroll(&self) -> f32 {
        self.scroll
    }

    pub fn has_query(&self) -> bool {
        !self.query.is_empty()
    }

    pub fn set_viewport(&mut self, viewport: f32) {
        self.viewport = viewport;
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }

    pub fn reduce(&mut self, input: PageInput, config: &mut AppConfig) -> Vec<PageEffect> {
        let mut effects = Vec::new();
        match input {
            PageInput::ToggleTarget(row) => {
                self.pending_removal = None;
                if let Some(target) = self.target_at(row)
                    && config.toggle_target(&target)
                {
                    self.order_frozen = true;
                    effects.push(PageEffect::SaveConfig);
                }
            }
            PageInput::AskRemoval { row, at_ms } => {
                self.pending_removal = self.target_at(row).map(|target| PendingRemoval {
                    target,
                    asked_at_ms: at_ms,
                });
                self.order_frozen = true;
            }
            PageInput::ConfirmRemoval { at_ms } => {
                self.confirm_removal(at_ms, config, &mut effects)
            }
            PageInput::ClickElsewhere => self.pending_removal = None,
            PageInput::QueryChanged(query) => self.change_query(query),
            PageInput::AddHit(row) => {
                if let Some(entry) = self.addable_at(row) {
                    self.add_entry(&entry, config, &mut effects);
                }
            }
            PageInput::AddVrExecutable => self.add_vr_executable(config, &mut effects),
            PageInput::Widen => self.widen(&mut effects),
            PageInput::MoveHighlight(delta) => self.move_highlight(delta),
            PageInput::HoverHit(row) => {
                if let Some(entry) = self.addable_at(row) {
                    self.highlight = Some(Highlight::Hit(entry.target));
                }
            }
            PageInput::Submit => self.submit(config, &mut effects),
            PageInput::Escape => self.escape(&mut effects),
            PageInput::ScrollBy(delta) => {
                self.scroll = (self.scroll + delta).clamp(0.0, self.max_scroll());
                self.order_frozen = true;
                self.drop_pending_when_out_of_view();
            }
            PageInput::ConfigChanged => {}
            PageInput::CatalogLoaded {
                generation,
                catalog,
            } => {
                if generation == self.generation {
                    self.accept_catalog(catalog);
                }
            }
            PageInput::InstalledLoaded { generation, apps } => {
                if generation == self.generation {
                    self.accept_installed(apps);
                }
            }
        }
        self.refresh(config);
        if let Some(target) = self.reveal.take()
            && let Some(row) = self.list_position(&target)
        {
            self.scroll_into_view(row);
        }
        effects
    }

    fn accept_catalog(&mut self, mut catalog: Catalog) {
        if let InstalledApps::WaitingForCatalog(apps) = &mut self.installed {
            catalog.merge_installed_apps(std::mem::take(apps));
            self.installed = InstalledApps::Merged;
        }
        self.catalog = Some(catalog);
        if !self.order_frozen {
            self.order.clear();
        }
    }

    fn accept_installed(&mut self, apps: Vec<CatalogEntry>) {
        self.installed = match &mut self.catalog {
            Some(catalog) => {
                catalog.merge_installed_apps(apps);
                InstalledApps::Merged
            }
            None => InstalledApps::WaitingForCatalog(apps),
        };
    }

    fn change_query(&mut self, query: String) {
        if query == self.query {
            return;
        }
        self.query = query;
        self.highlight = None;
        self.pending_removal = None;
        self.scroll = 0.0;
        if self.query.trim().is_empty() {
            self.scope = SearchScope::Running;
        }
    }

    fn confirm_removal(
        &mut self,
        at_ms: u32,
        config: &mut AppConfig,
        effects: &mut Vec<PageEffect>,
    ) {
        let guarded = self
            .pending_removal
            .as_ref()
            .is_none_or(|pending| at_ms.wrapping_sub(pending.asked_at_ms) < REMOVAL_GUARD_MS);
        if guarded {
            return;
        }
        if let Some(pending) = self.pending_removal.take()
            && config.remove_target(&pending.target)
        {
            effects.push(PageEffect::SaveConfig);
        }
    }

    fn add_entry(
        &mut self,
        entry: &CatalogEntry,
        config: &mut AppConfig,
        effects: &mut Vec<PageEffect>,
    ) {
        match config.add_catalog_entry(entry) {
            Ok(()) => {
                self.order_frozen = true;
                self.reveal = Some(entry.target.clone());
                self.finish_adding(format!("added pause target: {:?}", entry.target), effects);
            }
            Err(err) => effects.push(PageEffect::Log(format!("add rejected: {err}"))),
        }
    }

    fn add_vr_executable(&mut self, config: &mut AppConfig, effects: &mut Vec<PageEffect>) {
        let Some(raw) = vr_executable_text(&self.query).map(str::to_owned) else {
            return;
        };
        if let Ok(executable) = config.add_vr_executable(&raw) {
            self.finish_adding(format!("added VR executable: {executable}"), effects);
        }
    }

    fn finish_adding(&mut self, log_line: String, effects: &mut Vec<PageEffect>) {
        self.change_query(String::new());
        effects.extend([
            PageEffect::Log(log_line),
            PageEffect::SaveConfig,
            PageEffect::ClearSearchField,
        ]);
    }

    fn widen(&mut self, effects: &mut Vec<PageEffect>) {
        self.scope = SearchScope::Everything;
        self.highlight = None;
        if self.installed == InstalledApps::NotRequested {
            self.installed = InstalledApps::Loading;
            effects.push(PageEffect::LoadInstalledApps);
        }
    }

    fn submit(&mut self, config: &mut AppConfig, effects: &mut Vec<PageEffect>) {
        let chosen = self.rows.iter().find_map(|row| match row {
            PageRow::Hit {
                hit,
                highlighted: true,
            } => Some(PageInput::AddHit(self.row_of(&hit.entry.target)?)),
            PageRow::WidenSearch { highlighted: true } => Some(PageInput::Widen),
            PageRow::VrExecutable(Some(_)) => Some(PageInput::AddVrExecutable),
            _ => None,
        });
        match chosen {
            Some(PageInput::AddHit(row)) => {
                if let Some(entry) = self.addable_at(row) {
                    self.add_entry(&entry, config, effects);
                }
            }
            Some(PageInput::Widen) => self.widen(effects),
            Some(PageInput::AddVrExecutable) => self.add_vr_executable(config, effects),
            _ => {}
        }
    }

    fn escape(&mut self, effects: &mut Vec<PageEffect>) {
        if self.pending_removal.take().is_some() {
            return;
        }
        if self.has_query() {
            self.change_query(String::new());
            effects.push(PageEffect::ClearSearchField);
        } else {
            effects.push(PageEffect::LeavePage);
        }
    }

    fn move_highlight(&mut self, delta: isize) {
        let choices: Vec<(usize, Highlight, bool)> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| match row {
                PageRow::Hit { hit, highlighted } if !hit.already_added => Some((
                    index,
                    Highlight::Hit(hit.entry.target.clone()),
                    *highlighted,
                )),
                PageRow::WidenSearch { highlighted } => {
                    Some((index, Highlight::Widen, *highlighted))
                }
                _ => None,
            })
            .collect();
        let next = match choices.iter().position(|(_, _, highlighted)| *highlighted) {
            Some(current) => current
                .saturating_add_signed(delta)
                .min(choices.len().saturating_sub(1)),
            None => 0,
        };
        if let Some((row, highlight, _)) = choices.into_iter().nth(next) {
            self.highlight = Some(highlight);
            self.scroll_into_view(row);
        }
    }

    fn scroll_into_view(&mut self, row: usize) {
        let (top, bottom) = self.row_span(row);
        let top = if row == 1 { 0.0 } else { top };
        if top < self.scroll {
            self.scroll = top;
        } else if bottom + LIST_BOTTOM_PADDING > self.scroll + self.viewport {
            self.scroll = bottom + LIST_BOTTOM_PADDING - self.viewport;
        }
    }

    fn row_span(&self, row: usize) -> (f32, f32) {
        let top: f32 = self.rows.iter().take(row).map(PageRow::height).sum();
        let height = self.rows.get(row).map_or(0.0, PageRow::height);
        (top, top + height)
    }

    fn max_scroll(&self) -> f32 {
        let content: f32 = self.rows.iter().map(PageRow::height).sum();
        (content + LIST_BOTTOM_PADDING - self.viewport).max(0.0)
    }

    fn drop_pending_when_out_of_view(&mut self) {
        let pending_row = self
            .rows
            .iter()
            .position(|row| matches!(row, PageRow::ConfirmRemoval { .. }));
        if let Some(row) = pending_row {
            let (top, bottom) = self.row_span(row);
            if bottom <= self.scroll || top >= self.scroll + self.viewport {
                self.pending_removal = None;
            }
        }
    }

    fn row_of(&self, target: &TargetRef) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| matches!(row, PageRow::Hit { hit, .. } if hit.entry.target == *target))
    }

    fn list_position(&self, target: &TargetRef) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| matches!(row, PageRow::Target(item) if item.target == *target))
    }

    fn target_at(&self, row: usize) -> Option<TargetRef> {
        match self.rows.get(row) {
            Some(PageRow::Target(item)) => Some(item.target.clone()),
            _ => None,
        }
    }

    fn addable_at(&self, row: usize) -> Option<CatalogEntry> {
        match self.rows.get(row) {
            Some(PageRow::Hit { hit, .. }) if !hit.already_added => Some(hit.entry.clone()),
            _ => None,
        }
    }

    fn refresh(&mut self, config: &AppConfig) {
        if self
            .pending_removal
            .as_ref()
            .is_some_and(|pending| !config.contains_target(&pending.target))
        {
            self.pending_removal = None;
        }
        self.sync_order(config);
        self.rows = if self.query.trim().is_empty() {
            self.list_rows(config)
        } else if let Some(raw) = vr_executable_text(&self.query) {
            let normalized = AppConfig::default().add_vr_executable(raw).ok();
            vec![PageRow::VrExecutable(normalized)]
        } else {
            self.search_rows(config)
        };
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }

    fn is_missing(&self, target: &TargetRef) -> bool {
        self.catalog
            .as_ref()
            .is_some_and(|catalog| catalog.presence(target) == Presence::Missing)
    }

    fn sync_order(&mut self, config: &AppConfig) {
        let targets = config.targets();
        self.order.retain(|known| {
            targets
                .iter()
                .any(|item| known.matches(item.target.kind, &item.target.id))
        });
        let mut fresh: Vec<TargetRef> = targets
            .into_iter()
            .map(|item| item.target)
            .filter(|target| {
                !self
                    .order
                    .iter()
                    .any(|known| known.matches(target.kind, &target.id))
            })
            .collect();
        if self.order.is_empty() {
            fresh.sort_by_key(|target| !self.is_missing(target));
        }
        self.order.append(&mut fresh);
    }

    fn list_rows(&self, config: &AppConfig) -> Vec<PageRow> {
        let targets = config.targets();
        let rows: Vec<PageRow> = self
            .order
            .iter()
            .filter_map(|known| {
                targets
                    .iter()
                    .find(|item| known.matches(item.target.kind, &item.target.id))
            })
            .map(|item| self.list_row(item))
            .collect();
        if rows.is_empty() {
            vec![PageRow::EmptyList]
        } else {
            rows
        }
    }

    fn list_row(&self, item: &PauseTarget) -> PageRow {
        let label = self.nicest_label(item);
        let asks_removal = self
            .pending_removal
            .as_ref()
            .is_some_and(|pending| pending.target.matches(item.target.kind, &item.target.id));
        if asks_removal {
            return PageRow::ConfirmRemoval { label };
        }
        PageRow::Target(TargetRow {
            target: item.target.clone(),
            label,
            enabled: item.enabled,
            missing: self.is_missing(&item.target),
        })
    }

    fn nicest_label(&self, item: &PauseTarget) -> String {
        let is_raw = item.label.eq_ignore_ascii_case(&item.target.id);
        self.catalog
            .as_ref()
            .filter(|_| is_raw)
            .and_then(|catalog| catalog.find(&item.target))
            .map(|entry| entry.display_name.clone())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| item.label.clone())
    }

    fn search_rows(&self, config: &AppConfig) -> Vec<PageRow> {
        let mut rows = vec![PageRow::Section(self.scope)];
        let Some(catalog) = &self.catalog else {
            rows.push(PageRow::Searching);
            return rows;
        };
        let hits = catalog.search(&self.query, self.scope, config);
        let highlighted = self.effective_highlight(&hits);
        let found_nothing = hits.is_empty();
        rows.extend(hits.into_iter().map(|hit| PageRow::Hit {
            highlighted: highlighted == Some(Highlight::Hit(hit.entry.target.clone())),
            hit,
        }));
        if self.scope == SearchScope::Everything && self.installed != InstalledApps::Merged {
            rows.push(PageRow::Searching);
        } else if found_nothing {
            rows.push(PageRow::NoResults);
        }
        if self.scope == SearchScope::Running {
            rows.push(PageRow::Divider);
            rows.push(PageRow::WidenSearch {
                highlighted: highlighted == Some(Highlight::Widen),
            });
        }
        rows
    }

    fn effective_highlight(&self, hits: &[SearchHit]) -> Option<Highlight> {
        let mut addable = hits
            .iter()
            .filter(|hit| !hit.already_added)
            .map(|hit| Highlight::Hit(hit.entry.target.clone()));
        match &self.highlight {
            Some(Highlight::Widen) if self.scope == SearchScope::Running => Some(Highlight::Widen),
            Some(chosen) if addable.clone().any(|candidate| candidate == *chosen) => {
                Some(chosen.clone())
            }
            _ => addable.next(),
        }
    }
}

fn vr_executable_text(query: &str) -> Option<&str> {
    let trimmed = query.trim_start();
    trimmed
        .get(..VR_PREFIX.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(VR_PREFIX))
        .and_then(|_| trimmed.get(VR_PREFIX.len()..))
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEWPORT: f32 = 300.0;

    fn entry(target: TargetRef, name: &str, running: bool) -> CatalogEntry {
        CatalogEntry {
            target,
            display_name: name.to_owned(),
            running,
            instances: u32::from(running),
            memory_bytes: 0,
        }
    }

    fn catalog() -> Catalog {
        Catalog::new(
            vec![
                entry(TargetRef::service("Parsec"), "Parsec Host", true),
                entry(TargetRef::service("ApolloService"), "Apollo", true),
                entry(
                    TargetRef::service("Steam Client Service"),
                    "Steam Client",
                    true,
                ),
                entry(TargetRef::service("WSearch"), "Windows Search", true),
                entry(TargetRef::service("SteamOld"), "Steam Old", false),
            ],
            vec![
                entry(TargetRef::app("steam.exe"), "Steam", true),
                entry(TargetRef::app("raw.exe"), "Nice Name", true),
            ],
        )
    }

    fn config_with(services: &[&str]) -> AppConfig {
        let mut config = AppConfig {
            services: Vec::new(),
            processes: Vec::new(),
            ..AppConfig::default()
        };
        for name in services {
            config
                .add_catalog_entry(&entry(TargetRef::service(*name), name, true))
                .unwrap();
        }
        config
    }

    fn opened(config: &mut AppConfig) -> PausePage {
        let mut page = PausePage::open(7, VIEWPORT, config);
        page.reduce(
            PageInput::CatalogLoaded {
                generation: 7,
                catalog: catalog(),
            },
            config,
        );
        page
    }

    fn typed(page: &mut PausePage, config: &mut AppConfig, query: &str) -> Vec<PageEffect> {
        page.reduce(PageInput::QueryChanged(query.to_owned()), config)
    }

    fn labels(page: &PausePage) -> Vec<String> {
        page.rows()
            .iter()
            .filter_map(|row| match row {
                PageRow::Target(item) => Some(item.label.clone()),
                _ => None,
            })
            .collect()
    }

    fn highlighted(page: &PausePage) -> Option<String> {
        page.rows().iter().find_map(|row| match row {
            PageRow::Hit {
                hit,
                highlighted: true,
            } => Some(hit.entry.target.id.clone()),
            PageRow::WidenSearch { highlighted: true } => Some("widen".to_owned()),
            _ => None,
        })
    }

    fn ask(page: &mut PausePage, config: &mut AppConfig, row: usize) {
        page.reduce(PageInput::AskRemoval { row, at_ms: 1000 }, config);
    }

    fn pending_rows(page: &PausePage) -> Vec<usize> {
        page.rows()
            .iter()
            .enumerate()
            .filter(|(_, row)| matches!(row, PageRow::ConfirmRemoval { .. }))
            .map(|(index, _)| index)
            .collect()
    }

    #[test]
    fn missing_services_come_first_only_after_the_catalog_loads() {
        let mut config = config_with(&["Parsec", "gemini"]);
        let page = PausePage::open(7, VIEWPORT, &config);
        assert_eq!(labels(&page), ["Parsec", "gemini"]);
        assert!(
            page.rows()
                .iter()
                .all(|row| matches!(row, PageRow::Target(item) if !item.missing))
        );
        let page = opened(&mut config);
        assert_eq!(labels(&page), ["gemini", "Parsec Host"]);
        assert!(matches!(&page.rows()[0], PageRow::Target(item) if item.missing));
    }

    #[test]
    fn rows_stay_in_place_once_the_user_touches_the_list() {
        let mut config = config_with(&["Parsec", "gemini"]);
        let mut page = PausePage::open(7, VIEWPORT, &config);
        let effects = page.reduce(PageInput::ToggleTarget(0), &mut config);
        assert_eq!(effects, [PageEffect::SaveConfig]);
        assert!(!config.targets()[0].enabled);
        page.reduce(
            PageInput::CatalogLoaded {
                generation: 7,
                catalog: catalog(),
            },
            &mut config,
        );
        assert_eq!(labels(&page), ["Parsec Host", "gemini"]);
        page.reduce(PageInput::ToggleTarget(0), &mut config);
        assert_eq!(labels(&page), ["Parsec Host", "gemini"]);
    }

    #[test]
    fn raw_labels_borrow_the_catalog_name_and_custom_labels_stay() {
        let mut config = config_with(&["Parsec"]);
        config
            .add_catalog_entry(&entry(TargetRef::app("raw.exe"), "raw.exe", true))
            .unwrap();
        config
            .add_catalog_entry(&entry(TargetRef::app("steam.exe"), "Mi Steam", true))
            .unwrap();
        let page = opened(&mut config);
        assert_eq!(labels(&page), ["Parsec Host", "Nice Name", "Mi Steam"]);
    }

    #[test]
    fn late_results_from_an_older_visit_are_ignored() {
        let mut config = config_with(&["gemini"]);
        let mut page = PausePage::open(8, VIEWPORT, &config);
        page.reduce(
            PageInput::CatalogLoaded {
                generation: 7,
                catalog: catalog(),
            },
            &mut config,
        );
        page.reduce(
            PageInput::InstalledLoaded {
                generation: 7,
                apps: Vec::new(),
            },
            &mut config,
        );
        typed(&mut page, &mut config, "steam");
        assert!(page.rows().contains(&PageRow::Searching));
        assert!(!page.rows().contains(&PageRow::NoResults));
    }

    #[test]
    fn removal_asks_in_place_and_only_one_row_at_a_time() {
        let mut config = config_with(&["Parsec", "ApolloService", "WSearch"]);
        let mut page = opened(&mut config);
        ask(&mut page, &mut config, 0);
        assert_eq!(pending_rows(&page), [0]);
        assert_eq!(page.rows()[0].height(), PAGE_ROW_HEIGHT);
        ask(&mut page, &mut config, 2);
        assert_eq!(pending_rows(&page), [2]);
        let effects = page.reduce(PageInput::ConfirmRemoval { at_ms: 2000 }, &mut config);
        assert_eq!(effects, [PageEffect::SaveConfig]);
        assert!(!config.contains_target(&TargetRef::service("WSearch")));
        assert_eq!(page.rows().len(), 2);
    }

    #[test]
    fn a_double_click_on_the_cross_does_not_remove() {
        let mut config = config_with(&["Parsec"]);
        let mut page = opened(&mut config);
        ask(&mut page, &mut config, 0);
        let effects = page.reduce(PageInput::ConfirmRemoval { at_ms: 1200 }, &mut config);
        assert!(effects.is_empty());
        assert_eq!(pending_rows(&page), [0]);
        assert_eq!(config.targets().len(), 1);
    }

    #[test]
    fn other_actions_cancel_a_pending_removal() {
        let mut config = config_with(&["Parsec", "ApolloService"]);
        for input in [
            PageInput::ClickElsewhere,
            PageInput::Escape,
            PageInput::ToggleTarget(1),
            PageInput::QueryChanged("ste".to_owned()),
        ] {
            let mut page = opened(&mut config);
            ask(&mut page, &mut config, 0);
            let effects = page.reduce(input, &mut config);
            assert!(pending_rows(&page).is_empty());
            assert!(!effects.contains(&PageEffect::LeavePage));
            assert_eq!(config.targets().len(), 2);
        }
    }

    #[test]
    fn scrolling_away_cancels_a_pending_removal() {
        let names: Vec<String> = (0..30).map(|index| format!("svc{index}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut config = config_with(&refs);
        let mut page = opened(&mut config);
        ask(&mut page, &mut config, 0);
        page.reduce(PageInput::ScrollBy(20.0), &mut config);
        assert_eq!(pending_rows(&page), [0]);
        page.reduce(PageInput::ScrollBy(60.0), &mut config);
        assert!(pending_rows(&page).is_empty());
    }

    #[test]
    fn a_reload_that_drops_the_target_also_drops_the_question() {
        let mut config = config_with(&["Parsec", "ApolloService"]);
        let mut page = opened(&mut config);
        ask(&mut page, &mut config, 0);
        config.remove_target(&TargetRef::service("Parsec"));
        page.reduce(PageInput::ConfigChanged, &mut config);
        assert_eq!(labels(&page), ["Apollo"]);
        page.reduce(PageInput::ConfirmRemoval { at_ms: 9000 }, &mut config);
        assert_eq!(config.targets().len(), 1);
    }

    #[test]
    fn typing_shows_running_results_and_the_first_addable_one_is_ready() {
        let mut config = config_with(&["Steam Client Service"]);
        let mut page = opened(&mut config);
        typed(&mut page, &mut config, "ste");
        assert_eq!(page.rows()[0], PageRow::Section(SearchScope::Running));
        assert_eq!(highlighted(&page).as_deref(), Some("steam.exe"));
        assert!(matches!(
            page.rows().last(),
            Some(PageRow::WidenSearch { highlighted: false })
        ));
    }

    #[test]
    fn entries_already_in_the_list_cannot_be_added_again() {
        let mut config = config_with(&["WSearch"]);
        let mut page = opened(&mut config);
        typed(&mut page, &mut config, "search");
        assert_eq!(highlighted(&page), None);
        assert!(page.reduce(PageInput::AddHit(1), &mut config).is_empty());
        assert!(page.reduce(PageInput::Submit, &mut config).is_empty());
        page.reduce(PageInput::MoveHighlight(1), &mut config);
        assert_eq!(highlighted(&page).as_deref(), Some("widen"));
    }

    #[test]
    fn enter_adds_the_highlighted_result_and_reveals_it() {
        let names: Vec<String> = (0..20).map(|index| format!("svc{index}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut config = config_with(&refs);
        let mut page = opened(&mut config);
        typed(&mut page, &mut config, "ste");
        page.reduce(PageInput::MoveHighlight(1), &mut config);
        assert_eq!(highlighted(&page).as_deref(), Some("Steam Client Service"));
        page.reduce(PageInput::MoveHighlight(-1), &mut config);
        let effects = page.reduce(PageInput::Submit, &mut config);
        assert!(effects.contains(&PageEffect::SaveConfig));
        assert!(effects.contains(&PageEffect::ClearSearchField));
        assert!(config.contains_target(&TargetRef::app("steam.exe")));
        assert!(!page.has_query());
        assert_eq!(labels(&page).last().map(String::as_str), Some("Steam"));
        let (top, bottom) = page.row_span(page.rows().len() - 1);
        assert!(top >= page.scroll() && bottom <= page.scroll() + VIEWPORT);
    }

    #[test]
    fn text_without_a_match_adds_nothing() {
        let mut config = config_with(&["Parsec"]);
        let mut page = opened(&mut config);
        typed(&mut page, &mut config, "zzz.exe");
        assert!(page.rows().contains(&PageRow::NoResults));
        assert!(page.reduce(PageInput::Submit, &mut config).is_empty());
        assert_eq!(config.targets().len(), 1);
    }

    #[test]
    fn widening_loads_installed_apps_once_and_resets_with_the_query() {
        let mut config = config_with(&["Parsec"]);
        let mut page = opened(&mut config);
        typed(&mut page, &mut config, "notion");
        assert_eq!(
            page.reduce(PageInput::Widen, &mut config),
            [PageEffect::LoadInstalledApps]
        );
        assert!(page.rows().contains(&PageRow::Searching));
        assert!(!page.rows().contains(&PageRow::NoResults));
        page.reduce(
            PageInput::InstalledLoaded {
                generation: 7,
                apps: vec![entry(TargetRef::app("notion.exe"), "Notion", false)],
            },
            &mut config,
        );
        assert_eq!(highlighted(&page).as_deref(), Some("notion.exe"));
        assert!(!page.rows().contains(&PageRow::Searching));

        typed(&mut page, &mut config, "");
        typed(&mut page, &mut config, "notion");
        assert_eq!(page.rows()[0], PageRow::Section(SearchScope::Running));
        assert!(page.reduce(PageInput::Widen, &mut config).is_empty());
        assert_eq!(highlighted(&page).as_deref(), Some("notion.exe"));
    }

    #[test]
    fn installed_apps_that_arrive_before_the_catalog_are_kept() {
        let mut config = config_with(&["Parsec"]);
        let mut page = PausePage::open(7, VIEWPORT, &config);
        typed(&mut page, &mut config, "notion");
        page.reduce(PageInput::Widen, &mut config);
        page.reduce(
            PageInput::InstalledLoaded {
                generation: 7,
                apps: vec![entry(TargetRef::app("notion.exe"), "Notion", false)],
            },
            &mut config,
        );
        assert!(page.rows().contains(&PageRow::Searching));
        page.reduce(
            PageInput::CatalogLoaded {
                generation: 7,
                catalog: catalog(),
            },
            &mut config,
        );
        assert_eq!(highlighted(&page).as_deref(), Some("notion.exe"));
    }

    #[test]
    fn escape_goes_back_one_layer_at_a_time() {
        let mut config = config_with(&["Parsec"]);
        let mut page = opened(&mut config);
        typed(&mut page, &mut config, "ste");
        assert_eq!(
            page.reduce(PageInput::Escape, &mut config),
            [PageEffect::ClearSearchField]
        );
        ask(&mut page, &mut config, 0);
        assert!(page.reduce(PageInput::Escape, &mut config).is_empty());
        assert_eq!(
            page.reduce(PageInput::Escape, &mut config),
            [PageEffect::LeavePage]
        );
    }

    #[test]
    fn the_highlight_scrolls_into_view_and_stops_at_the_ends() {
        let mut config = config_with(&["Parsec"]);
        let mut page = PausePage::open(1, 150.0, &config);
        let apps = (0..12)
            .map(|index| {
                entry(
                    TargetRef::app(format!("tool{index:02}.exe")),
                    &format!("Tool {index:02}"),
                    true,
                )
            })
            .collect();
        page.reduce(
            PageInput::CatalogLoaded {
                generation: 1,
                catalog: Catalog::new(Vec::new(), apps),
            },
            &mut config,
        );
        typed(&mut page, &mut config, "tool");
        for _ in 0..40 {
            page.reduce(PageInput::MoveHighlight(1), &mut config);
            let row = page
                .rows()
                .iter()
                .position(|row| {
                    matches!(
                        row,
                        PageRow::Hit {
                            highlighted: true,
                            ..
                        } | PageRow::WidenSearch { highlighted: true }
                    )
                })
                .unwrap();
            let (top, bottom) = page.row_span(row);
            assert!(top >= page.scroll() && bottom <= page.scroll() + 150.0);
        }
        assert_eq!(highlighted(&page).as_deref(), Some("widen"));
        for _ in 0..40 {
            page.reduce(PageInput::MoveHighlight(-1), &mut config);
        }
        assert_eq!(highlighted(&page).as_deref(), Some("tool00.exe"));
        assert_eq!(page.scroll(), 0.0);
    }

    #[test]
    fn the_vr_prefix_offers_a_single_row_that_adds_an_executable() {
        let mut config = config_with(&["Parsec"]);
        let mut page = opened(&mut config);
        typed(&mut page, &mut config, "VR:hlvr");
        assert_eq!(
            page.rows(),
            [PageRow::VrExecutable(Some("hlvr.exe".to_owned()))]
        );
        let effects = page.reduce(PageInput::Submit, &mut config);
        assert!(effects.contains(&PageEffect::SaveConfig));
        assert_eq!(config.custom_vr_executables, ["hlvr.exe"]);
        assert!(!page.has_query());

        for incomplete in ["vr:", "vr: a\\b"] {
            typed(&mut page, &mut config, incomplete);
            assert_eq!(page.rows(), [PageRow::VrExecutable(None)]);
            assert!(page.reduce(PageInput::Submit, &mut config).is_empty());
        }
        assert_eq!(config.custom_vr_executables.len(), 1);
    }

    #[test]
    fn an_empty_list_says_so() {
        let mut config = config_with(&[]);
        assert_eq!(opened(&mut config).rows(), [PageRow::EmptyList]);
    }
}
