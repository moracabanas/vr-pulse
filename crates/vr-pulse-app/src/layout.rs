use crate::pause_page::{LIST_BOTTOM_PADDING, PageRow};

pub const FLYOUT_WIDTH_DIP: f32 = 328.0;
pub const HEADER_HEIGHT_DIP: f32 = 48.0;
pub const MAIN_VIEW_HEIGHT_DIP: f32 = 214.0;
pub const MAX_HEIGHT_DIP: f32 = 630.0;
pub const PAGE_LIST_TOP_DIP: f32 = 96.0;

const PAGE_MIN_HEIGHT_DIP: f32 = 356.0;
const ROW_INSET: f32 = 8.0;
const CELL_PADDING: f32 = 10.0;
const HERO_HEIGHT: f32 = 56.0;
const HERO_BAR_HEIGHT: f32 = 3.0;
const SWITCH_WIDTH: f32 = 40.0;
const SWITCH_HEIGHT: f32 = 20.0;
const REMOVE_SIZE: f32 = 28.0;
const BUTTON_HEIGHT: f32 = 28.0;
const CANCEL_WIDTH: f32 = 74.0;
const CONFIRM_WIDTH: f32 = 66.0;
const HIT_VALUE_WIDTH: f32 = 68.0;
const TARGETS_VALUE_WIDTH: f32 = 72.0;
const ACTION_VALUE_WIDTH: f32 = 118.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectF {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl RectF {
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }

    pub fn center(&self) -> (f32, f32) {
        (
            (self.left + self.right) * 0.5,
            (self.top + self.bottom) * 0.5,
        )
    }

    fn centered(&self, left: f32, width: f32, height: f32) -> Self {
        let top = self.top + (self.height() - height) * 0.5;
        Self::new(left, top, left + width, top + height)
    }

    fn padded(&self) -> Self {
        Self::new(
            self.left + CELL_PADDING,
            self.top,
            self.right - CELL_PADDING,
            self.bottom,
        )
    }

    fn ending_at(&self, right: f32) -> Self {
        Self { right, ..*self }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Main,
    Settings,
    PauseList,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitAction {
    OpenSettings,
    BackToMain,
    BackToSettings,
    OpenPauseList,
    TriggerUpdate,
    ToggleVrMode,
    ToggleAutostartWindows,
    ToggleAutostartVr,
    ToggleWifiScan,
    ToggleTimerHalfMs,
    ToggleHighPriority,
    ToggleWslShutdown,
    CycleHysteresis,
    CycleLanguage,
    CheckUpdatesManual,
    OpenConfigToml,
    EmergencyRestore,
    OpenLogs,
    FocusSearch,
    ToggleTarget(usize),
    AskRemoval(usize),
    CancelRemoval,
    ConfirmRemoval,
    AddHit(usize),
    WidenSearch,
    AddVrExecutable,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitTarget {
    pub rect: RectF,
    pub action: HitAction,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComputedLayout {
    pub view: ViewMode,
    pub width: f32,
    pub height: f32,
    pub viewport: RectF,
    pub max_scroll: f32,
    pub nav_rect: RectF,
    pub update_pill_rect: Option<RectF>,
    pub search_rect: Option<RectF>,
    pub dividers: Vec<f32>,
    pub rows: Vec<RectF>,
    pub pinned: Vec<HitTarget>,
    pub scrolled: Vec<HitTarget>,
}

pub struct PageGeometry<'a> {
    pub rows: &'a [PageRow],
    pub height: f32,
}

pub struct LayoutInput<'a> {
    pub view: ViewMode,
    pub has_update_pill: bool,
    pub scroll_y: f32,
    pub max_height: f32,
    pub page: Option<PageGeometry<'a>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeroCells {
    pub label: RectF,
    pub meta: RectF,
    pub switch: RectF,
    pub bar: RectF,
}

pub fn hero_cells(row: RectF) -> HeroCells {
    let inner = row.padded();
    let switch = row.centered(inner.right - SWITCH_WIDTH, SWITCH_WIDTH, SWITCH_HEIGHT);
    let text_right = switch.left - 14.0;
    HeroCells {
        label: RectF::new(inner.left, row.top + 6.0, text_right, row.top + 28.0),
        meta: RectF::new(inner.left, row.top + 28.0, text_right, row.top + 48.0),
        switch,
        bar: RectF::new(
            inner.left,
            row.bottom - HERO_BAR_HEIGHT,
            inner.right,
            row.bottom,
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ValueCells {
    pub label: RectF,
    pub value: RectF,
}

fn value_cells(row: RectF, value_width: f32) -> ValueCells {
    let inner = row.padded();
    let value = RectF::new(inner.right - value_width, row.top, inner.right, row.bottom);
    ValueCells {
        label: inner.ending_at(value.left - CELL_PADDING),
        value,
    }
}

pub fn targets_link_cells(row: RectF) -> ValueCells {
    value_cells(row, TARGETS_VALUE_WIDTH)
}

pub fn action_cells(row: RectF, has_text_value: bool) -> ValueCells {
    value_cells(
        row,
        if has_text_value {
            ACTION_VALUE_WIDTH
        } else {
            CELL_PADDING * 2.0
        },
    )
}

pub fn hit_cells(row: RectF, has_value: bool) -> ValueCells {
    if has_value {
        value_cells(row, HIT_VALUE_WIDTH)
    } else {
        let inner = row.padded();
        ValueCells {
            label: inner,
            value: RectF::new(inner.right, row.top, inner.right, row.bottom),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwitchCells {
    pub label: RectF,
    pub switch: RectF,
}

pub fn toggle_cells(row: RectF) -> SwitchCells {
    let inner = row.padded();
    let switch = row.centered(inner.right - SWITCH_WIDTH, SWITCH_WIDTH, SWITCH_HEIGHT);
    SwitchCells {
        label: inner.ending_at(switch.left - CELL_PADDING),
        switch,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TargetCells {
    pub label: RectF,
    pub switch: Option<RectF>,
    pub remove: RectF,
}

pub fn target_cells(row: RectF, missing: bool) -> TargetCells {
    let inner = row.padded();
    let remove = row.centered(inner.right - REMOVE_SIZE, REMOVE_SIZE, REMOVE_SIZE);
    let switch = (!missing).then(|| {
        row.centered(
            remove.left - CELL_PADDING - SWITCH_WIDTH,
            SWITCH_WIDTH,
            SWITCH_HEIGHT,
        )
    });
    TargetCells {
        label: inner.ending_at(switch.unwrap_or(remove).left - CELL_PADDING),
        switch,
        remove,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConfirmCells {
    pub label: RectF,
    pub cancel: RectF,
    pub confirm: RectF,
}

pub fn confirm_cells(row: RectF) -> ConfirmCells {
    let inner = row.padded();
    let confirm = row.centered(inner.right - CONFIRM_WIDTH, CONFIRM_WIDTH, BUTTON_HEIGHT);
    let cancel = row.centered(
        confirm.left - ROW_INSET - CANCEL_WIDTH,
        CANCEL_WIDTH,
        BUTTON_HEIGHT,
    );
    ConfirmCells {
        label: inner.ending_at(cancel.left - CELL_PADDING),
        cancel,
        confirm,
    }
}

pub fn split_label(cell: RectF) -> (RectF, RectF) {
    let middle = cell.top + cell.height() * 0.5;
    (
        RectF::new(cell.left, middle - 17.0, cell.right, middle + 1.0),
        RectF::new(cell.left, middle + 1.0, cell.right, middle + 16.0),
    )
}

pub fn page_height_for(rows: &[PageRow], max_height: f32) -> f32 {
    (PAGE_LIST_TOP_DIP + content_height(rows))
        .max(PAGE_MIN_HEIGHT_DIP)
        .min(max_height)
}

fn content_height(rows: &[PageRow]) -> f32 {
    rows.iter().map(PageRow::height).sum::<f32>() + LIST_BOTTOM_PADDING
}

struct Stack {
    y: f32,
    dividers: Vec<f32>,
    hits: Vec<HitTarget>,
}

impl Stack {
    fn row(&mut self, height: f32, gap: f32, action: HitAction) {
        self.hits.push(HitTarget {
            rect: full_width_row(self.y, height),
            action,
        });
        self.y += height + gap;
    }

    fn divider(&mut self) {
        self.dividers.push(self.y + 6.0);
        self.y += 13.0;
    }
}

fn full_width_row(top: f32, height: f32) -> RectF {
    RectF::new(ROW_INSET, top, FLYOUT_WIDTH_DIP - ROW_INSET, top + height)
}

pub fn compute_layout(input: &LayoutInput<'_>) -> ComputedLayout {
    match input.view {
        ViewMode::Main => main_layout(input.has_update_pill),
        ViewMode::Settings => settings_layout(input.scroll_y, input.max_height),
        ViewMode::PauseList => page_layout(input),
    }
}

fn main_layout(has_update_pill: bool) -> ComputedLayout {
    let w = FLYOUT_WIDTH_DIP;
    let nav_rect = RectF::new(w - 42.0, 9.0, w - 12.0, 39.0);
    let update_pill_rect = has_update_pill.then(|| RectF::new(w - 124.0, 11.0, w - 48.0, 37.0));
    let mut pinned = vec![HitTarget {
        rect: nav_rect,
        action: HitAction::OpenSettings,
    }];
    pinned.extend(update_pill_rect.map(|rect| HitTarget {
        rect,
        action: HitAction::TriggerUpdate,
    }));

    let mut stack = Stack {
        y: HEADER_HEIGHT_DIP + 8.0,
        dividers: Vec::new(),
        hits: Vec::new(),
    };
    stack.row(HERO_HEIGHT, 0.0, HitAction::ToggleVrMode);
    stack.dividers.push(stack.y + 5.0);
    stack.y += 11.0;
    stack.row(42.0, 2.0, HitAction::ToggleAutostartWindows);
    stack.row(42.0, 2.0, HitAction::ToggleAutostartVr);

    ComputedLayout {
        view: ViewMode::Main,
        width: w,
        height: MAIN_VIEW_HEIGHT_DIP,
        viewport: RectF::new(0.0, HEADER_HEIGHT_DIP, w, MAIN_VIEW_HEIGHT_DIP),
        max_scroll: 0.0,
        nav_rect,
        update_pill_rect,
        search_rect: None,
        dividers: stack.dividers,
        rows: Vec::new(),
        pinned,
        scrolled: stack.hits,
    }
}

fn back_rect() -> RectF {
    RectF::new(10.0, 9.0, 40.0, 39.0)
}

fn settings_layout(scroll_y: f32, max_height: f32) -> ComputedLayout {
    let top = HEADER_HEIGHT_DIP + 8.0;
    let mut stack = Stack {
        y: top,
        dividers: Vec::new(),
        hits: Vec::new(),
    };
    stack.row(42.0, 0.0, HitAction::OpenPauseList);
    stack.divider();
    for action in [
        HitAction::ToggleWifiScan,
        HitAction::ToggleTimerHalfMs,
        HitAction::ToggleHighPriority,
        HitAction::ToggleWslShutdown,
    ] {
        stack.row(38.0, 2.0, action);
    }
    stack.y -= 2.0;
    stack.divider();
    for action in [
        HitAction::CycleHysteresis,
        HitAction::CycleLanguage,
        HitAction::CheckUpdatesManual,
        HitAction::OpenConfigToml,
        HitAction::EmergencyRestore,
        HitAction::OpenLogs,
    ] {
        stack.row(36.0, 2.0, action);
    }
    let content_bottom = stack.y + 6.0;
    let height = content_bottom.min(max_height);
    let max_scroll = (content_bottom - height).max(0.0);
    let offset = scroll_y.clamp(0.0, max_scroll);
    for hit in &mut stack.hits {
        hit.rect.top -= offset;
        hit.rect.bottom -= offset;
    }
    for divider in &mut stack.dividers {
        *divider -= offset;
    }

    ComputedLayout {
        view: ViewMode::Settings,
        width: FLYOUT_WIDTH_DIP,
        height,
        viewport: RectF::new(0.0, HEADER_HEIGHT_DIP, FLYOUT_WIDTH_DIP, height),
        max_scroll,
        nav_rect: back_rect(),
        update_pill_rect: None,
        search_rect: None,
        dividers: stack.dividers,
        rows: Vec::new(),
        pinned: vec![HitTarget {
            rect: back_rect(),
            action: HitAction::BackToMain,
        }],
        scrolled: stack.hits,
    }
}

fn page_layout(input: &LayoutInput<'_>) -> ComputedLayout {
    let (page_rows, page_height): (&[PageRow], f32) = input
        .page
        .as_ref()
        .map_or((&[], PAGE_MIN_HEIGHT_DIP), |page| (page.rows, page.height));
    let height = page_height.min(input.max_height);
    let viewport = RectF::new(0.0, PAGE_LIST_TOP_DIP, FLYOUT_WIDTH_DIP, height);
    let max_scroll = (content_height(page_rows) - viewport.height()).max(0.0);
    let search_rect = RectF::new(
        14.0,
        HEADER_HEIGHT_DIP + 8.0,
        FLYOUT_WIDTH_DIP - 14.0,
        HEADER_HEIGHT_DIP + 40.0,
    );

    let mut rows = Vec::with_capacity(page_rows.len());
    let mut scrolled = Vec::new();
    let mut dividers = Vec::new();
    let mut y = PAGE_LIST_TOP_DIP - input.scroll_y.clamp(0.0, max_scroll);
    for (index, row) in page_rows.iter().enumerate() {
        let rect = full_width_row(y, row.height());
        push_row_hits(&mut scrolled, rect, index, row);
        if *row == PageRow::Divider {
            dividers.push(y + 6.0);
        }
        rows.push(rect);
        y += row.height();
    }

    ComputedLayout {
        view: ViewMode::PauseList,
        width: FLYOUT_WIDTH_DIP,
        height,
        viewport,
        max_scroll,
        nav_rect: back_rect(),
        update_pill_rect: None,
        search_rect: Some(search_rect),
        dividers,
        rows,
        pinned: vec![
            HitTarget {
                rect: back_rect(),
                action: HitAction::BackToSettings,
            },
            HitTarget {
                rect: search_rect,
                action: HitAction::FocusSearch,
            },
        ],
        scrolled,
    }
}

fn push_row_hits(hits: &mut Vec<HitTarget>, rect: RectF, index: usize, row: &PageRow) {
    let mut push = |rect, action| hits.push(HitTarget { rect, action });
    match row {
        PageRow::Target(item) => {
            push(
                target_cells(rect, item.missing).remove,
                HitAction::AskRemoval(index),
            );
            if !item.missing {
                push(rect, HitAction::ToggleTarget(index));
            }
        }
        PageRow::ConfirmRemoval { .. } => {
            let cells = confirm_cells(rect);
            push(cells.cancel, HitAction::CancelRemoval);
            push(cells.confirm, HitAction::ConfirmRemoval);
        }
        PageRow::Hit { hit, .. } if !hit.already_added => push(rect, HitAction::AddHit(index)),
        PageRow::WidenSearch { .. } => push(rect, HitAction::WidenSearch),
        PageRow::VrExecutable(Some(_)) => push(rect, HitAction::AddVrExecutable),
        _ => {}
    }
}

pub fn hit_test(layout: &ComputedLayout, x: f32, y: f32) -> Option<HitAction> {
    let targets = if layout.viewport.contains(x, y) {
        &layout.scrolled
    } else {
        &layout.pinned
    };
    targets
        .iter()
        .find(|target| target.rect.contains(x, y))
        .map(|target| target.action)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pause_page::{PAGE_ROW_HEIGHT, TargetRow};
    use vr_pulse_core::catalog::{CatalogEntry, SearchHit, SearchScope, TargetRef};

    fn overlap(first: RectF, second: RectF) -> bool {
        first.left < second.right
            && second.left < first.right
            && first.top < second.bottom
            && second.top < first.bottom
    }

    fn assert_separate_inside(row: RectF, cells: &[RectF]) {
        for (index, cell) in cells.iter().enumerate() {
            assert!(cell.width() >= 0.0 && cell.left >= row.left && cell.right <= row.right);
            assert!(cell.top >= row.top && cell.bottom <= row.bottom);
            for other in &cells[index + 1..] {
                assert!(!overlap(*cell, *other), "{cell:?} {other:?}");
            }
        }
    }

    fn targets(count: usize) -> Vec<PageRow> {
        if count == 0 {
            return vec![PageRow::EmptyList];
        }
        (0..count)
            .map(|index| {
                PageRow::Target(TargetRow {
                    target: TargetRef::service(format!("svc{index}")),
                    label: format!("Service {index}"),
                    enabled: true,
                    missing: index == 0,
                })
            })
            .collect()
    }

    fn page(rows: &[PageRow], scroll_y: f32, height: f32) -> ComputedLayout {
        compute_layout(&LayoutInput {
            view: ViewMode::PauseList,
            has_update_pill: false,
            scroll_y,
            max_height: MAX_HEIGHT_DIP,
            page: Some(PageGeometry { rows, height }),
        })
    }

    fn plain(view: ViewMode, has_update_pill: bool, scroll_y: f32, max: f32) -> ComputedLayout {
        compute_layout(&LayoutInput {
            view,
            has_update_pill,
            scroll_y,
            max_height: max,
            page: None,
        })
    }

    fn rect_of(layout: &ComputedLayout, action: HitAction) -> RectF {
        layout
            .scrolled
            .iter()
            .find(|hit| hit.action == action)
            .unwrap()
            .rect
    }

    #[test]
    fn main_view_has_zero_layout_shift_with_or_without_update_badge() {
        let without = plain(ViewMode::Main, false, 0.0, MAX_HEIGHT_DIP);
        let with_badge = plain(ViewMode::Main, true, 0.0, MAX_HEIGHT_DIP);
        assert_eq!(without.height, with_badge.height);
        assert_eq!(without.scrolled, with_badge.scrolled);
        assert_eq!(without.dividers, with_badge.dividers);
        assert_eq!(without.height, MAIN_VIEW_HEIGHT_DIP);
    }

    #[test]
    fn progress_bar_fits_inside_the_unchanged_hero_row() {
        let layout = plain(ViewMode::Main, false, 0.0, MAX_HEIGHT_DIP);
        let row = rect_of(&layout, HitAction::ToggleVrMode);
        assert_eq!(row.height(), HERO_HEIGHT);
        let cells = hero_cells(row);
        assert_separate_inside(row, &[cells.label, cells.meta, cells.switch, cells.bar]);
        assert_eq!(cells.bar.height(), 3.0);
        assert_eq!(cells.bar.bottom, row.bottom);
        assert!(row.bottom < layout.dividers[0]);
    }

    #[test]
    fn cells_never_overlap_in_any_kind_of_row() {
        let row = full_width_row(200.0, PAGE_ROW_HEIGHT);
        let target = target_cells(row, false);
        assert_separate_inside(row, &[target.label, target.switch.unwrap(), target.remove]);
        assert!(target.remove.width() >= 28.0 && target.remove.height() >= 28.0);
        let missing = target_cells(row, true);
        assert_eq!(missing.switch, None);
        assert_eq!(missing.remove, target.remove);
        assert_separate_inside(row, &[missing.label, missing.remove]);
        let confirm = confirm_cells(row);
        assert_separate_inside(row, &[confirm.label, confirm.cancel, confirm.confirm]);
        for cells in [
            hit_cells(row, true),
            hit_cells(row, false),
            action_cells(row, true),
            action_cells(row, false),
            targets_link_cells(row),
        ] {
            assert_separate_inside(row, &[cells.label, cells.value]);
        }
        let toggle = toggle_cells(row);
        assert_separate_inside(row, &[toggle.label, toggle.switch]);
        let (name, sub) = split_label(target.label);
        assert_separate_inside(row, &[name, sub]);
    }

    #[test]
    fn page_height_is_bounded_for_any_number_of_targets() {
        for (count, expected) in [(0, 356.0), (1, 356.0), (10, 524.0), (60, 630.0)] {
            assert_eq!(page_height_for(&targets(count), MAX_HEIGHT_DIP), expected);
        }
        assert_eq!(page_height_for(&targets(60), 500.0), 500.0);
        assert_eq!(page_height_for(&targets(1), 300.0), 300.0);
    }

    #[test]
    fn page_height_does_not_follow_the_search_results() {
        let height = page_height_for(&targets(10), MAX_HEIGHT_DIP);
        let results = vec![PageRow::Section(SearchScope::Running), PageRow::NoResults];
        assert_eq!(page(&results, 0.0, height).height, height);
        assert_eq!(page(&targets(60), 0.0, height).height, height);
        assert_eq!(
            page(&results, 0.0, height).search_rect,
            page(&targets(60), 900.0, height).search_rect
        );
    }

    #[test]
    fn every_row_can_be_reached_by_scrolling() {
        for count in [1, 10, 60] {
            let rows = targets(count);
            let height = page_height_for(&rows, MAX_HEIGHT_DIP);
            let max_scroll = page(&rows, 0.0, height).max_scroll;
            for index in 0..count {
                let reached = (0..=max_scroll.ceil() as usize).step_by(8).any(|scroll| {
                    let layout = page(&rows, scroll as f32, height);
                    let rect = layout.rows[index];
                    rect.top >= layout.viewport.top && rect.bottom <= layout.viewport.bottom
                });
                assert!(reached, "row {index} of {count}");
            }
        }
        let small = plain(ViewMode::Settings, false, 0.0, 300.0);
        let end = plain(ViewMode::Settings, false, small.max_scroll, 300.0);
        assert!(rect_of(&end, HitAction::OpenLogs).bottom <= 300.0);
    }

    #[test]
    fn rows_hidden_under_pinned_areas_are_not_clickable_but_visible_parts_are() {
        let rows = targets(60);
        let layout = page(&rows, 20.0, MAX_HEIGHT_DIP);
        assert!(layout.rows[0].top < PAGE_LIST_TOP_DIP);
        assert_eq!(hit_test(&layout, 60.0, PAGE_LIST_TOP_DIP - 2.0), None);
        assert_eq!(hit_test(&layout, 60.0, 70.0), Some(HitAction::FocusSearch));
        assert_eq!(
            hit_test(&layout, 20.0, 20.0),
            Some(HitAction::BackToSettings)
        );
        let layout = page(&rows, 42.0 + 20.0, MAX_HEIGHT_DIP);
        assert_eq!(
            hit_test(&layout, 60.0, PAGE_LIST_TOP_DIP + 4.0),
            Some(HitAction::ToggleTarget(1))
        );

        let settings = plain(ViewMode::Settings, false, 60.0, 400.0);
        assert_eq!(hit_test(&settings, 60.0, 40.0), None);
        let toggle = rect_of(&settings, HitAction::ToggleWifiScan);
        assert!(toggle.top >= HEADER_HEIGHT_DIP || toggle.bottom > HEADER_HEIGHT_DIP);
        let partly = plain(ViewMode::Settings, false, 30.0, 400.0);
        assert!(rect_of(&partly, HitAction::OpenPauseList).top < HEADER_HEIGHT_DIP);
        assert_eq!(
            hit_test(&partly, 60.0, HEADER_HEIGHT_DIP + 4.0),
            Some(HitAction::OpenPauseList)
        );
    }

    #[test]
    fn the_cross_removes_and_the_rest_of_the_row_toggles() {
        let rows = targets(3);
        let layout = page(&rows, 0.0, 400.0);
        let row = layout.rows[1];
        let (x, y) = target_cells(row, false).remove.center();
        assert_eq!(hit_test(&layout, x, y), Some(HitAction::AskRemoval(1)));
        for x in [row.left + 1.0, 150.0, 250.0, row.right - 1.0] {
            assert_eq!(hit_test(&layout, x, y), Some(HitAction::ToggleTarget(1)));
        }
        let missing_y = layout.rows[0].center().1;
        assert_eq!(hit_test(&layout, 60.0, missing_y), None);
        assert_eq!(
            hit_test(&layout, x, missing_y),
            Some(HitAction::AskRemoval(0))
        );
    }

    #[test]
    fn results_already_in_the_list_are_not_clickable() {
        let hit = |already_added| PageRow::Hit {
            hit: SearchHit {
                entry: CatalogEntry {
                    target: TargetRef::app("steam.exe"),
                    display_name: "Steam".to_owned(),
                    running: true,
                    instances: 1,
                    memory_bytes: 0,
                },
                already_added,
            },
            highlighted: false,
        };
        let layout = page(&[hit(true), hit(false)], 0.0, 400.0);
        assert_eq!(hit_test(&layout, 60.0, layout.rows[0].center().1), None);
        assert_eq!(
            hit_test(&layout, 60.0, layout.rows[1].center().1),
            Some(HitAction::AddHit(1))
        );
    }
}
