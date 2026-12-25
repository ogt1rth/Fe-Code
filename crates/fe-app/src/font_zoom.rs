//! Per-window editor font zoom, not egui content zoom or a persisted font setting.
//! Code OSS mouseHandler.ts, mouseEvent.ts, editorZoom.ts and fontInfo.ts.
use eframe::egui::{self, Event, MouseWheelUnit};
use fe_settings::Settings;

#[derive(Clone, Copy, Default)]
struct Zoom {
    level: f32,
    // Continuous gestures latch modifiers at the beginning; late modifiers never
    // convert inertial scrolling to zoom, and early release doesn't resume scrolling.
    previous: Option<f64>,
    started_at: f32,
    sum: f32,
    latched: bool,
}
fn id() -> egui::Id { egui::Id::new("fe.editor.font.zoom") }
fn permitted(m: egui::Modifiers, mac: bool) -> bool {
    !m.shift && !m.alt && if mac { m.mac_cmd || m.ctrl } else { m.ctrl && !m.mac_cmd }
}
impl Zoom {
    fn set(&mut self, level: f32) {
        if level.is_finite() { self.level = level.clamp(-5.,20.); }
    }
    fn wheel(&mut self, time: f64, unit: MouseWheelUnit, y: f32, mods: bool) -> bool {
        if !y.is_finite() || y == 0. { return false; }
        if unit != MouseWheelUnit::Point {
            self.previous = None;
            if mods { self.set(self.level + y.signum()); }
            return mods;
        }
        if self.previous.is_none_or(|p| time < p || time-p > 0.050_000_1) {
            self.started_at = self.level;
            self.latched = mods;
            self.sum = 0.;
        }
        self.previous = Some(time);
        // DOM pixel scroll is 40 points per normalized wheel unit;
        // Monaco accumulates one zoom level for five such wheel units.
        self.sum += y / 40.;
        if self.latched { self.set(self.started_at + self.sum / 5.); }
        self.latched
    }
}

pub(crate) fn observe(ui: &egui::Ui, rect: egui::Rect, enabled: bool) {
    if !enabled || !ui.is_enabled() || !ui.rect_contains_pointer(rect) { return; }
    let c = ui.ctx();
    if !ui.input(|i| i.events.iter().any(|e| matches!(e, Event::MouseWheel{..}|Event::Zoom(_)))) { return; }
    let mut state = c.data(|d| d.get_temp::<Zoom>(id()).unwrap_or_default());
    let old = state.level;
    ui.input_mut(|i| {
        let time = i.time;
        let pinch_allowed = !i.modifiers.shift && !i.modifiers.alt;
        let mut consumed_motion = false;
        i.events.retain(|e| match *e {
            Event::MouseWheel{unit,delta,modifiers} => {
                let allowed = permitted(modifiers, cfg!(target_os="macos"));
                let take = state.wheel(time,unit,delta.y,allowed);
                consumed_motion |= take && !allowed;
                !take
            }
            Event::Zoom(scale) if pinch_allowed && scale.is_finite() && scale>0. => {
                state.set(((1.+state.level*0.1)*scale-1.)*10.);
                false
            }
            _=>true
        });
        if consumed_motion {
            i.raw_scroll_delta.y=0.;
            i.smooth_scroll_delta.y=0.;
        }
    });
    c.data_mut(|d| d.insert_temp(id(),state));
    if old != state.level { c.request_repaint(); }
}
/// +1/-1 are editor.action.fontZoomIn/Out; zero resets to the configured
/// font metrics. No session/workspace setting or global egui zoom is changed.
pub(crate) fn step(c: &egui::Context, direction: i8) {
    c.data_mut(|data| {
        let mut state = data.get_temp::<Zoom>(id()).unwrap_or_default();
        state.set(if direction == 0 { 0. } else { state.level + f32::from(direction.signum()) });
        state.previous = None;
        data.insert_temp(id(), state);
    });
    c.request_repaint();
}

pub(crate) fn metrics(c: &egui::Context, settings: &Settings) -> (f32,f32) {
    let level = c.data(|d| d.get_temp::<Zoom>(id()).map_or(0.,|z| z.level));
    let scale = 1.0 + level * 0.1;
    let ppp = c.pixels_per_point();
    let height = (settings.computed_line_height()*scale*ppp).round().max(1.)/ppp;
    (settings.font_size*scale,height)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qualified_physical_wheel_is_one_step_per_event_clamped_not_a_ui_scale() {
        let mut z=Zoom::default();
        for _ in 0..25 { assert!(z.wheel(0.,MouseWheelUnit::Line,3.,true)); }
        assert_eq!(z.level,20.);
        for _ in 0..40 { assert!(z.wheel(1.,MouseWheelUnit::Page,-400.,true)); }
        assert_eq!(z.level,-5.);
        assert!(!z.wheel(1.,MouseWheelUnit::Line,0.,true));
        assert!(!z.wheel(1.,MouseWheelUnit::Line,1.,false));
        assert!(!z.wheel(1.,MouseWheelUnit::Line,f32::NAN,true));
    }
    #[test]
    fn continuous_gesture_latches_its_initial_modifiers_and_accumulates_until_quiet() {
        let mut z=Zoom::default();
        assert!(!z.wheel(0.,MouseWheelUnit::Point,20.,false));
        assert!(!z.wheel(0.049,MouseWheelUnit::Point,150.,true));
        assert_eq!(z.level,0.);
        assert!(z.wheel(0.101,MouseWheelUnit::Point,40.,true));
        assert!(z.wheel(0.151,MouseWheelUnit::Point,160.,false));
        assert!((z.level-1.).abs()<0.00001);
        assert!(!z.wheel(0.202,MouseWheelUnit::Point,60.,false));
        assert_eq!(z.level,1.);
    }
    #[test]
    fn platform_modifiers_exclude_shift_and_alt() {
        let m=egui::Modifiers::MAC_CMD;
        assert!(permitted(m,true)); assert!(!permitted(m,false));
        assert!(permitted(egui::Modifiers::CTRL,true)); assert!(permitted(egui::Modifiers::CTRL,false));
        assert!(!permitted(egui::Modifiers::CTRL|egui::Modifiers::SHIFT,true));
        assert!(!permitted(egui::Modifiers::CTRL|egui::Modifiers::ALT,false));
    }
}
