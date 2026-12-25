// State/layout cases adapted from Code-OSS browser/layout and layout tests.
// Copyright (c) Microsoft Corporation. All rights reserved.
// MIT License: see ../LICENSE-CODE-OSS.txt.
use fe_ui_layout::*;

#[test]
fn source_standard_dimensions_and_defaults() {
    let s = LayoutState::new(1200.0, 900.0);
    let l = s.layout(1200.0, 900.0);
    assert_eq!(l.title.height, 35.0);
    assert_eq!(l.activity.width, 48.0);
    assert_eq!(l.sidebar.width, 300.0);
    assert_eq!(l.status.height, 22.0);
    assert_eq!(l.tabs.height, 35.0);
    assert_eq!(l.breadcrumbs.height, 22.0);
    assert_eq!(l.editor.x, 348.0);
    assert_eq!(l.editor.width, 852.0);
    assert_eq!(l.editor.height, 843.0);
    assert_eq!(l.content.y, 92.0);
    assert!(!l.panel.visible());
    assert!(!l.auxiliary.visible());
    assert!(!l.squeezed);
}
#[test]
fn source_panel_alignment_rules_span_correct_physical_side() {
    let mut s = LayoutState::new(1200.0, 900.0);
    s.sidebar_width = 200.0;
    s.auxiliary_width = 250.0;
    s.auxiliary_visible = true;
    s.panel_visible = true;
    s.panel_height = 200.0;
    for side in [Side::Left, Side::Right] {
        s.sidebar_side = side;
        let x0 = if side == Side::Left { 48.0 } else { 0.0 };
        let x1 = x0 + 1152.0;
        let left_w = if side == Side::Left { 200.0 } else { 250.0 };
        let right_w = if side == Side::Left { 250.0 } else { 200.0 };
        for position in [PanelPosition::Bottom, PanelPosition::Top] {
            s.panel_position = position;
            for (align, left_spanned, right_spanned) in [
                (PanelAlignment::Center, false, false),
                (PanelAlignment::Left, true, false),
                (PanelAlignment::Right, false, true),
                (PanelAlignment::Justify, true, true),
            ] {
                s.panel_alignment = align;
                let l = s.layout(1200.0, 900.0);
                assert_eq!(l.panel.height, 200.0);
                assert_eq!(l.panel.x, x0 + if left_spanned { 0.0 } else { left_w });
                assert_eq!(
                    l.panel.right(),
                    x1 - if right_spanned { 0.0 } else { right_w }
                );
                let (left, right) = if side == Side::Left {
                    (l.sidebar, l.auxiliary)
                } else {
                    (l.auxiliary, l.sidebar)
                };
                assert_eq!(left.height, if left_spanned { 643.0 } else { 843.0 });
                assert_eq!(right.height, if right_spanned { 643.0 } else { 843.0 });
                if position == PanelPosition::Bottom {
                    assert_eq!(l.panel.y, l.editor.bottom());
                } else {
                    assert_eq!(l.editor.y, l.panel.bottom());
                }
                let panel_sash = l.sashes.iter().find(|p| p.part == Part::Panel).unwrap();
                assert_eq!(panel_sash.bounds.x, l.panel.x);
                assert_eq!(panel_sash.bounds.width, l.panel.width);
            }
        }
    }
}
#[test]
fn source_vertical_panel_order_both_sides() {
    let mut s = LayoutState::new(1500.0, 900.0);
    s.auxiliary_visible = true;
    s.panel_visible = true;
    s.panel_width = 300.0;
    s.sidebar_width = 240.0;
    s.auxiliary_width = 200.0;
    for side in [Side::Left, Side::Right] {
        s.sidebar_side = side;
        for panel in [PanelPosition::Left, PanelPosition::Right] {
            s.panel_position = panel;
            let l = s.layout(1500.0, 900.0);
            let (left, right) = if side == Side::Left {
                (l.sidebar, l.auxiliary)
            } else {
                (l.auxiliary, l.sidebar)
            };
            assert_eq!(l.panel.width, 300.0);
            if panel == PanelPosition::Left {
                assert_eq!(left.right(), l.panel.x);
                assert_eq!(l.panel.right(), l.editor.x);
                assert_eq!(l.editor.right(), right.x);
            } else {
                assert_eq!(left.right(), l.editor.x);
                assert_eq!(l.editor.right(), l.panel.x);
                assert_eq!(l.panel.right(), right.x);
            }
            assert_eq!(l.panel.height, l.editor.height);
        }
    }
}
#[test]
fn upstream_visibility_before_first_layout_and_restore_preserves_sizes() {
    // Workbench layout.test.ts: setting hidden before initial layout changes
    // state, then the first grid derives from those values (no DOM required).
    let mut s = LayoutState::new(1300.0, 850.0);
    s.sidebar_width = 278.0;
    s.toggle(Part::Sidebar);
    s.toggle(Part::Status);
    s.toggle(Part::Activity);
    s.sidebar_side = Side::Right;
    let l = s.layout(1300.0, 850.0);
    assert_eq!(l.editor.width, 1300.0);
    assert!(!l.sidebar.visible());
    assert!(!l.status.visible());
    assert!(!l.activity.visible());
    s.toggle(Part::Sidebar);
    s.toggle(Part::Status);
    s.toggle(Part::Activity);
    let l = s.layout(1300.0, 850.0);
    assert_eq!(l.sidebar.width, 278.0);
    assert_eq!(l.sidebar.right(), l.activity.x);
    assert_eq!(l.status.height, 22.0);
}
#[test]
fn flexible_siblings_transfer_space_to_editor_with_clamped_resize() {
    let mut s = LayoutState::new(1300.0, 850.0);
    s.auxiliary_visible = true;
    s.auxiliary_width = 200.0;
    let old = s.layout(1300.0, 850.0);
    assert!(s.resize(Part::Sidebar, 40.0, 1300.0, 850.0));
    let new = s.layout(1300.0, 850.0);
    assert_eq!(new.sidebar.width, old.sidebar.width + 40.0);
    assert_eq!(new.editor.width, old.editor.width - 40.0);
    assert_eq!(new.auxiliary.width, old.auxiliary.width);
    assert!(s.resize(Part::Sidebar, 10000.0, 1300.0, 850.0));
    let new = s.layout(1300.0, 850.0);
    assert_eq!(new.editor.width, 220.0);
    assert_eq!(new.auxiliary.width, 200.0);
    assert!(s.resize(Part::Sidebar, -10000.0, 1300.0, 850.0));
    assert_eq!(s.layout(1300.0, 850.0).sidebar.width, 170.0);
    let old = s.clone();
    assert!(!s.resize(Part::Sidebar, f32::NAN, 1300.0, 850.0));
    assert_eq!(s, old);
}
#[test]
fn panel_resizes_each_orientation_and_restores_remembered_sizes() {
    let mut s = LayoutState::new(1400.0, 900.0);
    s.panel_visible = true;
    s.panel_height = 180.0;
    s.panel_width = 330.0;
    assert!(s.resize(Part::Panel, 40.0, 1400.0, 900.0));
    assert_eq!(s.layout(1400.0, 900.0).panel.height, 220.0);
    s.panel_position = PanelPosition::Right;
    assert_eq!(s.layout(1400.0, 900.0).panel.width, 330.0);
    assert!(s.resize(Part::Panel, 20.0, 1400.0, 900.0));
    assert_eq!(s.panel_width, 350.0);
    s.panel_position = PanelPosition::Bottom;
    assert_eq!(s.layout(1400.0, 900.0).panel.height, 220.0);
    s.toggle(Part::Panel);
    assert!(!s.resize(Part::Panel, 90.0, 1400.0, 900.0));
    s.toggle(Part::Panel);
    assert_eq!(s.layout(1400.0, 900.0).panel.height, 220.0);
}
#[test]
fn squeezed_layout_preserves_preferences_when_enlarged() {
    let mut s = LayoutState::new(1500.0, 900.0);
    s.auxiliary_visible = true;
    s.panel_visible = true;
    s.panel_position = PanelPosition::Right;
    s.panel_width = 360.0;
    let big = s.layout(1500.0, 900.0);
    let small = s.layout(700.0, 450.0);
    assert!(small.squeezed);
    assert!(small.editor.width >= 220.0);
    assert_eq!(s.layout(1500.0, 900.0), big);
}
#[test]
fn persisted_geometry_and_visibility_roundtrip_without_forgetting_hidden_sizes() {
    let mut s = LayoutState::new(1264.0, 843.0);
    s.sidebar_width = 272.5;
    s.auxiliary_width = 196.0;
    s.panel_width = 331.0;
    s.panel_height = 210.0;
    s.panel_visible = true;
    s.panel_alignment = PanelAlignment::Justify;
    s.sidebar_side = Side::Right;
    s.tabs_style = TabStyle::ModernCompact;
    s.toggle(Part::Sidebar);
    let stored = serde_json::to_string(&s).unwrap();
    let mut state: LayoutState = serde_json::from_str(&stored).unwrap();
    assert_eq!(state, s);
    assert_eq!(state.layout(1264.0, 843.0), s.layout(1264.0, 843.0));
    state.toggle(Part::Sidebar);
    assert_eq!(state.layout(1264.0, 843.0).sidebar.width, 272.5);
    let legacy: LayoutState = serde_json::from_str("{\"sidebar_width\":223}").unwrap();
    assert_eq!(legacy.sidebar_width, 223.0);
    assert!(legacy.sidebar_visible);
}
fn overlaps(a: Rect, b: Rect) -> bool {
    a.visible()
        && b.visible()
        && a.right().min(b.right()) - a.x.max(b.x) > 0.02
        && a.bottom().min(b.bottom()) - a.y.max(b.y) > 0.02
}
#[test]
fn small_windows_do_not_overlap_or_generate_invalid_rects() {
    // Bounded matrix across placements and clipped dimensions.
    for width in [0.0, 1.0, 35.0, 100.0, 220.0, 425.5, 700.0, 1150.25, 1700.0] {
        for height in [0.0, 1.0, 35.0, 60.0, 145.0, 400.5, 900.0] {
            let mut state = LayoutState::new(width, height);
            state.panel_visible = true;
            state.auxiliary_visible = true;
            for side in [Side::Left, Side::Right] {
                state.sidebar_side = side;
                for pos in [
                    PanelPosition::Bottom,
                    PanelPosition::Top,
                    PanelPosition::Left,
                    PanelPosition::Right,
                ] {
                    state.panel_position = pos;
                    for align in [
                        PanelAlignment::Center,
                        PanelAlignment::Left,
                        PanelAlignment::Right,
                        PanelAlignment::Justify,
                    ] {
                        state.panel_alignment = align;
                        let l = state.layout(width, height);
                        let rs = [
                            l.title,
                            l.status,
                            l.activity,
                            l.sidebar,
                            l.auxiliary,
                            l.panel,
                            l.editor,
                        ];
                        for (i, a) in rs.iter().copied().enumerate() {
                            for val in [a.x, a.y, a.width, a.height] {
                                assert!(val.is_finite() && val >= -0.02);
                            }
                            assert!(a.right() <= width + 0.02 && a.bottom() <= height + 0.02);
                            for b in rs[i + 1..].iter().copied() {
                                assert!(!overlaps(a, b), "{a:?} {b:?}");
                            }
                        }
                        assert!(!overlaps(l.tabs, l.breadcrumbs));
                        assert!(!overlaps(l.breadcrumbs, l.content));
                        assert!(!overlaps(l.tabs, l.content));
                    }
                }
            }
        }
    }
}
#[test]
fn title_and_tab_variants_use_the_source_constants() {
    let mut s = LayoutState::new(1200.0, 900.0);
    s.command_center = false;
    s.activity_compact = true;
    for (style, h) in [
        (TabStyle::Classic, 35.0),
        (TabStyle::ClassicCompact, 22.0),
        (TabStyle::Modern, 32.0),
        (TabStyle::ModernCompact, 28.0),
        (TabStyle::Connected, 29.0),
        (TabStyle::ConnectedCompact, 25.0),
    ] {
        s.tabs_style = style;
        let l = s.layout(1200.0, 900.0);
        assert_eq!(l.tabs.height, h);
        assert_eq!(l.title.height, 30.0);
        assert_eq!(l.activity.width, 36.0);
    }
    s.toggle(Part::Breadcrumbs);
    assert_eq!(s.layout(1200.0, 900.0).breadcrumbs.height, 0.0);
}
