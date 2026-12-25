//! Geometry/state derived from Code-OSS Workbench layout (pinned source in README).
//! Copyright (c) Microsoft Corporation. All rights reserved.
//! Licensed under the MIT License; see LICENSE-CODE-OSS.txt.
//!
//! Renderer independent, in logical pixels. No DOM, resize callbacks,
//! allocations proportional to workspace size, or window-management calls.
//! Supports the non-floating standard workbench subset.
use serde::{Deserialize, Serialize};

pub const TITLEBAR_HEIGHT: f32 = 35.0;
pub const TITLEBAR_WITHOUT_COMMAND_HEIGHT: f32 = 30.0;
pub const ACTIVITY_WIDTH: f32 = 48.0;
pub const ACTIVITY_COMPACT_WIDTH: f32 = 36.0;
pub const STATUS_HEIGHT: f32 = 22.0;
pub const TAB_HEIGHT: f32 = 35.0;
pub const TAB_COMPACT_HEIGHT: f32 = 22.0;
pub const TAB_MODERN_HEIGHT: f32 = 32.0;
pub const TAB_MODERN_COMPACT_HEIGHT: f32 = 28.0;
pub const TAB_CONNECTED_HEIGHT: f32 = 29.0;
pub const TAB_CONNECTED_COMPACT_HEIGHT: f32 = 25.0;
pub const BREADCRUMB_HEIGHT: f32 = 22.0;
pub const SIDEBAR_MIN_WIDTH: f32 = 170.0;
pub const AUXILIARY_MIN_WIDTH: f32 = 170.0;
pub const PANEL_MIN_HEIGHT: f32 = 77.0;
pub const PANEL_MIN_WIDTH: f32 = 300.0;
pub const EDITOR_MIN_WIDTH: f32 = 220.0;
pub const EDITOR_MIN_HEIGHT: f32 = 70.0;
const MAX_DIMENSION: f32 = 1e6;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}
impl Rect {
    fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
    pub fn right(self) -> f32 {
        self.x + self.width
    }
    pub fn bottom(self) -> f32 {
        self.y + self.height
    }
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn visible(self) -> bool {
        self.width > 0.0 && self.height > 0.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    #[default]
    Left,
    Right,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelPosition {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
}
impl PanelPosition {
    pub fn horizontal(self) -> bool {
        matches!(self, Self::Bottom | Self::Top)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelAlignment {
    #[default]
    Center,
    Left,
    Right,
    Justify,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabStyle {
    #[default]
    Classic,
    ClassicCompact,
    Modern,
    ModernCompact,
    Connected,
    ConnectedCompact,
}
impl TabStyle {
    pub fn height(self) -> f32 {
        match self {
            Self::Classic => TAB_HEIGHT,
            Self::ClassicCompact => TAB_COMPACT_HEIGHT,
            Self::Modern => TAB_MODERN_HEIGHT,
            Self::ModernCompact => TAB_MODERN_COMPACT_HEIGHT,
            Self::Connected => TAB_CONNECTED_HEIGHT,
            Self::ConnectedCompact => TAB_CONNECTED_COMPACT_HEIGHT,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Title,
    Activity,
    Sidebar,
    Auxiliary,
    Panel,
    Tabs,
    Breadcrumbs,
    Status,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sash {
    pub part: Part,
    pub axis: Axis,
    /// Add pointer_delta * growth_sign to the pane size.
    pub growth_sign: f32,
    pub bounds: Rect,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub title: Rect,
    pub activity: Rect,
    pub sidebar: Rect,
    pub auxiliary: Rect,
    pub panel: Rect,
    /// Whole editor including tabs/breadcrumbs.
    pub editor: Rect,
    pub tabs: Rect,
    pub breadcrumbs: Rect,
    /// Actual text/editor surface below editor chrome.
    pub content: Rect,
    pub status: Rect,
    /// A native window smaller than the requested hard minima uses clipped
    /// dimensions until enlarged instead of overlapping panes.
    pub squeezed: bool,
    pub sashes: Vec<Sash>,
}
impl Layout {
    pub fn rect(&self, part: Part) -> Rect {
        match part {
            Part::Title => self.title,
            Part::Activity => self.activity,
            Part::Sidebar => self.sidebar,
            Part::Auxiliary => self.auxiliary,
            Part::Panel => self.panel,
            Part::Tabs => self.tabs,
            Part::Breadcrumbs => self.breadcrumbs,
            Part::Status => self.status,
        }
    }
    pub fn sash_at(&self, x: f32, y: f32) -> Option<Sash> {
        self.sashes
            .iter()
            .copied()
            .find(|s| s.bounds.contains(x, y))
    }
}
/// Store preferred, not squeezed, pane sizes. Visibility and positioning can
/// be changed before a first layout; reflow never overwrites preferences.
/// Serialize to an application-managed local settings store if desired.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutState {
    pub sidebar_side: Side,
    pub panel_position: PanelPosition,
    pub panel_alignment: PanelAlignment,
    pub sidebar_width: f32,
    pub auxiliary_width: f32,
    pub panel_width: f32,
    pub panel_height: f32,
    pub title_visible: bool,
    pub command_center: bool,
    pub activity_visible: bool,
    pub activity_compact: bool,
    pub sidebar_visible: bool,
    pub auxiliary_visible: bool,
    pub panel_visible: bool,
    pub tabs_visible: bool,
    pub tabs_style: TabStyle,
    pub breadcrumbs_visible: bool,
    pub status_visible: bool,
}
impl Default for LayoutState {
    fn default() -> Self {
        Self::new(1200.0, 900.0)
    }
}
fn size(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, MAX_DIMENSION)
    } else {
        0.0
    }
}
fn preference(v: f32, min: f32) -> f32 {
    size(v).max(min)
}
impl LayoutState {
    /// Normal local workspace with primary sidebar and no secondary/panel.
    pub fn new(width: f32, height: f32) -> Self {
        let (w, h) = (size(width), size(height));
        Self {
            sidebar_side: Side::Left,
            panel_position: PanelPosition::Bottom,
            panel_alignment: PanelAlignment::Center,
            sidebar_width: (w / 4.0).min(300.0),
            auxiliary_width: (w / 4.0).min(300.0),
            panel_width: w / 4.0,
            panel_height: h / 3.0,
            title_visible: true,
            command_center: true,
            activity_visible: true,
            activity_compact: false,
            sidebar_visible: true,
            auxiliary_visible: false,
            panel_visible: false,
            tabs_visible: true,
            tabs_style: TabStyle::Classic,
            breadcrumbs_visible: true,
            status_visible: true,
        }
    }
    pub fn toggle(&mut self, part: Part) {
        let v = match part {
            Part::Title => &mut self.title_visible,
            Part::Activity => &mut self.activity_visible,
            Part::Sidebar => &mut self.sidebar_visible,
            Part::Auxiliary => &mut self.auxiliary_visible,
            Part::Panel => &mut self.panel_visible,
            Part::Tabs => &mut self.tabs_visible,
            Part::Breadcrumbs => &mut self.breadcrumbs_visible,
            Part::Status => &mut self.status_visible,
        };
        *v = !*v;
    }
    /// Resize a visible flexible pane by logical delta (positive = larger).
    /// Reserve the existing neighbors and editor minimum. Invisible pane
    /// preferences are untouched, and resize never exceeds feasible space.
    pub fn resize(&mut self, part: Part, delta: f32, width: f32, height: f32) -> bool {
        if !delta.is_finite() {
            return false;
        }
        let l = self.layout(width, height);
        let rect = l.rect(part);
        if !rect.visible() {
            return false;
        }
        let (current, limit, min, target) = match part {
            Part::Sidebar => (
                rect.width,
                rect.width + (l.editor.width - EDITOR_MIN_WIDTH).max(0.0),
                SIDEBAR_MIN_WIDTH,
                &mut self.sidebar_width,
            ),
            Part::Auxiliary => (
                rect.width,
                rect.width + (l.editor.width - EDITOR_MIN_WIDTH).max(0.0),
                AUXILIARY_MIN_WIDTH,
                &mut self.auxiliary_width,
            ),
            Part::Panel if self.panel_position.horizontal() => (
                rect.height,
                rect.height + (l.editor.height - EDITOR_MIN_HEIGHT).max(0.0),
                PANEL_MIN_HEIGHT,
                &mut self.panel_height,
            ),
            Part::Panel => (
                rect.width,
                rect.width + (l.editor.width - EDITOR_MIN_WIDTH).max(0.0),
                PANEL_MIN_WIDTH,
                &mut self.panel_width,
            ),
            _ => return false,
        };
        if !delta.is_finite() || delta == 0.0 || limit < min {
            return false;
        }
        let next = (current + delta).clamp(min, limit);
        if (next - current).abs() < 0.001 {
            return false;
        }
        *target = next;
        true
    }
    pub fn layout(&self, width: f32, height: f32) -> Layout {
        let (w, h) = (size(width), size(height));
        let title_h = if self.title_visible {
            if self.command_center {
                TITLEBAR_HEIGHT
            } else {
                TITLEBAR_WITHOUT_COMMAND_HEIGHT
            }
        } else {
            0.0
        }
        .min(h);
        let status_h = if self.status_visible {
            STATUS_HEIGHT
        } else {
            0.0
        }
        .min(h - title_h);
        let middle_y = title_h;
        let middle_h = h - title_h - status_h;
        let title = Rect::new(0.0, 0.0, w, title_h);
        let status = Rect::new(0.0, h - status_h, w, status_h);
        let activity_w = if self.activity_visible {
            if self.activity_compact {
                ACTIVITY_COMPACT_WIDTH
            } else {
                ACTIVITY_WIDTH
            }
        } else {
            0.0
        }
        .min(w);
        let content_w = w - activity_w;
        let x0 = if self.sidebar_side == Side::Left {
            activity_w
        } else {
            0.0
        };
        let x1 = x0 + content_w;
        let activity = Rect::new(
            if self.sidebar_side == Side::Left {
                0.0
            } else {
                x1
            },
            middle_y,
            activity_w,
            middle_h,
        );
        let horizontal = self.panel_position.horizontal();
        let side_min = if self.sidebar_visible {
            SIDEBAR_MIN_WIDTH
        } else {
            0.0
        };
        let aux_min = if self.auxiliary_visible {
            AUXILIARY_MIN_WIDTH
        } else {
            0.0
        };
        let vp_min = if self.panel_visible && !horizontal {
            PANEL_MIN_WIDTH
        } else {
            0.0
        };
        let mut pane_widths = [
            if self.auxiliary_visible {
                preference(self.auxiliary_width, aux_min)
            } else {
                0.0
            },
            if vp_min > 0.0 {
                preference(self.panel_width, vp_min)
            } else {
                0.0
            },
            if self.sidebar_visible {
                preference(self.sidebar_width, side_min)
            } else {
                0.0
            },
        ];
        shrink(
            &mut pane_widths,
            [aux_min, vp_min, side_min],
            (content_w - EDITOR_MIN_WIDTH).max(0.0),
        );
        let [aux_w, vp_w, side_w] = pane_widths;
        let (left_w, right_w) = if self.sidebar_side == Side::Left {
            (side_w, aux_w)
        } else {
            (aux_w, side_w)
        };
        let editor_w = (content_w - left_w - right_w - vp_w).max(0.0);

        let (left, right, panel, editor) = if horizontal {
            let panel_min = if self.panel_visible {
                PANEL_MIN_HEIGHT
            } else {
                0.0
            };
            let max = (middle_h - EDITOR_MIN_HEIGHT).max(0.0);
            let panel_h = if self.panel_visible {
                preference(self.panel_height, panel_min).min(max)
            } else {
                0.0
            };
            let editor_h = middle_h - panel_h;
            let top_panel = self.panel_position == PanelPosition::Top;
            let editor_y = middle_y + if top_panel { panel_h } else { 0.0 };
            let panel_y = middle_y + if top_panel { 0.0 } else { editor_h };
            // Port arrangeMiddleSectionNodes alignment rules: a "left"
            // horizontal panel extends under the physical-left side bar;
            // "right" extends under physical-right; "justify" spans both.
            let extend_left = matches!(
                self.panel_alignment,
                PanelAlignment::Left | PanelAlignment::Justify
            );
            let extend_right = matches!(
                self.panel_alignment,
                PanelAlignment::Right | PanelAlignment::Justify
            );
            let panel_x = x0 + if extend_left { 0.0 } else { left_w };
            let panel_right = x1 - if extend_right { 0.0 } else { right_w };
            (
                Rect::new(
                    x0,
                    if extend_left { editor_y } else { middle_y },
                    left_w,
                    if extend_left { editor_h } else { middle_h },
                ),
                Rect::new(
                    x1 - right_w,
                    if extend_right { editor_y } else { middle_y },
                    right_w,
                    if extend_right { editor_h } else { middle_h },
                ),
                Rect::new(panel_x, panel_y, (panel_right - panel_x).max(0.0), panel_h),
                Rect::new(x0 + left_w, editor_y, editor_w, editor_h),
            )
        } else {
            let panel_left = self.panel_position == PanelPosition::Left;
            let editor_x = x0 + left_w + if panel_left { vp_w } else { 0.0 };
            let panel_x = x0 + left_w + if panel_left { 0.0 } else { editor_w };
            (
                Rect::new(x0, middle_y, left_w, middle_h),
                Rect::new(x1 - right_w, middle_y, right_w, middle_h),
                Rect::new(panel_x, middle_y, vp_w, middle_h),
                Rect::new(editor_x, middle_y, editor_w, middle_h),
            )
        };
        let (sidebar, auxiliary) = if self.sidebar_side == Side::Left {
            (left, right)
        } else {
            (right, left)
        };
        let tabs_h = if self.tabs_visible {
            self.tabs_style.height()
        } else {
            0.0
        }
        .min(editor.height);
        let bc_h = if self.breadcrumbs_visible {
            BREADCRUMB_HEIGHT
        } else {
            0.0
        }
        .min(editor.height - tabs_h);
        let tabs = Rect::new(editor.x, editor.y, editor.width, tabs_h);
        let breadcrumbs = Rect::new(editor.x, editor.y + tabs_h, editor.width, bc_h);
        let content = Rect::new(
            editor.x,
            editor.y + tabs_h + bc_h,
            editor.width,
            (editor.height - tabs_h - bc_h).max(0.0),
        );
        let squeezed = content_w < (side_min + aux_min + vp_min + EDITOR_MIN_WIDTH)
            || middle_h
                < EDITOR_MIN_HEIGHT
                    + if self.panel_visible && horizontal {
                        PANEL_MIN_HEIGHT
                    } else {
                        0.0
                    }
            || (self.panel_visible && horizontal && panel.width < PANEL_MIN_WIDTH);
        let mut l = Layout {
            title,
            status,
            activity,
            sidebar,
            auxiliary,
            panel,
            editor,
            tabs,
            breadcrumbs,
            content,
            squeezed,
            sashes: Vec::with_capacity(3),
        };
        push_sash(
            &mut l.sashes,
            Part::Sidebar,
            sidebar,
            if self.sidebar_side == Side::Left {
                1.0
            } else {
                -1.0
            },
            Axis::X,
            w,
            h,
        );
        push_sash(
            &mut l.sashes,
            Part::Auxiliary,
            auxiliary,
            if self.sidebar_side == Side::Right {
                1.0
            } else {
                -1.0
            },
            Axis::X,
            w,
            h,
        );
        let (sign, axis) = match self.panel_position {
            PanelPosition::Left => (1.0, Axis::X),
            PanelPosition::Right => (-1.0, Axis::X),
            PanelPosition::Top => (1.0, Axis::Y),
            PanelPosition::Bottom => (-1.0, Axis::Y),
        };
        push_sash(&mut l.sashes, Part::Panel, panel, sign, axis, w, h);
        l
    }
}
/// Deflate from larger requested sizes to minima before allowing any collapse
/// below minima, as the split-view model distinguishes constraints from size.
/// If a very narrow native window cannot fit all minima, preserve the editor
/// and squeeze the secondary, panel and primary in that deterministic order.
fn shrink(sizes: &mut [f32; 3], minima: [f32; 3], available: f32) {
    let mut deficit = (sizes.iter().sum::<f32>() - available).max(0.0);
    for i in 0..3 {
        let take = (sizes[i] - minima[i]).max(0.0).min(deficit);
        sizes[i] -= take;
        deficit -= take;
    }
    for s in sizes {
        let take = (*s).min(deficit);
        *s -= take;
        deficit -= take;
    }
}
/// Sash overlay centered at the interior edge. It does not reserve space.
fn push_sash(out: &mut Vec<Sash>, part: Part, r: Rect, sign: f32, axis: Axis, w: f32, h: f32) {
    if !r.visible() {
        return;
    }
    const HALF: f32 = 2.0;
    let b = match axis {
        Axis::X => {
            let x = if sign > 0.0 { r.right() } else { r.x };
            if x <= 0.0 || x >= w {
                return;
            }
            let before = (x - HALF).max(0.0);
            let after = (x + HALF).min(w);
            Rect::new(before, r.y, after - before, r.height)
        }
        Axis::Y => {
            let y = if sign > 0.0 { r.bottom() } else { r.y };
            if y <= 0.0 || y >= h {
                return;
            }
            let before = (y - HALF).max(0.0);
            let after = (y + HALF).min(h);
            Rect::new(r.x, before, r.width, after - before)
        }
    };
    out.push(Sash {
        part,
        axis,
        growth_sign: sign,
        bounds: b,
    });
}
