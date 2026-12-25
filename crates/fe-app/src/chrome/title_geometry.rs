//! Adapted from RSCode (rokartur/rscode),
//! dafea1fcdf7d9282d90fbd74d361bcbfd6827402,
//! native/crates/app/src/workbench.rs:1582-1595,1643-1664,1690-1706,
//! 1727-1738,1853-1872,1885-1903. Apache-2.0; preserve the upstream
//! LICENSE/NOTICE at docs/parity/rscode-reference/. Changes: GPUI's flex
//! allocation translated into bounded egui rectangles, retaining Fe Code's
//! own five right actions and native traffic-light reserve. No GPUI dependency.
use eframe::egui::{pos2, vec2, Rect};

pub(super) const COMMAND_HEIGHT: f32 = 24.;
pub(super) const COMMAND_RADIUS: f32 = 6.;
const COMMAND_MIN: f32 = 24.;
const ACTION_SIZE: f32 = 22.;
const ACTION_GAP: f32 = 4.;
const NAV_END: f32 = 10.;
const CLUSTER_END: f32 = 6.;
const CENTER_MARGIN: f32 = 10.;
const RIGHT_END: f32 = 12.;
const NAV_WIDTH: f32 = 2. * ACTION_SIZE + ACTION_GAP + NAV_END;
const RIGHT_ACTIONS: usize = 5;

#[derive(Clone, Debug)]
pub(super) struct TitleGeometry {
    pub(super) bar: Rect,
    pub(super) search: Option<Rect>,
    pub(super) navigation: [Option<Rect>; 2],
    pub(super) actions: [Option<Rect>; RIGHT_ACTIONS],
    pub(super) drag: [Option<Rect>; 2],
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
fn span(bar: Rect, left: f32, right: f32) -> Option<Rect> {
    (right > left).then(|| Rect::from_min_max(pos2(left, bar.top()), pos2(right, bar.bottom())))
}

impl TitleGeometry {
    pub(super) fn new(bar: Rect, native_traffic_lights: bool) -> Self {
        // Fe already uses a 78px traffic-light reserve on macOS. Elsewhere
        // retain a 4px leading margin; OS titlebar layout itself is unchanged.
        let reserve = if native_traffic_lights { 78. } else { 4. };
        let leading = (bar.left() + reserve).min(bar.right());
        let action_y = bar.center().y - ACTION_SIZE / 2. + 1.;
        let search_y = bar.center().y - COMMAND_HEIGHT / 2. + 1.;
        let mut actions = [None; RIGHT_ACTIONS];
        let mut first_action = bar.right();

        // GPUI right toolbar: 22px actions, 4px gaps, 12px terminal margin.
        // At Fe's supported 480px minimum all five remain visible. For an
        // externally squeezed width below that minimum, keep only whole
        // slots and reserve a usable command hit. Never manufacture overlap.
        for (index, slot) in actions.iter_mut().enumerate().rev() {
            let from_right = RIGHT_ACTIONS - 1 - index;
            let x = bar.right()
                - RIGHT_END
                - ACTION_SIZE
                - from_right as f32 * (ACTION_SIZE + ACTION_GAP);
            if x >= leading + COMMAND_MIN + 2. * CENTER_MARGIN {
                *slot = Some(rect(x, action_y, ACTION_SIZE, ACTION_SIZE));
                first_action = x;
            }
        }
        let left = leading + CENTER_MARGIN;
        let right = first_action - CENTER_MARGIN;
        let available = (right - left).max(0.);
        let mut navigation = [None; 2];
        let mut search = None;
        let mut drag = [None; 2];

        if available > CLUSTER_END {
            // The source does not hide navigation at an arbitrary viewport
            // breakpoint. The nested toolbar keeps the buttons when the
            // minimum command hit fits, and shrinks the command itself.
            let with_nav = available >= NAV_WIDTH + COMMAND_MIN + CLUSTER_END;
            let prefix = if with_nav { NAV_WIDTH } else { 0. };
            let minimum = (prefix + COMMAND_MIN + CLUSTER_END).min(available);
            let desired = (bar.width() * 0.38).min(600.) + 2. + prefix + CLUSTER_END;
            // Equal growing side areas center the entire cluster (including
            // navigation), not the inner command pill alone. When one side
            // cannot shrink further, clamp within the remaining aperture.
            let symmetric = (2. * (bar.center().x - left).min(right - bar.center().x)).max(0.);
            let capacity = if symmetric >= minimum { symmetric } else { available };
            let width = desired.max(minimum).min(capacity);
            let start = (bar.center().x - width / 2.).clamp(left, (right - width).max(left));
            let end = start + width;
            if with_nav {
                navigation[0] = Some(rect(start, action_y, ACTION_SIZE, ACTION_SIZE));
                navigation[1] = Some(rect(
                    start + ACTION_SIZE + ACTION_GAP,
                    action_y,
                    ACTION_SIZE,
                    ACTION_SIZE,
                ));
            }
            search = Some(rect(
                start + prefix,
                search_y,
                width - prefix - CLUSTER_END,
                COMMAND_HEIGHT,
            ));
            drag[0] = span(bar, leading, start);
            drag[1] = span(bar, end, first_action);
        } else {
            drag[0] = span(bar, leading, first_action);
        }
        Self { bar, search, navigation, actions, drag }
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{App, Action, Overlay, PanelMode};
    use eframe::egui::{self,Pos2};

    const WIDTHS: [f32; 4] = [480., 640., 1080., 1800.];

    fn intersection(a: Rect, b: Rect) -> bool {
        let r = a.intersect(b);
        r.width() > 0. && r.height() > 0.
    }
    fn assert_slots(g: &TitleGeometry, mac: bool, full: bool) {
        let hits: Vec<_> = g.navigation.into_iter().chain([g.search]).chain(g.actions)
            .flatten().collect();
        let reserve = if mac { 78. } else { 4. };
        for (i, hit) in hits.iter().enumerate() {
            assert!(hit.left() >= g.bar.left() + reserve);
            assert!(g.bar.contains_rect(*hit), "{hit:?} not within {:?}", g.bar);
            assert!(hit.is_positive());
            assert!(hits[i+1..].iter().all(|other| !intersection(*hit, *other)));
            assert!(g.drag.iter().flatten().all(|drag| !intersection(*hit, *drag)));
        }
        if full {
            assert_eq!(hits.len(), 8);
            let nav0 = g.navigation[0].unwrap();
            let nav1 = g.navigation[1].unwrap();
            let search = g.search.unwrap();
            let actions = g.actions.map(Option::unwrap);
            assert_eq!(search.height(), COMMAND_HEIGHT);
            assert_eq!(nav0.size(), vec2(ACTION_SIZE,ACTION_SIZE));
            assert_eq!(nav1.left() - nav0.right(), ACTION_GAP);
            assert_eq!(search.left() - nav1.right(), NAV_END);
            let cluster_center = (nav0.left() + search.right() + CLUSTER_END) / 2.;
            assert!((cluster_center - g.bar.center().x).abs() < 0.1);
            assert_eq!(g.bar.right() - actions[4].right(), RIGHT_END);
            assert!(actions.windows(2).all(|pair| (pair[1].left() - pair[0].right() - ACTION_GAP).abs() < 0.01));
        }
    }

    #[test]
    fn rs_code_derived_title_sizing_preserves_all_actions_at_supported_widths() {
        for mac in [false,true] {
            for width in WIDTHS {
                let g=TitleGeometry::new(rect(3.,5.,width,35.),mac);
                assert_slots(&g,mac,true);
                let search=g.search.unwrap();
                let expected=(width*0.38).min(600.)+2.;
                if width>480. {
                    assert!((search.width()-expected).abs()<0.01);
                } else {
                    assert!(search.width()>100. && search.width()<expected);
                }
                assert!((search.top()-(g.bar.top()+6.5)).abs()<0.01);
            }
            // Robust behavior even if a compositor violates our requested
            // minimum window size; no negative rectangles or hidden overlap.
            for width in [1.,20.,80.,120.,200.,320.] {
                assert_slots(&TitleGeometry::new(rect(0.,0.,width,35.),mac),mac,false);
            }
        }
    }

    const TEST_GEOMETRY: &str = "fe.title.actual_geometry";
    fn draw(app:&mut App,c:&egui::Context,width:f32,events:Vec<egui::Event>)->egui::FullOutput {
        c.run(egui::RawInput{
            screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(width,710.))),
            events,..Default::default()
        },|ctx|app.draw(ctx))
    }
    fn actual_geometry(c:&egui::Context)->TitleGeometry {
        c.data(|d| d.get_temp(egui::Id::new(TEST_GEOMETRY))).expect("actual title frame")
    }
    fn click(app:&mut App,c:&egui::Context,width:f32,pos:Pos2){
        let _=draw(app,c,width,vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true,false]{
            let _=draw(app,c,width,vec![egui::Event::PointerButton{
                pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE
            }]);
        }
    }
    fn has_search_paint(shape:&egui::Shape,search:Rect)->bool {
        match shape {
            egui::Shape::Vec(shapes)=>shapes.iter().any(|shape|has_search_paint(shape,search)),
            egui::Shape::Rect(shape)=>shape.rect==search && (shape.rounding.nw-COMMAND_RADIUS).abs()<0.01 && shape.stroke.width==1.,
            _=>false,
        }
    }
    #[test]
    fn actual_workbench_frames_paint_and_route_title_hits_at_four_widths() {
        for width in WIDTHS {
            let c=egui::Context::default();
            let mut app=App::new(&c,None);
            app.act(Action::New);
            let _=draw(&mut app,&c,width,vec![]);
            app.act(Action::New);
            let _=draw(&mut app,&c,width,vec![]);
            let output=draw(&mut app,&c,width,vec![]);
            let g=actual_geometry(&c);
            assert_slots(&g,cfg!(target_os="macos"),true);
            assert!(output.shapes.iter().any(|s|has_search_paint(&s.shape,g.search.unwrap())));
            assert_eq!(app.tabs.len(),2);
            assert_eq!(app.current,Some(1));
            assert!(app.can_navigate_title(-1));
            click(&mut app,&c,width,g.navigation[0].unwrap().center());
            assert_eq!(app.current,Some(0),"Back at width {width}");
            let _=draw(&mut app,&c,width,vec![]);
            assert!(app.can_navigate_title(1));
            click(&mut app,&c,width,g.navigation[1].unwrap().center());
            assert_eq!(app.current,Some(1),"Forward at width {width}");
            click(&mut app,&c,width,g.search.unwrap().center());
            assert!(app.palette==Some(Overlay::Files),"Quick Open at width {width}");
            app.palette=None;
            let _=draw(&mut app,&c,width,vec![]);
            let sidebar=app.side;
            click(&mut app,&c,width,g.actions[2].unwrap().center());
            assert_ne!(app.side,sidebar,"primary sidebar control at width {width}");
            // Avoid any shell launch: Action::Panel only shows/hides the
            // panel. Existing tests separately cover explicit terminals.
            app.panel_mode=PanelMode::Problems;
            let panel=app.panel;
            click(&mut app,&c,width,g.actions[3].unwrap().center());
            assert_ne!(app.panel,panel,"panel control at width {width}");
            let secondary=app.title_state.secondary;
            click(&mut app,&c,width,g.actions[4].unwrap().center());
            assert_ne!(app.title_state.secondary,secondary,"secondary control at width {width}");
            click(&mut app,&c,width,g.actions[0].unwrap().center());
            assert!(app.agent.open && app.title_state.secondary,"Chat remains reachable at width {width}");
            click(&mut app,&c,width,g.actions[1].unwrap().center());
            assert!(app.title_state.customize,"layout control at width {width}");
            assert!(app.tabs.iter().all(|t|!t.model.doc.is_dirty()));
        }
    }
}
