use vr_pulse_core::config::AppConfig;

pub const FLYOUT_WIDTH_DIP: f32 = 328.0;
pub const HEADER_HEIGHT_DIP: f32 = 48.0;
pub const MAIN_VIEW_HEIGHT_DIP: f32 = 214.0;
pub const SETTINGS_MAX_HEIGHT_DIP: f32 = 630.0;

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
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }

    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Main,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitAction {
    OpenSettings,
    BackToMain,
    TriggerUpdate,
    ToggleVrMode,
    ToggleAutostartWindows,
    ToggleAutostartVr,
    ToggleWifiScan,
    ToggleTimerHalfMs,
    ToggleHighPriority,
    ToggleWslShutdown,
    ToggleService(usize),
    ToggleProcess(usize),
    FocusInlineAdd,
    CycleHysteresis,
    CycleLanguage,
    CheckUpdatesManual,
    OpenConfigToml,
    EmergencyRestore,
    OpenLogs,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitTarget {
    pub rect: RectF,
    pub action: HitAction,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChipLayout {
    pub rect: RectF,
    pub label: String,
    pub enabled: bool,
    pub action: HitAction,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComputedLayout {
    pub view: ViewMode,
    pub width: f32,
    pub height: f32,
    pub content_height: f32,
    pub header_rect: RectF,
    pub gear_or_back_rect: RectF,
    pub update_pill_rect: Option<RectF>,
    pub inline_input_rect: Option<RectF>,
    pub chips: Vec<ChipLayout>,
    pub hits: Vec<HitTarget>,
}

pub fn compute_layout(
    view: ViewMode,
    config: &AppConfig,
    has_update_pill: bool,
    scroll_y: f32,
) -> ComputedLayout {
    let w = FLYOUT_WIDTH_DIP;
    let header_rect = RectF::new(0.0, 0.0, w, HEADER_HEIGHT_DIP);
    let mut hits = Vec::new();
    let mut chips = Vec::new();

    match view {
        ViewMode::Main => {
            let gear_rect = RectF::new(w - 42.0, 9.0, w - 12.0, 39.0);
            hits.push(HitTarget {
                rect: gear_rect,
                action: HitAction::OpenSettings,
            });
            let update_pill_rect = if has_update_pill {
                let rect = RectF::new(w - 124.0, 11.0, w - 48.0, 37.0);
                hits.push(HitTarget {
                    rect,
                    action: HitAction::TriggerUpdate,
                });
                Some(rect)
            } else {
                None
            };

            let y_hero = HEADER_HEIGHT_DIP + 8.0;
            hits.push(HitTarget {
                rect: RectF::new(8.0, y_hero, w - 8.0, y_hero + 56.0),
                action: HitAction::ToggleVrMode,
            });

            let y_cb1 = y_hero + 56.0 + 11.0;
            hits.push(HitTarget {
                rect: RectF::new(8.0, y_cb1, w - 8.0, y_cb1 + 42.0),
                action: HitAction::ToggleAutostartWindows,
            });

            let y_cb2 = y_cb1 + 42.0 + 2.0;
            hits.push(HitTarget {
                rect: RectF::new(8.0, y_cb2, w - 8.0, y_cb2 + 42.0),
                action: HitAction::ToggleAutostartVr,
            });

            ComputedLayout {
                view,
                width: w,
                height: MAIN_VIEW_HEIGHT_DIP,
                content_height: MAIN_VIEW_HEIGHT_DIP,
                header_rect,
                gear_or_back_rect: gear_rect,
                update_pill_rect,
                inline_input_rect: None,
                chips,
                hits,
            }
        }
        ViewMode::Settings => {
            let back_rect = RectF::new(10.0, 9.0, 40.0, 39.0);
            hits.push(HitTarget {
                rect: back_rect,
                action: HitAction::BackToMain,
            });

            let mut y = HEADER_HEIGHT_DIP + 8.0 - scroll_y;
            let toggles = [
                HitAction::ToggleWifiScan,
                HitAction::ToggleTimerHalfMs,
                HitAction::ToggleHighPriority,
                HitAction::ToggleWslShutdown,
            ];
            for action in toggles {
                hits.push(HitTarget {
                    rect: RectF::new(8.0, y, w - 8.0, y + 38.0),
                    action,
                });
                y += 40.0;
            }

            y += 9.0;
            y += 22.0;

            let mut cx = 14.0f32;
            let max_x = w - 14.0;
            let chip_h = 26.0f32;
            let gap = 6.0f32;

            let mut items: Vec<(String, bool, HitAction)> = Vec::new();
            for (idx, svc) in config.services.iter().enumerate() {
                items.push((
                    svc.label.clone(),
                    svc.enabled,
                    HitAction::ToggleService(idx),
                ));
            }
            for (idx, proc_item) in config.processes.iter().enumerate() {
                items.push((
                    proc_item.label.clone(),
                    proc_item.enabled,
                    HitAction::ToggleProcess(idx),
                ));
            }

            for (label, enabled, action) in items {
                let chip_w = ((label.chars().count() as f32) * 7.2 + 20.0).clamp(54.0, 146.0);
                if cx + chip_w > max_x && cx > 14.0 {
                    cx = 14.0;
                    y += chip_h + gap;
                }
                let rect = RectF::new(cx, y, cx + chip_w, y + chip_h);
                chips.push(ChipLayout {
                    rect,
                    label,
                    enabled,
                    action,
                });
                hits.push(HitTarget { rect, action });
                cx += chip_w + gap;
            }
            y += chip_h + 10.0;

            let inline_rect = RectF::new(14.0, y, w - 14.0, y + 32.0);
            hits.push(HitTarget {
                rect: inline_rect,
                action: HitAction::FocusInlineAdd,
            });
            y += 32.0 + 12.0;

            let action_rows = [
                HitAction::CycleHysteresis,
                HitAction::CycleLanguage,
                HitAction::CheckUpdatesManual,
                HitAction::OpenConfigToml,
                HitAction::EmergencyRestore,
                HitAction::OpenLogs,
            ];
            for action in action_rows {
                hits.push(HitTarget {
                    rect: RectF::new(8.0, y, w - 8.0, y + 36.0),
                    action,
                });
                y += 38.0;
            }

            let content_height = y + scroll_y + 8.0;
            let height = content_height.min(SETTINGS_MAX_HEIGHT_DIP);

            ComputedLayout {
                view,
                width: w,
                height,
                content_height,
                header_rect,
                gear_or_back_rect: back_rect,
                update_pill_rect: None,
                inline_input_rect: Some(inline_rect),
                chips,
                hits,
            }
        }
    }
}

pub fn hit_test(layout: &ComputedLayout, x: f32, y: f32) -> Option<HitAction> {
    if y < HEADER_HEIGHT_DIP {
        if layout.gear_or_back_rect.contains(x, y) {
            return Some(if layout.view == ViewMode::Main {
                HitAction::OpenSettings
            } else {
                HitAction::BackToMain
            });
        }
        if let Some(pill) = layout.update_pill_rect
            && pill.contains(x, y)
        {
            return Some(HitAction::TriggerUpdate);
        }
        return None;
    }

    for target in &layout.hits {
        if target.rect.top >= HEADER_HEIGHT_DIP && target.rect.contains(x, y) {
            return Some(target.action);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_view_has_zero_layout_shift_with_or_without_update_badge() {
        let cfg = AppConfig::default();
        let without = compute_layout(ViewMode::Main, &cfg, false, 0.0);
        let with_upd = compute_layout(ViewMode::Main, &cfg, true, 0.0);
        assert_eq!(without.height, with_upd.height);
        assert_eq!(without.width, with_upd.width);

        let vr_without = without
            .hits
            .iter()
            .find(|h| h.action == HitAction::ToggleVrMode)
            .unwrap()
            .rect;
        let vr_with = with_upd
            .hits
            .iter()
            .find(|h| h.action == HitAction::ToggleVrMode)
            .unwrap()
            .rect;
        assert_eq!(vr_without, vr_with);
        assert!(vr_without.width() >= FLYOUT_WIDTH_DIP - 20.0);
    }

    #[test]
    fn settings_view_exposes_inline_add_without_nested_modals() {
        let cfg = AppConfig::default();
        let layout = compute_layout(ViewMode::Settings, &cfg, false, 0.0);
        assert!(layout.inline_input_rect.is_some());
        assert!(layout.chips.len() >= 9);
    }
}
