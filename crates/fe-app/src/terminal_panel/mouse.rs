//! Terminal mouse routing. A child's enabled mouse mode receives only typed
//! events from its exact active/focused pane; Shift+drag keeps normal local
//! terminal selection. Press routing remains fixed until physical release.
use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, Rect, Vec2};
use fe_terminal::{KeyModifiers, MouseAction, MouseButton, MouseEvent, MouseProtocolEncoding, MouseProtocolMode};

const MAX_REPORTS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Owner {
    id: u64,
    rows: u16,
    cols: u16,
    mode: MouseProtocolMode,
    encoding: MouseProtocolEncoding,
}
#[derive(Clone, Copy, Debug)]
struct Capture { button: MouseButton, local: bool }
#[derive(Default)]
pub(super) struct MouseState {
    owner: Option<Owner>,
    capture: Option<Capture>,
    pointer: Option<Pos2>,
    last: Option<(u16,u16)>,
    wheel: Vec2,
}
pub(super) struct MouseFrame {
    pub id: u64,
    pub cols: u16,
    pub rows: u16,
    pub mode: MouseProtocolMode,
    pub encoding: MouseProtocolEncoding,
    pub active: bool,
    /// Actual egui response owns the pointer, not an overlay/sibling pane.
    pub hit: bool,
    pub rect: Rect,
    pub clip: Rect,
    pub cell: Vec2,
    pub pointer: Option<Pos2>,
    pub modifiers: Modifiers,
}
#[derive(Default)]
pub(super) struct MouseBatch {
    pub reports: Vec<MouseEvent>,
    pub suppress_selection: bool,
    pub consume_wheel: bool,
}
fn native_button(button: PointerButton) -> Option<MouseButton> {
    match button {
        PointerButton::Primary => Some(MouseButton::Left),
        PointerButton::Middle => Some(MouseButton::Middle),
        PointerButton::Secondary => Some(MouseButton::Right),
        _ => None,
    }
}
fn modifier_bits(m: Modifiers) -> KeyModifiers {
    KeyModifiers { shift: m.shift, alt: m.alt, ctrl: m.ctrl }
}
impl MouseFrame {
    fn owner(&self) -> Owner {
        Owner { id: self.id, rows:self.rows, cols:self.cols, mode:self.mode, encoding:self.encoding }
    }
    fn at(&self, pos: Pos2, clamp: bool) -> Option<(u16,u16)> {
        if self.rows == 0 || self.cols == 0 || self.cell.x <= 0. || self.cell.y <= 0. || !pos.x.is_finite() || !pos.y.is_finite() { return None; }
        if !clamp && (!self.hit || !self.rect.intersect(self.clip).contains(pos)) { return None; }
        let rel = pos - self.rect.min;
        Some((((rel.y / self.cell.y).floor().max(0.) as u16).min(self.rows - 1),
             ((rel.x / self.cell.x).floor().max(0.) as u16).min(self.cols - 1)))
    }
}
fn report(batch: &mut MouseBatch, cell: (u16,u16), action: MouseAction, modifiers: Modifiers) -> bool {
    // Reserve the final position for the release of a reported press. A
    // flood of motion/wheel frames can never strand a remote held button.
    let max = if matches!(action, MouseAction::Release(_)) { MAX_REPORTS } else { MAX_REPORTS - 1 };
    if batch.reports.len() >= max { return false; }
    batch.reports.push(MouseEvent { row: cell.0, col: cell.1, action, modifiers:modifier_bits(modifiers) });
    true
}
impl MouseState {
    pub fn clear(&mut self) { *self = Self::default(); }
    pub fn collect(&mut self, frame: MouseFrame, events: &[Event]) -> MouseBatch {
        if !frame.active || frame.mode == MouseProtocolMode::None {
            self.clear();
            return MouseBatch::default();
        }
        let owner=frame.owner();
        if self.owner!=Some(owner) {
            self.clear();
            self.owner=Some(owner);
            self.pointer=frame.pointer;
        }
        let mut batch=MouseBatch::default();
        let mut local_wheel = false;
        if self.capture.is_some_and(|c| !c.local && c.button == MouseButton::Left) {
            batch.suppress_selection=true;
        }
        for event in events {
            match *event {
                Event::PointerButton { pos,button,pressed,modifiers } => {
                    self.pointer=Some(pos);
                    let Some(button)=native_button(button) else { continue; };
                    if pressed {
                        let Some(at)=frame.at(pos,false) else { continue; };
                        let local=modifiers.shift;
                        // One drag owner across modifier changes. An extra
                        // button cannot become a stranded remote down state
                        // while another physical button owns the drag.
                        if self.capture.is_some() { continue; }
                        if local { self.capture=Some(Capture{button,local}); }
                        else if report(&mut batch,at,MouseAction::Press(button),modifiers) {
                            self.capture=Some(Capture{button,local});
                            self.last=Some(at);
                            if button == MouseButton::Left { batch.suppress_selection=true; }
                        }
                    } else if self.capture.is_some_and(|c| c.button==button) {
                        let capture=self.capture.take().expect("capture matches");
                        if !capture.local {
                            if let Some(at)=frame.at(pos,true) {
                                report(&mut batch,at,MouseAction::Release(button),modifiers);
                                self.last=Some(at);
                            }
                            if button == MouseButton::Left { batch.suppress_selection=true; }
                        }
                    }
                }
                Event::PointerMoved(pos) => {
                    self.pointer=Some(pos);
                    let remote_capture=self.capture.is_some_and(|c| !c.local);
                    if self.capture.is_some_and(|c| c.local) || (!remote_capture && frame.modifiers.shift) {
                        continue;
                    }
                    let Some(at)=frame.at(pos,remote_capture) else { self.last=None; continue; };
                    let held=self.capture.map(|c| c.button);
                    let motion=frame.mode==MouseProtocolMode::AnyMotion
                        || (frame.mode==MouseProtocolMode::ButtonMotion && held.is_some());
                    if motion && self.last!=Some(at) {
                        report(&mut batch,at,MouseAction::Move(held),frame.modifiers);
                        self.last=Some(at);
                    }
                }
                Event::MouseWheel { unit,delta,modifiers } => {
                    if modifiers.shift || self.capture.is_some_and(|c| c.local) {
                        local_wheel = true;
                        continue;
                    }
                    let Some(at)=self.pointer.or(frame.pointer).and_then(|p|frame.at(p,false)) else { continue; };
                    // X10 only supports actual button presses; do not eat
                    // local scroll in that mode.
                    if frame.mode==MouseProtocolMode::Press { continue; }
                    batch.consume_wheel=true;
                    let delta = match unit {
                        egui::MouseWheelUnit::Point => Vec2::new(delta.x/frame.cell.x,delta.y/frame.cell.y),
                        egui::MouseWheelUnit::Line | egui::MouseWheelUnit::Page => delta,
                    };
                    if delta.x.is_finite() && delta.y.is_finite() {
                        self.wheel=(self.wheel+delta).clamp(Vec2::splat(-8.),Vec2::splat(8.));
                    }
                    for (value,positive,negative) in [(&mut self.wheel.y,MouseAction::WheelUp,MouseAction::WheelDown),
                        (&mut self.wheel.x,MouseAction::WheelLeft,MouseAction::WheelRight)]
                    {
                        let count=value.trunc() as i8;
                        for _ in 0..count.unsigned_abs() {
                            report(&mut batch,at,if count>0 {positive}else{negative},modifiers);
                        }
                        *value-=f32::from(count);
                    }
                }
                Event::WindowFocused(false) => {
                    self.last=None;
                    self.capture=None;
                    self.pointer=None;
                    self.wheel=Vec2::ZERO;
                }
                Event::PointerGone => {
                    self.last=None;
                    self.pointer=None;
                    self.wheel=Vec2::ZERO;
                }
                _ => {}
            }
        }
        // egui's smooth wheel accumulator can keep emitting deltas after
        // the last raw wheel event. In application reporting mode these
        // must not silently move the locally viewed scrollback later.
        if !local_wheel && frame.mode != MouseProtocolMode::Press && !frame.modifiers.shift
            && !self.capture.is_some_and(|c| c.local) && frame.hit
            && self.pointer.or(frame.pointer).and_then(|p|frame.at(p,false)).is_some()
        {
            batch.consume_wheel = true;
        }
        batch
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(id:u64, mode:MouseProtocolMode, modifiers:Modifiers) -> MouseFrame {
        MouseFrame{id,cols:10,rows:5,mode,encoding:MouseProtocolEncoding::Sgr,active:true,hit:true,
            rect:Rect::from_min_size(egui::pos2(10.,20.),egui::vec2(100.,100.)),
            clip:Rect::EVERYTHING,cell:egui::vec2(10.,20.),pointer:Some(egui::pos2(21.,42.)),modifiers}
    }
    fn press(pos:Pos2, pressed:bool, modifiers:Modifiers) -> Event {
        Event::PointerButton{pos,pressed,modifiers,button:PointerButton::Primary}
    }
    #[test]
    fn shift_capture_stays_local_and_remote_drag_stays_bound_until_release(){
        let mut state=MouseState::default();
        let mode=MouseProtocolMode::ButtonMotion;
        let p=egui::pos2(21.,42.);
        let moved=egui::pos2(35.,64.);
        let local=state.collect(frame(7,mode,Modifiers::SHIFT),&[press(p,true,Modifiers::SHIFT)]);
        assert!(!local.suppress_selection&&local.reports.is_empty());
        let local=state.collect(frame(7,mode,Modifiers::NONE),&[Event::PointerMoved(moved),press(moved,false,Modifiers::NONE)]);
        assert!(!local.suppress_selection&&local.reports.is_empty());
        let remote=state.collect(frame(7,mode,Modifiers::NONE),&[press(p,true,Modifiers::NONE)]);
        assert!(remote.suppress_selection);
        assert_eq!(remote.reports[0],MouseEvent{row:1,col:1,action:MouseAction::Press(MouseButton::Left),modifiers:KeyModifiers::default()});
        let remote=state.collect(frame(7,mode,Modifiers::SHIFT),&[Event::PointerMoved(moved),Event::PointerMoved(moved),press(moved,false,Modifiers::SHIFT)]);
        assert!(remote.suppress_selection);
        assert_eq!(remote.reports.len(),2);
        assert_eq!(remote.reports[0].action,MouseAction::Move(Some(MouseButton::Left)));
        assert_eq!(remote.reports[1].action,MouseAction::Release(MouseButton::Left));
        assert_eq!((remote.reports[1].row,remote.reports[1].col),(2,2));
        // Stale pane release may never route to the newly selected ID.
        let _=state.collect(frame(7,mode,Modifiers::NONE),&[press(p,true,Modifiers::NONE)]);
        let switched=state.collect(frame(8,mode,Modifiers::NONE),&[press(p,false,Modifiers::NONE)]);
        assert!(switched.reports.is_empty());
    }
    #[test]
    fn hover_button_modes_and_precise_wheel_deltas_are_bounded(){
        let mut state=MouseState::default();
        let mode=MouseProtocolMode::AnyMotion;
        let p=egui::pos2(21.,42.);
        let moved=egui::pos2(35.,64.);
        let report=state.collect(frame(7,mode,Modifiers::NONE),&[Event::PointerMoved(p),Event::PointerMoved(p),Event::PointerMoved(moved)]);
        assert_eq!(report.reports.len(),2);
        assert!(report.reports.iter().all(|r|r.action==MouseAction::Move(None)));
        let wheel=|y|Event::MouseWheel{unit:egui::MouseWheelUnit::Point,delta:egui::vec2(0.,y),modifiers:Modifiers::NONE};
        let report=state.collect(frame(7,mode,Modifiers::NONE),&[wheel(10.)]);
        assert!(report.consume_wheel&&report.reports.is_empty());
        let report=state.collect(frame(7,mode,Modifiers::NONE),&[wheel(10.)]);
        assert_eq!(report.reports[0].action,MouseAction::WheelUp);
        let report=state.collect(frame(7,mode,Modifiers::NONE),&[wheel(-10000.)]);
        assert_eq!(report.reports.len(),8);
        assert!(report.reports.iter().all(|r|r.action==MouseAction::WheelDown));
        let mut inactive=frame(7,mode,Modifiers::NONE);inactive.active=false;
        let report=state.collect(inactive,&[press(p,true,Modifiers::NONE),wheel(200.)]);
        assert!(!report.consume_wheel&&!report.suppress_selection&&report.reports.is_empty());
    }
    #[test]
    fn overlays_refuse_new_capture_and_flood_cannot_strand_remote_button() {
        let mut state=MouseState::default();
        let mode=MouseProtocolMode::AnyMotion;
        let p=egui::pos2(21.,42.);
        let mut covered=frame(7,mode,Modifiers::NONE);
        covered.hit=false;
        let blocked=state.collect(covered,&[press(p,true,Modifiers::NONE)]);
        assert!(blocked.reports.is_empty()&&!blocked.suppress_selection);
        let mut events=vec![press(p,true,Modifiers::NONE)];
        for _ in 0..100 {
            events.push(Event::MouseWheel{unit:egui::MouseWheelUnit::Line,delta:egui::vec2(0.,8.),modifiers:Modifiers::NONE});
        }
        events.push(press(p,false,Modifiers::NONE));
        let batch=state.collect(frame(7,mode,Modifiers::NONE),&events);
        assert_eq!(batch.reports.len(),MAX_REPORTS);
        assert_eq!(batch.reports.first().unwrap().action,MouseAction::Press(MouseButton::Left));
        assert_eq!(batch.reports.last().unwrap().action,MouseAction::Release(MouseButton::Left));
    }
}

/// An end-to-end native pane fixture, through actual egui pointer frames
/// and a fixed task child in a disposable directory. No user shell/config.
#[cfg(all(test,unix))]
mod pty_fixture {
    use super::*;
    use std::{fs, io::{IsTerminal,Write}, sync::{Arc,atomic::AtomicBool}, time::{Duration,Instant}};

    #[test]
    fn fixed_mouse_child() {
        let cwd=std::env::current_dir().unwrap();
        if !std::io::stdin().is_terminal()
            || std::env::var_os("HOME").as_deref()!=Some(cwd.as_os_str())
            || fs::read(cwd.join(".fe-terminal-mouse-fixture")).ok().as_deref()!=Some(b"fixed mouse fixture")
        { return; }
        print!("\x1b[?1002h\x1b[?1006h\r\nMOUSE_READY\r\n");
        std::io::stdout().flush().unwrap();
        let mut line=String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        fs::write(cwd.join("mouse-received"),line.trim_end_matches(['\r','\n']).as_bytes()).unwrap();
    }

    #[test]
    fn actual_focused_terminal_pane_reports_mouse_to_fixed_pty_and_shift_stays_local() {
        let _scenario = crate::terminal_panel::pty_fixture_guard();
        use fe_terminal::{LaunchConsent,TaskCatalog,TerminalSize};
        let tmp=tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join(".vscode")).unwrap();
        fs::write(tmp.path().join(".fe-terminal-mouse-fixture"),b"fixed mouse fixture").unwrap();
        let exe=std::env::current_exe().unwrap().to_str().unwrap().replace('\\',"\\\\").replace('"',"\\\"");
        let config=format!(r#"{{"version":"2.0.0","tasks":[{{"label":"fixed mouse input","type":"process","command":"{exe}","args":["--exact","terminal_panel::mouse::pty_fixture::fixed_mouse_child","--nocapture"]}}]}}"#);
        fs::write(tmp.path().join(".vscode/tasks.json"),config).unwrap();
        let root=Arc::new(fe_workspace::Workspace::open(tmp.path()).unwrap());
        let catalog=Arc::new(TaskCatalog::load(root.clone()).unwrap());
        let plan=catalog.review(0).unwrap();
        let started=plan.start(TerminalSize::default(),LaunchConsent::Confirmed,&AtomicBool::new(false)).unwrap();
        let mut panel=super::super::TerminalPanel::default();
        panel.sync_task_scope(Some(&root));
        let id=panel.tabs.adopt_task(started).unwrap();
        let deadline=Instant::now()+Duration::from_secs(15);
        while panel.tabs.active().unwrap().session().model().mouse_mode()!=MouseProtocolMode::ButtonMotion {
            panel.tabs.poll();
            assert!(Instant::now()<deadline,"fixed mouse fixture did not enter reporting mode");
            std::thread::sleep(Duration::from_millis(10));
        }
        panel.focus_requested=true;
        let ctx=egui::Context::default();
        crate::workbench_icons::install(&ctx,egui::FontDefinitions::default());
        let screen=Rect::from_min_size(Pos2::ZERO,egui::vec2(800.,300.));
        let run=|panel:&mut super::super::TerminalPanel,events,modifiers| ctx.run(egui::RawInput{
            screen_rect:Some(screen),events,modifiers,..Default::default()
        },|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|panel.show(ui,Some(root.root()),true,|_|panic!("mouse fixture must never launch another process")));
        });
        let _=run(&mut panel,vec![],Modifiers::NONE);
        let painted=run(&mut panel,vec![],Modifiers::NONE);
        assert!(ctx.memory(|m|m.has_focus(super::super::input_id(id))));
        let palette=crate::chrome::paint_palette(&ctx);
        let grid=painted.shapes.iter().filter_map(|shape|match &shape.shape {
            egui::Shape::Rect(r) if r.fill==palette.terminal_bg && r.rect.width()>400. && r.rect.width()<700. && r.rect.height()>100. => Some(r.rect),
            _=>None,
        }).max_by(|a,b|a.area().total_cmp(&b.area())).expect("actual native terminal grid paint");
        let size=panel.tabs.active().unwrap().session().model().size();
        let cell=egui::vec2(grid.width()/f32::from(size.cols()),grid.height()/f32::from(size.rows()));
        let at=|col:f32,row:f32|grid.min+egui::vec2((col+0.5)*cell.x,(row+0.5)*cell.y);
        let p=at(2.,1.);let moved=at(7.,3.);
        let button=|pos,pressed,modifiers|Event::PointerButton{pos,button:PointerButton::Primary,pressed,modifiers};
        // Shift keeps regular selection and cannot send any mouse bytes.
        let _=run(&mut panel,vec![Event::PointerMoved(p),button(p,true,Modifiers::SHIFT)],Modifiers::SHIFT);
        let _=run(&mut panel,vec![Event::PointerMoved(moved)],Modifiers::NONE);
        let _=run(&mut panel,vec![button(moved,false,Modifiers::NONE)],Modifiers::NONE);
        assert!(panel.selection.selected());
        // Real child receives the next focused non-Shift drag and wheel.
        let _=run(&mut panel,vec![Event::PointerMoved(p),button(p,true,Modifiers::NONE)],Modifiers::NONE);
        let _=run(&mut panel,vec![Event::PointerMoved(moved)],Modifiers::NONE);
        let _=run(&mut panel,vec![button(moved,false,Modifiers::NONE)],Modifiers::NONE);
        let _=run(&mut panel,vec![Event::MouseWheel{unit:egui::MouseWheelUnit::Line,delta:egui::vec2(0.,1.),modifiers:Modifiers::NONE}],Modifiers::NONE);
        assert!(!panel.selection.selected());
        assert!(!root.root().join("mouse-received").exists());
        // Only this fixture's explicit Enter ends its canonical reader; no
        // mouse report or wheel event is itself a submission.
        let enter=Event::Key{key:egui::Key::Enter,physical_key:Some(egui::Key::Enter),pressed:true,repeat:false,modifiers:Modifiers::NONE};
        let _=run(&mut panel,vec![enter],Modifiers::NONE);
        let deadline=Instant::now()+Duration::from_secs(10);
        while !panel.tabs.active().unwrap().session().status().is_finished(){
            panel.tabs.poll();
            assert!(Instant::now()<deadline,"terminal mouse PTY fixture timed out");
            std::thread::sleep(Duration::from_millis(8));
        }
        assert_eq!(fs::read(root.root().join("mouse-received")).unwrap(),b"\x1b[<0;3;2M\x1b[<32;8;4M\x1b[<0;8;4m\x1b[<64;8;4M");
    }
}
