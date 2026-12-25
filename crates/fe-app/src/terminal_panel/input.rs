//! Native terminal input and viewport selection. Source behavior references:
//! Code-OSS terminalClipboard/clipboard contribution, terminalActions SelectAll,
//! terminalContrib/sendSequence shell editing bindings; xterm CSI modifier
//! protocol in fe-terminal. No shell commands are synthesized from clipboard.
use eframe::egui::{self, Event, Key, Modifiers, Pos2, Rect, Vec2};
use fe_terminal::{CellBoundary, KeyModifiers, PasteReview, SpecialKey, TerminalId, TerminalKey, TerminalModel, TextSelection, Viewport};

pub(super) struct PendingPaste {
    pub id: TerminalId,
    pub review: PasteReview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Platform { Mac, Linux, Windows }
impl Platform {
    fn native() -> Self {
        if cfg!(target_os = "macos") { Self::Mac }
        else if cfg!(target_os = "windows") { Self::Windows }
        else { Self::Linux }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Input {
    Key(TerminalKey),
    Text(String),
    Paste(String),
    Scroll(isize),
    Copy { clear: bool },
    SelectAll,
    RequestNew,
    RequestSplit,
    RequestToggle,
    Ignore,
}

fn copy_action(platform: Platform, m: Modifiers, selected: bool, running: bool) -> Input {
    // egui-winit converts command-C to Event::Copy and consumes the
    // actual press before it reaches an app. On non-Mac control aliases
    // command, so recover the terminal interrupt, not an editor copy.
    match platform {
        Platform::Mac => Input::Copy { clear: false },
        Platform::Linux if m.ctrl && !m.shift && running => Input::Key(TerminalKey::Control('c')),
        Platform::Windows if m.ctrl && !m.shift && running && !selected => Input::Key(TerminalKey::Control('c')),
        Platform::Windows if m.ctrl && !m.shift && selected => Input::Copy { clear: true },
        _ => Input::Copy { clear: false },
    }
}

#[cfg(test)]
pub(super) fn keyboard(key: Key, m: Modifiers) -> Option<Input> {
    keyboard_for(key, m, Platform::native(), false, true)
}

// Focused-terminal workbench bindings from terminalActions.ts. These key
// presses are workbench intents, never encoded as shell input.
fn panel_shortcut(key: Key, m: Modifiers, platform: Platform) -> Option<Input> {
    if m.alt { return None; }
    let control = if platform == Platform::Mac { m.ctrl && !m.mac_cmd } else { (m.ctrl || m.command) && !m.mac_cmd };
    if platform == Platform::Mac && m.mac_cmd && !m.ctrl && !m.shift && key == Key::Backslash {
        return Some(Input::RequestSplit);
    }
    if control && !m.shift && key==Key::Backtick {return Some(Input::RequestToggle);}
    if control && m.shift {
        return match key {
            Key::Num5 => Some(Input::RequestSplit),
            Key::Backtick => Some(Input::RequestNew),
            _ => None,
        };
    }
    None
}
fn keyboard_for(key: Key, m: Modifiers, platform: Platform, selected: bool, running: bool) -> Option<Input> {
    use TerminalKey as T;
    if let Some(action) = panel_shortcut(key,m,platform) { return Some(action); }
    if key == Key::C && platform == Platform::Mac && m.ctrl && !m.mac_cmd && !m.alt {
        return Some(Input::Key(T::Control('c')));
    }
    if key == Key::Copy || (key == Key::C && (m.mac_cmd || m.ctrl) && !m.alt) {
        return Some(copy_action(platform, m, selected, running));
    }
    if key == Key::A && platform == Platform::Mac && m.mac_cmd && !m.alt && !m.ctrl {
        return Some(Input::SelectAll);
    }
    if key == Key::X && m.ctrl && !m.alt && !m.shift && running {
        return Some(Input::Key(T::Control('x')));
    }
    if let Some(key) = shell_editing_key(key, m, platform == Platform::Mac) {
        return Some(Input::Key(key));
    }
    if m.mac_cmd || (m.command && !m.ctrl) {
        return None;
    }
    if m.shift && !m.ctrl && !m.alt && matches!(key, Key::PageUp | Key::PageDown) {
        return Some(Input::Scroll(if key == Key::PageUp { 1 } else { -1 }));
    }
    let plain = match key {
        Key::Enter => Some((SpecialKey::Enter, T::Enter)),
        Key::Tab => Some((SpecialKey::Tab, T::Tab)),
        Key::Backspace => Some((SpecialKey::Backspace, T::Backspace)),
        Key::Escape => Some((SpecialKey::Escape, T::Escape)),
        Key::ArrowUp => Some((SpecialKey::Up, T::Up)),
        Key::ArrowDown => Some((SpecialKey::Down, T::Down)),
        Key::ArrowLeft => Some((SpecialKey::Left, T::Left)),
        Key::ArrowRight => Some((SpecialKey::Right, T::Right)),
        Key::Home => Some((SpecialKey::Home, T::Home)),
        Key::End => Some((SpecialKey::End, T::End)),
        Key::Insert => Some((SpecialKey::Insert, T::Insert)),
        Key::Delete => Some((SpecialKey::Delete, T::Delete)),
        Key::PageUp => Some((SpecialKey::PageUp, T::PageUp)),
        Key::PageDown => Some((SpecialKey::PageDown, T::PageDown)),
        Key::F1 => Some((SpecialKey::F(1), T::F(1))),
        Key::F2 => Some((SpecialKey::F(2), T::F(2))),
        Key::F3 => Some((SpecialKey::F(3), T::F(3))),
        Key::F4 => Some((SpecialKey::F(4), T::F(4))),
        Key::F5 => Some((SpecialKey::F(5), T::F(5))),
        Key::F6 => Some((SpecialKey::F(6), T::F(6))),
        Key::F7 => Some((SpecialKey::F(7), T::F(7))),
        Key::F8 => Some((SpecialKey::F(8), T::F(8))),
        Key::F9 => Some((SpecialKey::F(9), T::F(9))),
        Key::F10 => Some((SpecialKey::F(10), T::F(10))),
        Key::F11 => Some((SpecialKey::F(11), T::F(11))),
        Key::F12 => Some((SpecialKey::F(12), T::F(12))),
        _ => None,
    };
    if let Some((special, original)) = plain {
        if !m.ctrl && !m.alt && !m.shift { return Some(Input::Key(original)); }
        // Shift+Enter/Backspace/Escape are still explicit physical keys;
        // they do not imply a clipboard or multi-line submission.
        if m.shift && !m.ctrl && !m.alt && matches!(special, SpecialKey::Enter | SpecialKey::Backspace | SpecialKey::Escape) {
            return Some(Input::Key(original));
        }
        return Some(Input::Key(T::Modified(special, KeyModifiers { shift: m.shift, ctrl: m.ctrl, alt: m.alt })));
    }
    if m.ctrl && !m.alt {
        let letter = control_character(key, m.shift)?;
        return Some(Input::Key(T::Control(letter)));
    }
    // macOptionIsMeta defaults false; genuine composed text arrives from
    // the native keyboard. Other platforms use Alt as an ESC prefix.
    if m.alt && !m.ctrl && platform != Platform::Mac {
        return printable_key(key, m.shift).map(|c| Input::Key(T::Alt(c)));
    }
    None
}

fn control_character(key: Key, shift: bool) -> Option<char> {
    match key {
        Key::Space => Some(' '),
        Key::OpenBracket => Some('['),
        Key::CloseBracket => Some(']'),
        Key::Backslash | Key::Pipe => Some('\\'),
        Key::Minus if shift => Some('_'),
        Key::Slash if shift => Some('?'),
        Key::Questionmark => Some('?'),
        Key::Num2 => Some('2'),
        Key::Num3 => Some('3'),
        Key::Num4 => Some('4'),
        Key::Num5 => Some('5'),
        Key::Num6 => Some('6'),
        Key::Num7 => Some('7'),
        Key::Num8 => Some('8'),
        _ => {
            let mut chars = key.name().chars();
            let c = chars.next()?;
            (chars.next().is_none() && c.is_ascii_alphabetic()).then_some(c)
        }
    }
}
fn printable_key(key: Key, shift: bool) -> Option<char> {
    let mut chars = key.name().chars();
    let c = chars.next()?;
    if chars.next().is_some() { return (key == Key::Space).then_some(' '); }
    if c.is_ascii_alphabetic() { return Some(if shift { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() }); }
    if c.is_ascii_graphic() { Some(c) } else { None }
}

// Existing source-derived interactive-shell editing rules, outside generic
// CSI modifier encoding. Preserve OS-specific shell shortcuts first.
pub(super) fn shell_editing_key(key: Key, m: Modifiers, mac: bool) -> Option<TerminalKey> {
    use TerminalKey as T;
    if m.shift { return None; }
    let alt = m.alt && !m.ctrl && !m.mac_cmd;
    let ctrl = m.ctrl && !m.alt && !m.mac_cmd;
    let cmd = mac && m.mac_cmd && !m.ctrl && !m.alt;
    let delete_word = if mac { alt } else { ctrl };
    match key {
        Key::ArrowUp if alt => Some(T::CtrlUp),
        Key::ArrowDown if alt => Some(T::CtrlDown),
        Key::ArrowLeft if alt && mac => Some(T::Alt('b')),
        Key::ArrowRight if alt && mac => Some(T::Alt('f')),
        Key::ArrowLeft if alt => Some(T::CtrlLeft),
        Key::ArrowRight if alt => Some(T::CtrlRight),
        Key::Backspace if delete_word => Some(T::Control('w')),
        Key::Delete if delete_word => Some(T::Alt('d')),
        Key::Backspace if cmd => Some(T::Control('u')),
        Key::ArrowLeft if cmd => Some(T::Control('a')),
        Key::ArrowRight if cmd => Some(T::Control('e')),
        _ => None,
    }
}

fn collect_for(events: &mut Vec<Event>, m: Modifiers, platform: Platform, selected: bool, running: bool) -> Vec<Input> {
    let source = std::mem::take(events);
    let mut actions = Vec::new();
    let mut iter = source.into_iter().peekable();
    while let Some(event) = iter.next() {
        match event {
            Event::Copy => actions.push(copy_action(platform, m, selected, running)),
            Event::Cut => actions.push(if platform != Platform::Mac && m.ctrl && !m.shift && running {
                Input::Key(TerminalKey::Control('x'))
            } else { Input::Ignore }),
            Event::Paste(text) => {
                // On Linux Ctrl+V is a shell quoted-insert; egui turns it
                // into clipboard Paste before exposing the key. If the
                // current frame still carries the plain Control modifier,
                // preserve shell behavior. Dedicated paste/Shift+Ctrl+V
                // and other explicit platform paste events use the clipboard.
                actions.push(if platform == Platform::Linux && m.ctrl && !m.shift {
                    Input::Key(TerminalKey::Control('v'))
                } else { Input::Paste(text) });
            }
            Event::Text(text) => {
                // Some platform bridges report the committed string just
                // before the explicit IME commit. Keep exactly one copy.
                if !matches!(iter.peek(), Some(Event::Ime(egui::ImeEvent::Commit(other))) if other == &text) {
                    actions.push(Input::Text(text));
                }
            }
            Event::Ime(egui::ImeEvent::Commit(text)) => {
                if matches!(iter.peek(), Some(Event::Text(other)) if other == &text) { iter.next(); }
                actions.push(Input::Text(text));
            }
            Event::Ime(_) => {} // Marked text is not a shell byte.
            Event::Key { key, physical_key, pressed: true, modifiers, repeat, .. } => {
                let shortcut = panel_shortcut(key,modifiers,platform)
                    .or_else(|| physical_key.and_then(|physical|panel_shortcut(physical,modifiers,platform)));
                if let Some(action) = shortcut {
                    actions.push(if repeat { Input::Ignore } else { action });
                    // Ignore a companion resolved printable on keyboards
                    // that report the shifted symbol alongside the shortcut.
                    if matches!(iter.peek(), Some(Event::Text(_))) { iter.next(); }
                    continue;
                }
                let action = keyboard_for(key, modifiers, platform, selected, running);
                if matches!(action, Some(Input::Key(TerminalKey::Alt(_))))
                    && platform != Platform::Mac && modifiers.alt
                    && !matches!(key, Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Delete)
                {
                    // Prefer the native resolved character when the Alt key
                    // has a companion Text event, not two inserted copies.
                    if let Some(Event::Text(_)) = iter.peek() {
                        if let Some(Event::Text(text)) = iter.next() {
                            let mut chars = text.chars();
                            if let (Some(ch), None) = (chars.next(), chars.next()) {
                                actions.push(Input::Key(TerminalKey::Alt(ch)));
                            } else {
                                actions.push(Input::Text(text));
                            }
                            continue;
                        }
                    }
                }
                if let Some(action) = action { actions.push(action); }
                else { events.push(event); }
            }
            _ => events.push(event),
        }
    }
    actions
}
pub(super) fn collect(events: &mut Vec<Event>, m: Modifiers, selected: bool, running: bool) -> Vec<Input> {
    collect_for(events, m, Platform::native(), selected, running)
}

#[derive(Clone)]
struct Bound {
    id: u64,
    generation: u64,
    offset: usize,
    alternate: bool,
    selection: TextSelection,
    text: String,
}
#[derive(Clone,Copy)]
struct AllBuffer {
    id:u64,
    alternate:bool,
    rows:u16,
    cols:u16,
}
#[derive(Default)]
pub(super) struct SelectionState {
    value: Option<Bound>,
    all: Option<AllBuffer>,
    anchor: Option<(u64, u64, CellBoundary)>,
}
impl SelectionState {
    pub fn clear(&mut self) { self.value = None; self.all=None; self.anchor = None; }
    pub fn clear_visible(&mut self) { if self.all.is_none(){self.clear();} }
    pub fn selected(&self) -> bool { self.value.is_some()||self.all.is_some() }
    pub fn text(&self) -> Option<&str> { self.value.as_ref().map(|s| s.text.as_str()).filter(|s| !s.is_empty()) }
    pub fn copy(&mut self, ctx: &egui::Context, clear: bool) {
        if let Some(text) = self.text() { ctx.copy_text(text.to_owned()); }
        if clear { self.clear(); }
    }
    /// An explicit copy after Select All is the only operation which
    /// snapshots the full retained buffer. No viewport/frame history clone.
    pub fn copy_from(&mut self,ctx:&egui::Context,clear:bool,id:u64,view:&Viewport,model:&TerminalModel) {
        self.sync(id,view);
        if let Some(all)=self.all {
            // The live source buffer (normal or alternate) is exact, not
            // a previously selected session's output. Source Select All
            // itself follows new output/scrollback while it stays active.
            let snapshot=model.history_snapshot();
            if all.id==id && all.alternate==snapshot.alternate_screen {
                let text=snapshot.copy_text();
                if !text.is_empty(){ctx.copy_text(text);}
            } else {self.clear();}
            if clear {self.clear();}
        } else {self.copy(ctx,clear);}
    }
    pub fn row_span(&self, row: u16) -> Option<std::ops::Range<u16>> {
        if let Some(all)=self.all {return (row<all.rows).then_some(0..all.cols);}
        self.value.as_ref()?.selection.row_span(row)
    }
    pub fn sync(&mut self, id: u64, view: &Viewport) {
        if let Some(all)=&mut self.all {
            if all.id!=id || all.alternate!=view.alternate_screen { self.clear(); }
            else {all.rows=view.rows;all.cols=view.cols;}
            return;
        }
        if self.anchor.is_some_and(|(old, generation, _)| old != id || generation != view.generation) {
            self.anchor = None;
        }
        let Some(value) = &mut self.value else { return; };
        if value.id != id || value.offset != view.scrollback_offset || value.alternate != view.alternate_screen {
            self.clear();
            return;
        }
        if value.generation != view.generation {
            if value.selection.text(view).as_deref() != Some(&value.text) {
                self.clear();
            } else {
                value.generation = view.generation;
            }
        }
    }
    fn set(&mut self, id: u64, view: &Viewport, selection: Option<TextSelection>) {
        self.all=None;
        self.value = selection.and_then(|selection| {
            let text = selection.text(view)?;
            Some(Bound { id, generation: view.generation, offset: view.scrollback_offset,
                alternate: view.alternate_screen, selection, text })
        });
    }
    pub fn begin(&mut self, id: u64, view: &Viewport, point: CellBoundary) {
        self.clear();
        self.anchor = Some((id, view.generation, point));
    }
    pub fn drag(&mut self, id: u64, view: &Viewport, point: CellBoundary) {
        if let Some((old, generation, start)) = self.anchor {
            if old == id && generation == view.generation {
                self.set(id, view, TextSelection::new(view, start, point));
            }
        }
    }
    pub fn stop_drag(&mut self) { self.anchor = None; }
    pub fn select_word(&mut self, id: u64, view: &Viewport, point: CellBoundary) {
        self.anchor = None;
        self.set(id, view, TextSelection::word(view, point));
    }
    pub fn select_line(&mut self, id: u64, view: &Viewport, row: u16) {
        self.anchor = None;
        self.set(id, view, TextSelection::line(view, row));
    }
    pub fn all_history(&mut self, id: u64, view: &Viewport) {
        self.clear();
        self.all=Some(AllBuffer{id,alternate:view.alternate_screen,rows:view.rows,cols:view.cols});
    }
}

pub(super) fn point(view: &Viewport, rect: Rect, cell: Vec2, pointer: Pos2, boundary: bool) -> CellBoundary {
    let x = (pointer.x - rect.left()) / cell.x.max(1.);
    let y = (pointer.y - rect.top()) / cell.y.max(1.);
    CellBoundary {
        row: (y.floor().max(0.) as u16).min(view.rows.saturating_sub(1)),
        col: ((if boundary { x.round() } else { x.floor() }).max(0.) as u16).min(
            if boundary { view.cols } else { view.cols.saturating_sub(1) },
        ),
    }
}

pub(super) fn handle_pointer(
    ui: &egui::Ui,
    response: &egui::Response,
    id: u64,
    view: &Viewport,
    rect: Rect,
    cell: Vec2,
    selection: &mut SelectionState,
) {
    let (press, down, pos) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.interact_pos()));
    if let Some(pointer) = pos {
        if press && rect.contains(pointer) && response.hovered() {
            selection.begin(id, view, point(view, rect, cell, pointer, true));
            response.request_focus();
        }
        if down || response.drag_stopped() {
            selection.drag(id, view, point(view, rect, cell, pointer, true));
        }
        if response.triple_clicked() {
            selection.select_line(id, view, point(view, rect, cell, pointer, false).row);
        } else if response.double_clicked() {
            selection.select_word(id, view, point(view, rect, cell, pointer, false));
        }
    }
    if !down { selection.stop_drag(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fe_terminal::TerminalModel;
    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers }
    }
    #[test]
    fn real_pointer_drag_and_clipboard_copy_select_visible_unicode_cells() {
        let mut model = TerminalModel::new(fe_terminal::TerminalSize::new(3,12).unwrap());
        model.process("a犬xyz".as_bytes()).unwrap();
        let view = model.viewport();
        let ctx = egui::Context::default();
        let mut state = SelectionState::default();
        let grid = Rect::from_min_size(egui::pos2(20.,20.), Vec2::new(120., 54.));
        let cell = Vec2::new(10.,18.);
        let start = grid.left_top() + Vec2::new(10.,9.);
        let end = grid.left_top() + Vec2::new(40.,9.);
        let draw = |ctx: &egui::Context, state: &mut SelectionState| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let response = ui.interact(grid, egui::Id::new("selection-fixture"), egui::Sense::click_and_drag());
                handle_pointer(ui, &response, 17, &view, grid, cell, state);
                if ui.input(|i| i.events.contains(&Event::Copy)) {
                    state.copy(ctx, false);
                }
            });
        };
        let run = |events, state: &mut SelectionState| ctx.run(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(300., 150.))),
            events,
            ..Default::default()
        }, |ctx| draw(ctx,state));
        let _=run(vec![], &mut state);
        let pointer = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let _=run(vec![Event::PointerMoved(start), pointer(start, true)], &mut state);
        let _=run(vec![Event::PointerMoved(end)], &mut state);
        let _=run(vec![pointer(end,false)], &mut state);
        assert_eq!(state.text(), Some("犬x"));
        assert_eq!(state.row_span(0), Some(1..4));
        let out = run(vec![Event::Copy], &mut state);
        assert_eq!(out.platform_output.copied_text, "犬x");
        // A changed screen or tab must never copy stale selected output.
        model.process(b"\x1b[1;2HZ").unwrap();
        state.sync(17, &model.viewport());
        assert!(!state.selected());
        state.all_history(17, &view);
        state.sync(18, &view);
        assert!(!state.selected());
    }

    #[test]
    fn select_all_tracks_exact_active_buffer_and_copies_history_without_view_mutation() {
        let mut model=TerminalModel::new(fe_terminal::TerminalSize::new(3,6).unwrap());
        model.process("ab犬cdEF\r\nxy\u{A0}z\r\nlast\r\nMORE".as_bytes()).unwrap();
        let mut state=SelectionState::default();
        state.all_history(19,&model.viewport());
        assert_eq!(state.row_span(2),Some(0..6));
        assert!(state.selected());
        model.set_scrollback(1);
        state.sync(19,&model.viewport());
        assert!(state.selected());
        model.process(b"\r\nEND").unwrap();
        let view=model.viewport();
        state.clear_visible();
        let ctx=egui::Context::default();
        let copied=ctx.run(egui::RawInput::default(),|ctx|state.copy_from(ctx,false,19,&view,&model));
        let newline=if cfg!(target_os="windows"){"\r\n"}else{"\n"};
        assert_eq!(copied.platform_output.copied_text,["ab犬cdEF","xy z","last","MORE","END"].join(newline));
        assert_eq!(model.viewport(),view);
        assert!(state.selected());
        // Alternate buffer or selected instance changes invalidate the
        // old Select All before any clipboard action.
        model.process(b"\x1b[?1049hnew").unwrap();
        let view=model.viewport();
        let copied=ctx.run(egui::RawInput::default(),|ctx|state.copy_from(ctx,false,19,&view,&model));
        assert!(copied.platform_output.copied_text.is_empty());
        assert!(!state.selected());
        state.all_history(19,&view);
        state.sync(20,&view);
        assert!(!state.selected());
    }

    #[test]
    fn focused_new_split_and_toggle_bindings_request_workbench_not_shell_bytes() {
        let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
        let cmd = Modifiers { mac_cmd:true,command:true,..Modifiers::NONE };
        for platform in [Platform::Mac,Platform::Linux,Platform::Windows] {
            let mut events=vec![key(Key::Num5,ctrl_shift),Event::Text("%".into()),key(Key::Backtick,ctrl_shift),Event::Text("~".into())];
            assert_eq!(collect_for(&mut events,ctrl_shift,platform,false,true),[Input::RequestSplit,Input::RequestNew]);
            assert!(events.is_empty());
            let mut events=vec![key(Key::Backtick,Modifiers::CTRL),Event::Text("`".into())];
            assert_eq!(collect_for(&mut events,Modifiers::CTRL,platform,false,true),[Input::RequestToggle]);
            assert!(events.is_empty());
            assert_eq!(panel_shortcut(Key::Backtick,Modifiers::CTRL|Modifiers::ALT,platform),None);
            assert_eq!(keyboard_for(Key::Num5,Modifiers::CTRL,platform,false,true),Some(Input::Key(TerminalKey::Control('5'))));
        }
        assert_eq!(keyboard_for(Key::Backslash,cmd,Platform::Mac,false,true),Some(Input::RequestSplit));
        assert_eq!(panel_shortcut(Key::Backtick,cmd,Platform::Mac),None);
        assert_eq!(keyboard_for(Key::Num5,cmd | Modifiers::SHIFT,Platform::Mac,false,true),None);
        let mut events=vec![Event::Key{key:Key::Num5,physical_key:Some(Key::Num5),pressed:true,repeat:true,modifiers:ctrl_shift}];
        assert_eq!(collect_for(&mut events,ctrl_shift,Platform::Mac,false,true),[Input::Ignore]);
        let mut events=vec![Event::Key{key:Key::Backtick,physical_key:Some(Key::Backtick),pressed:true,repeat:true,modifiers:Modifiers::CTRL}];
        assert_eq!(collect_for(&mut events,Modifiers::CTRL,Platform::Mac,false,true),[Input::Ignore]);
    }

    #[test]
    fn egui_clipboard_bridge_interrupts_and_copies_contextually() {
        let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        let shifted = ctrl | Modifiers::SHIFT;
        let mac = Modifiers { mac_cmd: true, command: true, ..Modifiers::NONE };
        for selected in [false, true] {
            let mut events = vec![Event::Copy];
            assert_eq!(collect_for(&mut events, ctrl, Platform::Linux, selected, true), [Input::Key(TerminalKey::Control('c'))]);
            assert!(events.is_empty());
        }
        let mut events = vec![Event::Copy, Event::Paste("abc".into()), Event::Cut];
        assert_eq!(collect_for(&mut events, ctrl, Platform::Windows, true, true),
            [Input::Copy { clear: true }, Input::Paste("abc".into()), Input::Key(TerminalKey::Control('x'))]);
        let mut events = vec![Event::Copy, Event::Paste("abc".into())];
        assert_eq!(collect_for(&mut events, shifted, Platform::Linux, true, true),
            [Input::Copy { clear: false }, Input::Paste("abc".into())]);
        let mut events = vec![Event::Copy];
        assert_eq!(collect_for(&mut events, mac, Platform::Mac, false, true), [Input::Copy { clear: false }]);
        let mut events = vec![Event::Paste("secret".into())];
        assert_eq!(collect_for(&mut events, ctrl, Platform::Linux, false, true), [Input::Key(TerminalKey::Control('v'))]);
    }
    #[test]
    fn raw_modified_keys_and_native_alt_text_never_duplicate_bytes() {
        let alt = Modifiers::ALT;
        let mut events = vec![key(Key::B, alt), Event::Text("b".into()), key(Key::ArrowLeft, Modifiers::SHIFT | Modifiers::CTRL)];
        let actions = collect_for(&mut events, Modifiers::NONE, Platform::Linux, false, true);
        assert_eq!(actions.len(), 2);
        let model = TerminalModel::default();
        let Input::Key(first) = actions[0] else { panic!() };
        let Input::Key(second) = actions[1] else { panic!() };
        assert_eq!(model.key_bytes(first).unwrap(), b"\x1bb");
        assert_eq!(model.key_bytes(second).unwrap(), b"\x1b[1;6D");
        let mut events = vec![key(Key::E, alt), Event::Text("é".into())];
        assert_eq!(collect_for(&mut events, alt, Platform::Mac, false, true), [Input::Text("é".into())]);
        let mut events = vec![Event::Ime(egui::ImeEvent::Commit("日".into())), Event::Text("日".into())];
        assert_eq!(collect_for(&mut events, Modifiers::NONE, Platform::Mac, false, true), [Input::Text("日".into())]);
    }
}
