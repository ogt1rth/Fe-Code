//! Actual grouped editor presentation, routed through the same native
//! Code-OSS-derived tab strip and canonical editor surface as single mode.
//! Each leaf is an independent presentation of a reference, never a Model.
//! Pointer handoff uses an exact current rendered hit; previous-frame rects
//! can suppress ambiguous input but cannot authorize a selection or edit.
//! Code-OSS EditorPart/EditorGroupView intent: src/vs/workbench/browser/parts/
//! editor/editorPart.ts and editorGroupView.ts; upstream MIT notice in
//! docs/parity/CODE-OSS-LICENSE.txt.
use super::*;
use crate::{
    chrome::{TabStripRow, TabStripTarget},
    editor_surface::{
        self, SurfaceContext, SurfaceKey, SurfaceObservation, SurfaceScroll, SurfaceView,
    },
    group_grid::{GroupGrid, GroupPane},
    group_surface::{FrameInput, SurfaceStamp},
    group_workspace::{DocumentStamp, ScrollAnchor, ViewHandle, ViewInput},
};
use fe_editor_groups::{GroupId, TabId};
#[path="group_drag.rs"]
mod drag;

#[derive(Default)]
struct ViewPaint {
    layout: syntax_view::LayoutCache,
    mini: minimap::Minimap,
    column: cursor_columns::StatusCache,
    line: usize,
    col: usize,
    settings: Option<fe_settings::Settings>,
}

/// Scratch-only input/effect references for passive surfaces, not a parked
/// document, history or composition. The active owner uses actual App state.
#[derive(Default)]
struct PassiveEffects {
    edits: edit_commands::EditDriver,
    multi: multicursor::MultiCursorDriver,
    ime: small_ime::SmallIme,
    gutter: Option<(u64, usize)>,
    focus: bool,
    select: Option<(usize, usize)>,
    status: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct VisiblePane {
    group: GroupId,
    pane: egui::Rect,
    body: Option<egui::Rect>,
    tabs: Option<egui::Rect>,
    view: Option<TabId>,
    content: Option<egui::Rect>,
    stamp: Option<DocumentStamp>,
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct ChromeStamp {
    side:bool,
    panel:bool,
    zen:bool,
    find:bool,
    secondary:bool,
    activity:bool,
    status:bool,
    primary_right:bool,
    dock:crate::panel_dock::PanelDock,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct InputTarget {
    group: GroupId,
    view: TabId,
    copy: u64,
    stamp: DocumentStamp,
}

struct HeldInput {
    /// This comes from a prior exact visible editor bounding region, and
    /// only nominates a possible destination. The actual current hit must
    /// confirm group/view/canonical revision before any deferred input.
    target: InputTarget,
    events: Vec<egui::Event>,
}

#[derive(Default)]
pub(crate) struct GroupPresentState {
    caches: BTreeMap<TabId, ViewPaint>,
    preferences: prefs::VisiblePreferences,
    tabs_last: BTreeMap<GroupId, Option<u64>>,
    visible: Vec<VisiblePane>,
    sashes:Vec<egui::Rect>,
    dragging:Option<drag::DragSource>,
    tab_candidate:Option<TabStripTarget>,
    drag_hits:Vec<chrome::DragTabHit>,
    legacy_drag_hits:Vec<chrome::DragTabHit>,
    #[cfg(test)]
    drop_preview:Option<egui::Rect>,
    client: Option<egui::Rect>,
    layer: Option<egui::LayerId>,
    screen: Option<egui::Rect>,
    geometry: Option<fe_editor_groups::Layout>,
    chrome: Option<ChromeStamp>,
    #[cfg(test)]
    rendered_tabs: Vec<(TabStripTarget, egui::Rect, egui::Rect)>,
    #[cfg(test)]
    rendered_splits: BTreeMap<GroupId, egui::Rect>,
    blocked_pass: Option<u64>,
    sash_restore_focus:Option<bool>,
    held: Option<HeldInput>,
    ready: Option<HeldInput>,
    theme: Option<fe_theme::ThemeKey>,
}

fn widget(view: TabId) -> egui::Id {
    SurfaceKey::Group(view.get()).widget_id()
}

fn surface_stamp(s: DocumentStamp) -> SurfaceStamp {
    SurfaceStamp {
        instance: s.instance,
        revision: s.revision,
        epoch: s.change_epoch,
        bytes: s.bytes,
    }
}

fn document_stamp(s: SurfaceStamp) -> DocumentStamp {
    DocumentStamp {
        instance: s.instance,
        revision: s.revision,
        change_epoch: s.epoch,
        bytes: s.bytes,
    }
}

fn scroll_restore(s: ScrollAnchor) -> SurfaceScroll {
    SurfaceScroll {
        first_row: s.first_row,
        within_row: s.within_row,
        horizontal: s.horizontal,
    }
}

fn exact_contains(rect: egui::Rect, p: egui::Pos2) -> bool {
    // Half-open edges guarantee no neighboring group owns the reserved sash.
    p.x >= rect.left() && p.x < rect.right() && p.y >= rect.top() && p.y < rect.bottom()
}

fn primary_press(c: &egui::Context) -> Option<(usize, egui::Pos2)> {
    c.input(|i| {
        i.events.iter().enumerate().find_map(|(at, e)| match e {
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                ..
            } => Some((at, *pos)),
            _ => None,
        })
    })
}

/// Only editor keyboard events, not arbitrary application shortcuts or
/// pointer controls. Native IME events are never replayed after a handoff:
/// they belong to the original native surface. Ordinary text, clipboard and
/// editing/navigation keys after the initiating pointer press may be held
/// in memory for the immediately following frame.
fn editor_event(e: &egui::Event) -> bool {
    match e {
        egui::Event::Text(_)
        | egui::Event::Copy
        | egui::Event::Cut
        | egui::Event::Paste(_)
        | egui::Event::Ime(_) => true,
        egui::Event::Key { key, modifiers, .. } => {
            use egui::Key::*;
            matches!(
                key,
                ArrowUp
                    | ArrowDown
                    | ArrowLeft
                    | ArrowRight
                    | Home
                    | End
                    | PageUp
                    | PageDown
                    | Backspace
                    | Delete
                    | Enter
                    | Tab
            ) || modifiers.command && matches!(key, A | C | V | X | Y | Z)
        }
        _ => false,
    }
}

fn event_bytes(e: &egui::Event) -> usize {
    match e {
        egui::Event::Text(s) | egui::Event::Paste(s) => s.len(),
        _ => 0,
    }
}

fn collect_handoff_events(c: &egui::Context, after: usize, composing: bool) -> Vec<egui::Event> {
    c.input_mut(|i| {
        // A late IME Commit can be accompanied by ordinary Text. None of
        // that batch may be transferred to the new editor surface.
        let composing = composing || i.events.iter().any(|e| matches!(e, egui::Event::Ime(_)));
        let original = std::mem::take(&mut i.events);
        let mut events = Vec::new();
        let mut bytes = 0usize;
        let mut too_large = false;
        for (index, e) in original.into_iter().enumerate() {
            if editor_event(&e) {
                if index > after && !composing {
                    bytes = bytes.saturating_add(event_bytes(&e));
                    if events.len() < 256 && bytes <= model::MAX {
                        events.push(e);
                    } else {
                        too_large = true;
                    }
                }
            } else {
                i.events.push(e);
            }
        }
        if too_large {
            events.clear();
        }
        events
    })
}

impl App {
    pub(crate) fn remember_legacy_tab_hits(&mut self,hits:Vec<chrome::DragTabHit>){
        self.group_present.legacy_drag_hits=hits;
    }
    fn group_chrome_stamp(&self)->ChromeStamp{
        ChromeStamp{side:self.side,panel:self.panel,zen:self.zen,find:self.find.is_open(),
            secondary:self.title_state.secondary,activity:self.title_state.activity,
            status:self.prefs.values.status_bar_visible,
            primary_right:self.prefs.values.side_bar_location==fe_settings::SideBarLocation::Right,
            dock:self.panel_dock}
    }
    pub(crate) fn measured_group_split_sizing(&self,layout:&fe_editor_groups::Layout,group:GroupId,direction:fe_editor_groups::Direction)->fe_editor_groups::SplitSizing{
        match self.prefs.values.split_sizing {
            fe_settings::SplitSizing::Split => fe_editor_groups::SplitSizing::Split,
            fe_settings::SplitSizing::Distribute => fe_editor_groups::SplitSizing::Distribute,
            fe_settings::SplitSizing::Auto => self.group_present.client
                .and_then(|client|GroupGrid::layout(layout,client))
                .map_or(fe_editor_groups::SplitSizing::Distribute,|grid|grid.auto_sizing(layout,group,direction)),
        }
    }
    fn groups_interactive(&self) -> bool {
        self.palette.is_none()
            && self.pending.is_none()
            && self.fs_prompt.is_none()
            && self.pending_session.is_none()
            && !self.snippets.is_open()
            && !self.theme.is_open()
            && !self.multi_root.preview_visible()
            && !self.prefs.settings_open()
            && !self.language.tools_open()
            && !self.key_sheet
            && !self.scm.editor_open()
            && !self.extensions.editor_visible()
            && !self.scm.modal_open()
            && (!self.panel||self.zen||!self.panel_dock.maximized())
    }

    fn current_group_target(&self, group: GroupId, view: TabId) -> Option<InputTarget> {
        let groups = self.groups.as_ref()?;
        let handle = groups.handle(&self.tabs, view).ok()?;
        if handle.group != group || groups.group(group)?.active() != Some(view) {
            return None;
        }
        Some(InputTarget {
            group,
            view,
            copy: handle.document_id,
            stamp: DocumentStamp::capture(&self.tabs[handle.index].model.doc),
        })
    }

    /// Before global command and native IME routing. Old pane rectangles
    /// only identify a potential input-owner change; do not activate on
    /// their basis. Actual current rendering confirms the precise hit.
    pub(crate) fn group_pointer_handoff(&mut self, c: &egui::Context) {
        let pass = c.cumulative_pass_nr();
        self.group_present.blocked_pass = None;
        self.group_present.held = None;
        if self.groups.is_none() || !self.groups_interactive() {
            if self.group_present.dragging.take().is_some(){c.stop_dragging();}
            self.group_present.tab_candidate=None;
            self.group_present.ready = None;
            self.group_present.sash_restore_focus=None;
            if self.groups.is_none() {
                self.group_present
                    .preferences
                    .retain_visible(&Default::default());
            }
            return;
        }
        let press = primary_press(c);
        if self.group_present.dragging.is_some()||self.group_present.tab_candidate.is_some(){
            let (down,released,focused,escape)=c.input(|i|(i.pointer.primary_down(),
                i.pointer.button_released(egui::PointerButton::Primary),i.focused,i.key_pressed(egui::Key::Escape)));
            if escape||!focused||(!down&&!released&&press.is_none()){
                if self.group_present.dragging.take().is_some(){c.stop_dragging();}
                self.group_present.tab_candidate=None;
                if escape{c.input_mut(|i|i.consume_key(egui::Modifiers::NONE,egui::Key::Escape));}
                self.focus_editor=self.groups.as_ref().and_then(|g|g.active_view()).is_some();
            }else{
                let _=collect_handoff_events(c,usize::MAX,true);
                self.group_present.blocked_pass=Some(pass);
                return;
            }
        }
        if let Some(ready) = self.group_present.ready.take() {
            let active = self.groups.as_ref().and_then(|g| g.active_view());
            let valid = press.is_none()
                && active == Some(ready.target.view)
                && self.current_group_target(ready.target.group, ready.target.view)
                    == Some(ready.target)
                && (self.focus_editor || c.memory(|m| m.has_focus(widget(ready.target.view))))
                && c.input(|i| {
                    i.focused
                        && i.viewport().focused.unwrap_or(true)
                        && !i.events.iter().any(|e| {
                            matches!(e, egui::Event::Ime(_))
                                || matches!(e, egui::Event::Key {modifiers, ..}
                                if modifiers.command && !editor_event(e))
                        })
                });
            if valid {
                // Exactly the selected current native editor receives the
                // parked event batch once. Normal command routing follows.
                c.memory_mut(|m| m.request_focus(widget(ready.target.view)));
                c.input_mut(|i| {
                    let current = std::mem::take(&mut i.events);
                    i.events = ready.events;
                    i.events.extend(current);
                });
            } else {
                self.status = "Editor input was not replayed after the view changed".into();
            }
        }
        let Some((event_index, point)) = press else {
            return;
        };
        if !self
            .group_present
            .client
            .is_some_and(|r| exact_contains(r, point))
            || c.layer_id_at(point) != self.group_present.layer
        {
            // A popup or another workbench control owns this point.
            return;
        }
        let Some(groups) = self.groups.as_ref() else {
            return;
        };
        let active = groups.active_view();
        let same_geometry = self.group_present.screen == Some(c.screen_rect())
            && self.group_present.geometry.as_ref() == Some(groups.layout())
            && self.group_present.chrome==Some(self.group_chrome_stamp());
        let sash_hit=same_geometry&&self.group_present.sashes.iter().any(|r|exact_contains(*r,point));
        if same_geometry&&!sash_hit {
            self.group_present.tab_candidate=self.group_present.drag_hits.iter()
                .find(|h|exact_contains(h.rect,point)&&!exact_contains(h.close,point))
                .map(|h|h.target).filter(|t|self.resolve_strip_target(*t).is_some());
        }
        let hit = self
            .group_present
            .visible
            .iter()
            .copied()
            .find(|p| exact_contains(p.pane, point));
        if same_geometry && !sash_hit
            && hit.is_some_and(|p| {
                p.group == groups.active_group()
                    && p.view == active
                    && p.content.is_some_and(|r| exact_contains(r, point))
                    && p.view
                        .and_then(|v| self.current_group_target(p.group, v).map(|t| t.stamp))
                        == p.stamp
            })
        {
            return; // Known same active editing surface: do not alter input.
        }
        let target = hit.filter(|_| same_geometry&&!sash_hit).and_then(|p| {
            let view = p.view?;
            if !p.content.is_some_and(|r| exact_contains(r, point)) {
                return None;
            }
            let target = self.current_group_target(p.group, view)?;
            (p.stamp == Some(target.stamp)).then_some(target)
        });
        let composing = self.small_ime.active()
            || active
                .and_then(|v| groups.view(v))
                .and_then(|v| v.virtual_state())
                .is_some_and(|v| v.ime_active());
        let events = collect_handoff_events(c, event_index, composing);
        self.group_present.blocked_pass = Some(pass);
        if sash_hit {
            self.group_present.sash_restore_focus=Some(self.focus_editor
                || active.is_some_and(|view|c.memory(|m|m.has_focus(widget(view)))));
        }
        self.group_present.held = target
            .filter(|_| !events.is_empty())
            .map(|target| HeldInput { target, events });
        // Prevent the former editor's focus/IME from touching the same frame
        // as an activation or tab strip/resize control.
        self.small_ime.cancel();
        if let Some(view) = active {
            if let Some(v) = self
                .groups
                .as_mut()
                .and_then(|g| g.resolve_mut(&mut self.tabs, view).ok())
                .and_then(|r| r.view.virtual_state_mut())
            {
                v.cancel_ime();
            }
            c.memory_mut(|m| m.surrender_focus(widget(view)));
        }
        self.focus_editor = false;
    }

    fn resolve_strip_target(&self, target: TabStripTarget) -> Option<ViewHandle> {
        let groups = self.groups.as_ref()?;
        let id = groups
            .layout()
            .groups()
            .into_iter()
            .find(|g| g.get() == target.group)?;
        let entry = groups
            .group(id)?
            .tabs()
            .iter()
            .find(|v| v.id.get() == target.view)?;
        let handle = groups.handle(&self.tabs, entry.id).ok()?;
        (handle.group == id && handle.document_id == target.copy_id).then_some(handle)
    }

    fn promote_group_input(&mut self, c: &egui::Context, view: TabId) -> Result<(), String> {
        if self.small_ime.active() {
            return Ok(());
        }
        let incoming = if self.focus_editor || c.memory(|m| m.has_focus(widget(view))) {
            c.input(|i| {
                i.events
                    .iter()
                    .map(event_bytes)
                    .fold(0usize, usize::saturating_add)
            })
        } else {
            0
        };
        if incoming == 0 {
            return Ok(());
        }
        let Some(groups) = self.groups.as_mut() else {
            return Ok(());
        };
        let (token, positions) = {
            let r = groups
                .resolve_mut(&mut self.tabs, view)
                .map_err(|e| e.to_string())?;
            let mut positions = r.view.positions(&r.copy.model.doc);
            if let Some((a, h)) = self.select {
                positions.anchor = a;
                positions.head = h;
            }
            (r.token, positions)
        };
        groups
            .promote_if_needed(&mut self.tabs, token, incoming, positions)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn paint_group_view(
        &mut self,
        ui: &mut egui::Ui,
        c: &egui::Context,
        paint: theme_ui::PaintPalette,
        input: &mut FrameInput,
        handle: ViewHandle,
    ) -> Result<SurfaceObservation, String> {
        let key = SurfaceKey::Group(handle.view.get());
        let owner = input.is_owner(key.widget_id());
        if owner {
            self.promote_group_input(c, handle.view)?;
        }
        let groups = self.groups.as_mut().ok_or("Editor groups missing")?;
        let cache = self.group_present.caches.entry(handle.view).or_default();
        let mut passive = PassiveEffects::default();
        let active_copy = self.current == Some(handle.index);
        let (obs, virtualized) = {
            let r = groups
                .resolve_mut(&mut self.tabs, handle.view)
                .map_err(|e| e.to_string())?;
            if r.handle != handle {
                return Err("Editor view changed before presentation".into());
            }
            let document = &r.copy.model.doc;
            let positions = r.view.positions(document);
            let restore = r.view.take_restore(document);
            // Actual coordinator remapping, never a stale native cursor.
            // Active small widgets only need explicit restoration when queued.
            let current_selection = if r.view.is_virtual() || !owner || restore.is_some() {
                Some((positions.anchor, positions.head))
            } else {
                None
            };
            let virtualized = r.view.is_virtual();
            // Resolve only the exact descriptor owner of this resource.
            // No fallback to another active folder in multi-root mode, or
            // to an ordinary folder for a file outside that approved root.
            let scoped_owner = r.copy.path.as_deref().and_then(|path| {
                if self.multi_root.is_active() {
                    self.multi_root.lexical_owner(path)
                } else {
                    self.root
                        .as_ref()
                        .filter(|scope| prefs::file_owner_matches(scope, path))
                        .cloned()
                }
                .filter(|scope| prefs::file_owner_matches(scope, path))
            });
            let detected = r.copy.path.as_deref().and_then(|path| {
                self.textmate
                    .for_revision(
                        r.copy.id,
                        document.instance_id(),
                        document.change_epoch(),
                        path,
                        self.theme.theme_key(),
                    )
                    .map(|highlight| highlight.language.as_str())
            });
            let settings = if active_copy {
                // Active rendering and keyboard commands use exactly the
                // same active resource settings; sibling views of this
                // same working copy also share those settings.
                self.prefs.values.clone()
            } else {
                self.group_present.preferences.settings(
                    c,
                    r.copy.id,
                    document.instance_id(),
                    scoped_owner.as_ref(),
                    r.copy.path.as_deref(),
                    r.copy.file_identity,
                    detected,
                    self.prefs.invalidation_generation(),
                    self.prefs.user_snapshot(),
                    std::time::Instant::now(),
                )
            };
            let changed_settings = cache.settings.as_ref() != Some(&settings);
            if changed_settings {
                // Native wrap/font/gutter/minimap caches may not reuse an
                // unrelated resource's geometry. Re-anchor small scrolling
                // from its logical coordinator state, not old pixels.
                cache.layout = Default::default();
                cache.mini = Default::default();
                cache.column = Default::default();
                cache.settings = Some(settings.clone());
            }
            let view = SurfaceView {
                key,
                copy_id: r.copy.id,
                path: r.copy.path.as_deref(),
                model: &mut r.copy.model,
                viewport: r.view.virtual_state_mut(),
                expected: surface_stamp(r.token.stamp),
                current_selection,
                scroll_restore: restore
                    .or_else(|| changed_settings.then_some(positions))
                    .map(|v| scroll_restore(v.scroll)),
            };
            let root = scoped_owner.as_ref().map(|w| w.root());
            let (edits, multi, ime, gutter, focus, selection, status, line, col, column) = if owner
            {
                (
                    &mut self.edits,
                    &mut self.multi,
                    &mut self.small_ime,
                    &mut self.gutter_drag,
                    &mut self.focus_editor,
                    &mut self.select,
                    &mut self.status,
                    &mut self.line,
                    &mut self.col,
                    &mut self.status_column,
                )
            } else {
                cache.line = 1;
                cache.col = 1;
                (
                    &mut passive.edits,
                    &mut passive.multi,
                    &mut passive.ime,
                    &mut passive.gutter,
                    &mut passive.focus,
                    &mut passive.select,
                    &mut passive.status,
                    &mut cache.line,
                    &mut cache.col,
                    &mut cache.column,
                )
            };
            let ctx = SurfaceContext {
                root,
                settings: &settings,
                theme: &self.theme,
                layout: &mut cache.layout,
                big_syntax: &mut self.big_syntax,
                textmate: &mut self.textmate,
                mini: &mut cache.mini,
                edits,
                multi,
                small_ime: ime,
                gutter_drag: gutter,
                status_column: column,
                focus_editor: focus,
                select: selection,
                focus_on_pending_selection: !self.find.is_open(),
                wrap_override: if active_copy {
                    self.wrap_override
                } else {
                    None
                },
                status,
                line,
                col,
            };
            let obs = editor_surface::paint_surface(ui, c, paint, input, ctx, view)
                .map_err(|e| format!("Editor presentation refused: {e:?}"))?;
            (obs, virtualized)
        };
        if !owner && obs.before != obs.after {
            return Err("A passive editor unexpectedly changed the canonical document".into());
        }
        let stamp = document_stamp(obs.after);
        if virtualized {
            if obs
                .virtual_response
                .as_ref()
                .is_some_and(|v| v.stale_selection || v.input_claim_denied)
            {
                return Err("Unbound or duplicate virtual editor input owner".into());
            }
            groups
                .record_virtual_after_render(&self.tabs, handle.view, stamp)
                .map_err(|e| e.to_string())?;
        } else {
            groups
                .record_after_render(
                    &self.tabs,
                    handle.view,
                    stamp,
                    ViewInput {
                        anchor: obs.selection.0,
                        head: obs.selection.1,
                        scroll: ScrollAnchor {
                            first_row: obs.first_row,
                            within_row: obs.scroll.within_row,
                            horizontal: obs.scroll_offset.x,
                        },
                    },
                )
                .map_err(|e| e.to_string())?;
        }
        if obs.before != obs.after {
            c.request_repaint();
        }
        #[cfg(test)]
        if owner {
            if let Some(id) = obs.scroll_id {
                self.observed_text_scroll = Some((id, obs.scroll_offset.x));
                self.observed_first_row = obs.painted_first_row;
                self.observed_visual_rows = obs.visual_rows;
            }
        }
        Ok(obs)
    }

    fn bind_group_hit(
        &mut self,
        c: &egui::Context,
        target: InputTarget,
        selection: (usize, usize),
    ) -> Result<(), String> {
        if self.current_group_target(target.group, target.view) != Some(target) {
            return Err("Pointer selection no longer refers to the visible editor revision".into());
        }
        let groups = self.groups.as_mut().ok_or("Editor groups missing")?;
        groups
            .activate_view(&self.tabs, target.view)
            .map_err(|e| e.to_string())?;
        self.sync_group_focus().map_err(|e| e.to_string())?;
        let groups = self.groups.as_mut().ok_or("Editor groups missing")?;
        let positions = {
            let r = groups
                .resolve_mut(&mut self.tabs, target.view)
                .map_err(|e| e.to_string())?;
            if r.token.stamp != target.stamp {
                return Err("Pointer selection became stale".into());
            }
            let doc = &r.copy.model.doc;
            let (a, h) = (
                selection.0.min(doc.len_chars()),
                selection.1.min(doc.len_chars()),
            );
            let mut positions = r.view.positions(doc);
            positions.anchor = a;
            positions.head = h;
            if let Some(v) = r.view.virtual_state_mut() {
                v.select(doc, a, h);
            } else {
                // Bind the actual selected view before global commands next
                // frame; never reuse parked native IME or widget undo state.
                let mut s = egui::text_edit::TextEditState::default();
                s.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(a),
                    egui::text::CCursor::new(h),
                )));
                s.clear_undoer();
                egui::TextEdit::store_state(c, widget(target.view), s);
            }
            positions
        };
        groups
            .record_after_render(&self.tabs, target.view, target.stamp, positions)
            .map_err(|e| e.to_string())?;
        self.select = Some((positions.anchor, positions.head));
        self.focus_editor = true;
        c.memory_mut(|m| m.request_focus(widget(target.view)));
        Ok(())
    }

    /// Layout and paint actual group leaves, one canonical document at a
    /// time. Active view paints first, so later passive views see the latest
    /// revision and coordinator-remapped selection. No second edit owner.
    pub(crate) fn draw_group_workbench(
        &mut self,
        ui: &mut egui::Ui,
        c: &egui::Context,
        paint: theme_ui::PaintPalette,
    ) {
        let Some(groups) = self.groups.as_ref() else {
            return;
        };
        if !groups.validate(&self.tabs) {
            ui.colored_label(
                paint.error,
                "Editor groups are inconsistent; no document input accepted",
            );
            self.group_present.visible.clear();
            self.group_present.sashes.clear();
            self.group_present.client = None;
            self.group_present.held = None;
            return;
        }
        let size = ui.available_size().max(egui::Vec2::ZERO);
        let (client, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let Some(grid) = GroupGrid::layout(groups.layout(), client) else {
            self.status = "Invalid editor group geometry".into();
            self.group_present.client = None;
            self.group_present.visible.clear();
            self.group_present.sashes.clear();
            return;
        };
        let active_group = groups.active_group();
        let active_view = groups.active_view();
        self.group_present.geometry = Some(groups.layout().clone());
        self.group_present.screen = Some(c.screen_rect());
        self.group_present.chrome=Some(self.group_chrome_stamp());
        self.group_present.layer = Some(ui.layer_id());
        #[cfg(test)]
        {
            self.group_present.rendered_tabs.clear();
            self.group_present.rendered_splits.clear();
        }
        let interactive = self.groups_interactive();
        let tab_interaction=self.group_present.dragging.is_some()||self.group_present.tab_candidate.is_some();
        let grid_intent=grid.interact(ui,active_group,interactive&&!tab_interaction);
        let sash_interaction=grid_intent.sash_interaction;
        if sash_interaction&&self.group_present.sash_restore_focus.is_none(){
            self.group_present.sash_restore_focus=Some(self.focus_editor
                || active_view.is_some_and(|view|c.memory(|m|m.has_focus(widget(view)))));
        }
        let blocked=self.group_present.blocked_pass==Some(c.cumulative_pass_nr())||sash_interaction||tab_interaction;
        // All editor surfaces share this one owner decision for the entire
        // pass. Tab clicks, activation and resizing apply after paint.
        let mut input = FrameInput::new(if interactive && !blocked {
            active_view.map(widget)
        } else {
            None
        });
        let theme = self.theme.theme_key();
        if self.group_present.theme != Some(theme) {
            self.group_present.caches.clear();
            self.group_present.theme = Some(theme);
        }
        let mut panes = grid.panes().to_vec();
        // Paint focused copy first, then exact cached group's siblings.
        panes.sort_by_key(|p| p.group != active_group);
        let mut visible = Vec::with_capacity(panes.len());
        let mut drag_hits=Vec::new();
        let mut strip_close = None;
        let mut strip_activate = None;
        let mut strip_split = None;
        let mut special_activated=false;
        let mut special_closed=false;
        let preferred_split=self.preferred_group_direction();
        let mut visible_copies = std::collections::BTreeSet::new();
        let mut pointer_hit = None;
        let mut group_press = None;
        let point = primary_press(c).map(|(_, p)| p);
        for GroupPane { group, rect } in panes {
            let Some(groups) = self.groups.as_ref() else {
                break;
            };
            let Some(core) = groups.group(group) else {
                continue;
            };
            let selected = core.active();
            let rows: Vec<_> = core
                .tabs()
                .iter()
                .filter_map(|t| {
                    let h = groups.handle(&self.tabs, t.id).ok()?;
                    Some(TabStripRow {
                        view: h.view.get(),
                        copy_index: h.index,
                        copy: &self.tabs[h.index],
                        active: selected == Some(h.view),
                    })
                })
                .collect();
            if rows.len() != core.tabs().len() {
                self.status = "Editor tab identity changed; no actions accepted".into();
                continue;
            }
            let handle = selected.and_then(|v| groups.handle(&self.tabs, v).ok());
            let mut pane = VisiblePane {
                group,
                pane: rect,
                body:None,
                tabs:None,
                view: selected,
                content: None,
                stamp: None,
            };
            if !rect.is_positive() {
                visible.push(pane);
                continue;
            }
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("fe-editor-group", group.get()))
                    .max_rect(rect),
            );
            child.set_clip_rect(rect.intersect(ui.clip_rect()));
            child.spacing_mut().item_spacing.y = 0.;
            if !interactive {
                child.disable();
            }
            if !self.zen {
                let special_title=if group==active_group{self.extensions.editor_title().map(str::to_owned)}else{None};
                let special=special_title.as_deref().map(|title|chrome::SpecialTab{title,active:false});
                let last = self.group_present.tabs_last.entry(group).or_default();
                let result=chrome::render_tab_strip_with_special(&mut child,paint,group.get(),rows,last,special,preferred_split);
                if interactive {
                    strip_close = strip_close.or(result.close);
                    strip_activate = strip_activate.or(result.activated);
                    strip_split = strip_split.or(result.split);
                    special_activated|=result.special_activated;
                    special_closed|=result.special_closed;
                    if !sash_interaction&&self.group_present.dragging.is_none(){
                        if let Some(target)=result.pressed {
                            self.group_present.tab_candidate=Some(target);
                        }
                        if let Some(target)=result.drag_started {
                            self.group_present.dragging=self.capture_tab_drag(target);
                            self.group_present.tab_candidate=None;
                            self.focus_editor=false;
                        }
                    }
                }
                pane.tabs=result.tab_client;
                drag_hits.extend(result.drag_hits);
                #[cfg(test)]
                {
                    self.group_present
                        .rendered_tabs
                        .extend(result.rendered_tabs);
                    if let Some(rect) = result.split_rect {
                        self.group_present.rendered_splits.insert(group, rect);
                    }
                    if group == active_group {
                        self.active_tab_visible = result.active_visible;
                    }
                }
            }
            let body = child.available_rect_before_wrap().intersect(rect);
            pane.body=Some(body);
            if body.height() <= 1. || body.width() <= 1. {
                visible.push(pane);
                continue;
            }
            if let Some(handle) = handle {
                match self.paint_group_view(&mut child, c, paint, &mut input, handle) {
                    Ok(obs) => {
                        visible_copies.insert(handle.document_id);
                        pane.content = Some(obs.content_rect.intersect(body));
                        let stamp = document_stamp(obs.after);
                        pane.stamp = Some(stamp);
                        let activation = if group == active_group {
                            blocked
                        } else {
                            grid_intent.activate == Some(group)
                                || obs
                                    .virtual_response
                                    .as_ref()
                                    .is_some_and(|v| v.activation_requested)
                        };
                        if interactive && !sash_interaction && !tab_interaction && self.group_present.dragging.is_none()
                            && activation
                            && point
                                .is_some_and(|p| pane.content.is_some_and(|r| exact_contains(r, p)))
                        {
                            group_press = Some(group);
                            if obs.pointer_stamp == Some((stamp.instance, stamp.change_epoch)) {
                                if let Some(selection) = obs.pointer_selection {
                                    pointer_hit = Some((
                                        InputTarget {
                                            group,
                                            view: handle.view,
                                            copy: handle.document_id,
                                            stamp,
                                        },
                                        selection,
                                    ));
                                }
                            }
                        }
                    }
                    Err(reason) => {
                        child.colored_label(paint.error, &reason);
                        if group == active_group {
                            self.status = reason;
                        }
                    }
                }
            } else {
                child.centered_and_justified(|ui| {
                    ui.label("No editor open");
                });
                if interactive && !sash_interaction && !tab_interaction && self.group_present.dragging.is_none()
                    && grid_intent.activate == Some(group)
                    && point.is_some_and(|p| exact_contains(body, p))
                {
                    group_press = Some(group);
                }
            }
            visible.push(pane);
        }
        self.group_present.client = Some(client);
        self.group_present.visible = visible;
        self.group_present.drag_hits=drag_hits;
        self.group_present.sashes=grid.sash_hit_rects();
        let drag_owned=self.group_present.dragging.is_some();
        grid.paint_sashes(ui,interactive&&!drag_owned,paint.editor_group_border,paint.editor_sash_hover);
        let (pointer,held_button,released,modifiers)=c.input(|i|(i.pointer.interact_pos(),i.pointer.primary_down(),
            i.pointer.button_released(egui::PointerButton::Primary),i.modifiers));
        let preview=if interactive&&drag_owned&&!sash_interaction {
            self.group_present.dragging.zip(pointer.filter(|p|client.contains(*p)&&c.layer_id_at(*p)==Some(ui.layer_id())))
                .and_then(|(source,p)|self.current_tab_drop(source,p,modifiers))
        }else{None};
        #[cfg(test)]
        {self.group_present.drop_preview=preview.map(|p|p.rect);}
        if let Some(preview)=preview{preview.paint(ui,paint);}
        if drag_owned && (released||!held_button){
            let source=self.group_present.dragging.take();
            self.group_present.tab_candidate=None;
            if released{
                if let Some((source,drop))=source.zip(preview){
                    if let Err(error)=self.commit_tab_drop(source,drop.destination,drop.copy){self.status=error;}
                }
            }
            c.stop_dragging();
            self.focus_editor=self.groups.as_ref().and_then(|g|g.active_view()).is_some();
            c.request_repaint();
        }else if !held_button{self.group_present.tab_candidate=None;}
        self.group_present
            .preferences
            .retain_visible(&visible_copies);
        self.group_present.caches.retain(|id, _| {
            self.group_present
                .visible
                .iter()
                .any(|p| p.view == Some(*id))
        });
        self.group_present
            .tabs_last
            .retain(|id, _| self.group_present.visible.iter().any(|p| p.group == *id));
        let held = self.group_present.held.take();
        let mut accepted = None;
        if interactive {
            if !sash_interaction && !drag_owned {
            if special_closed {
                self.extensions.close_editor();self.focus_editor=active_view.is_some();
            } else if special_activated {
                self.extensions.focus_editor();self.focus_editor=false;
            } else if let Some(handle) = strip_close.and_then(|t| self.resolve_strip_target(t)) {
                self.request_group_view_close(handle.view);
            } else if let Some(target) = strip_split {
                // Toolbar split is a specific group/selected view operation,
                // not a global shortcut acting on whichever copy was current.
                let result = self
                    .resolve_strip_target(target)
                    .filter(|handle| {
                        self.groups
                            .as_ref()
                            .and_then(|g| g.group(handle.group))
                            .and_then(|g| g.active())
                            == Some(handle.view)
                    })
                    .ok_or_else(|| "Selected editor for split changed".to_owned())
                    .and_then(|h| {
                        self.groups
                            .as_mut()
                            .ok_or_else(|| "Editor groups missing".into())
                            .and_then(|g| {
                                g.activate_view(&self.tabs, h.view)
                                    .map_err(|e| e.to_string())
                            })
                    })
                    .and_then(|_| self.sync_group_focus().map_err(|e| e.to_string()))
                    .and_then(|_| {
                        self.split_working_view(preferred_split)
                            .map_err(|e| e.to_string())
                    });
                if let Err(e) = result {
                    self.status = e;
                }
            } else if let Some(handle) = strip_activate.and_then(|t| self.resolve_strip_target(t)) {
                let result = self
                    .groups
                    .as_mut()
                    .ok_or_else(|| "Editor groups missing".into())
                    .and_then(|g| {
                        g.activate_view(&self.tabs, handle.view)
                            .map_err(|e| e.to_string())
                    })
                    .and_then(|_| self.sync_group_focus().map_err(|e| e.to_string()));
                if let Err(e) = result {
                    self.status = e;
                }
            } else if let Some((target, selection)) = pointer_hit {
                match self.bind_group_hit(c, target, selection) {
                    Ok(()) => accepted = Some(target),
                    Err(e) => self.status = e,
                }
            } else if let Some(group) = group_press {
                let result = self
                    .groups
                    .as_mut()
                    .ok_or_else(|| "Editor groups missing".into())
                    .and_then(|g| g.activate_group(group).map_err(|e| e.to_string()))
                    .and_then(|_| self.sync_group_focus().map_err(|e| e.to_string()));
                if let Err(e) = result {
                    self.status = e;
                }
            }
            }
            if let Some(groups)=self.groups.as_mut() {
                // A same-frame close, split or other arrangement change
                // can invalidate the measured sibling run. Stable IDs alone
                // aren't permission to apply a stale geometric transaction.
                if self.group_present.geometry.as_ref()==Some(groups.layout()){
                    let result=if let Some(split)=grid_intent.reset{
                        groups.distribute_split_run(split)
                    }else if let Some(changes)=grid_intent.run_resize{
                        groups.resize_splits(&changes)
                    }else if let Some((split,ratio))=grid_intent.resize{
                        groups.resize_split(split,ratio)
                    }else{Ok(())};
                    if let Err(e)=result{self.status=e.to_string();}
                }
            }
        }
        if let Some(batch) = held {
            if accepted == Some(batch.target) && self.groups_interactive() {
                self.group_present.ready = Some(batch);
                c.request_repaint();
            } else {
                self.status =
                    "Editor input was not replayed without an exact current text hit".into();
            }
        }
        if blocked && self.groups_interactive() {
            // Sash/tab area might have blocked an editor without activating
            // it. Restore its normal focus request on a subsequent pass.
            let restore=if sash_interaction{self.group_present.sash_restore_focus.unwrap_or(false)}
                else{self.group_present.dragging.is_none()&&self.group_present.tab_candidate.is_none()};
            self.focus_editor=restore&&self.groups.as_ref().and_then(|g|g.active_view()).is_some();
            c.request_repaint();
        }
        if !sash_interaction||!c.input(|i|i.pointer.primary_down()){self.group_present.sash_restore_focus=None;}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton};
    use fe_editor_groups::Direction;

    fn frame(app: &mut App, ctx: &egui::Context, events: Vec<Event>) {
        frame_modifiers(app,ctx,Modifiers::NONE,events);
    }
    fn frame_modifiers(app:&mut App,ctx:&egui::Context,modifiers:Modifiers,events:Vec<Event>){
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200., 800.),
            )),
            focused: true,
            modifiers,
            events,
            ..Default::default()
        };
        let _ = ctx.run(raw, |c| app.draw(c));
    }

    fn pointer(point: egui::Pos2, pressed: bool) -> Event {
        pointer_modifiers(point,pressed,Modifiers::NONE)
    }
    fn pointer_modifiers(point:egui::Pos2,pressed:bool,modifiers:Modifiers)->Event{
        Event::PointerButton {pos:point,button:PointerButton::Primary,pressed,modifiers}
    }

    fn click(app: &mut App, c: &egui::Context, point: egui::Pos2) {
        frame(app, c, vec![Event::PointerMoved(point)]);
        frame(app, c, vec![pointer(point, true)]);
        frame(app, c, vec![pointer(point, false)]);
    }

    fn visible(app: &App, group: GroupId) -> VisiblePane {
        app.group_present
            .visible
            .iter()
            .copied()
            .find(|p| p.group == group)
            .expect("actual rendered pane")
    }

    fn text_hit(app: &App, group: GroupId) -> egui::Pos2 {
        let r = visible(app, group).content.expect("actual editor content");
        // Right of the first short logical line, still inside its text area,
        // not on the gutter, tab strip, minimap or scrollbar.
        egui::pos2(r.right() - 24., r.top() + 10.)
    }

    fn two_files(c: &egui::Context) -> (tempfile::TempDir, App, GroupId, GroupId) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let a = root.join("a.txt");
        let b = root.join("b.txt");
        std::fs::write(&a, "alpha\nsecond\nthird").unwrap();
        std::fs::write(&b, "beta\nsecond\nthird").unwrap();
        let mut app = App::new(c, Some(root));
        app.open(a);
        app.split_working_view(Direction::Right).unwrap();
        let groups = app.groups.as_ref().unwrap().layout().groups();
        app.open(b);
        for _ in 0..3 {
            frame(&mut app, c, vec![]);
        }
        assert_eq!(app.group_present.visible.len(), 2);
        assert_eq!(app.groups.as_ref().unwrap().active_group(), groups[1]);
        (dir, app, groups[0], groups[1])
    }

    #[test]
    fn actual_pointer_handoff_and_same_frame_text_replay_once_to_target_copy() {
        let c = egui::Context::default();
        let (_dir, mut app, left, right) = two_files(&c);
        let left_view = visible(&app, left).view.unwrap();
        let right_view = visible(&app, right).view.unwrap();
        let p = text_hit(&app, left);
        frame(&mut app, &c, vec![Event::PointerMoved(p)]);
        frame(
            &mut app,
            &c,
            vec![pointer(p, true), Event::Text("X".into())],
        );
        // Old focused document cannot receive the same frame's text.
        assert_eq!(app.tabs[1].model.doc.to_string(), "beta\nsecond\nthird");
        assert_eq!(app.groups.as_ref().unwrap().active_view(), Some(left_view));
        assert_ne!(app.groups.as_ref().unwrap().active_view(), Some(right_view));
        frame(&mut app, &c, vec![pointer(p, false)]);
        frame(&mut app, &c, vec![]);
        assert_eq!(app.tabs[0].model.doc.to_string(), "alphaX\nsecond\nthird");
        assert_eq!(app.tabs[1].model.doc.to_string(), "beta\nsecond\nthird");
        assert!(app.groups.as_ref().unwrap().validate(&app.tabs));
        assert!(app.group_present.ready.is_none());
        app.act(Action::Undo);
        frame(&mut app, &c, vec![]);
        assert_eq!(app.tabs[0].model.doc.to_string(), "alpha\nsecond\nthird");
        assert!(!app.tabs[0].model.doc.is_dirty());
    }

    #[test]
    fn exact_deferred_input_rejects_changed_canonical_revision_before_replay() {
        let c = egui::Context::default();
        let (_dir, mut app, left, _right) = two_files(&c);
        let p = text_hit(&app, left);
        frame(&mut app, &c, vec![Event::PointerMoved(p)]);
        // Use one actual native layout pass so the next pass is under
        // test control, even if the workbench requested a second pass.
        c.begin_pass(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200., 800.),
            )),
            focused: true,
            events: vec![pointer(p, true), Event::Paste("OLD".into())],
            ..Default::default()
        });
        app.draw(&c);
        let _ = c.end_pass();
        // The render test owns synthetic documents only.
        assert_eq!(app.tabs[1].model.doc.to_string(), "beta\nsecond\nthird");
        let target = app
            .group_present
            .ready
            .as_ref()
            .expect("accepted pending text hit")
            .target;
        assert_eq!(target.group, left);
        app.tabs[0].model.doc.replace_bytes(0..5, "new").unwrap();
        app.tabs[0].model.sync_small_mirror();
        let expected = app.tabs[0].model.doc.to_string();
        frame(&mut app, &c, vec![pointer(p, false)]);
        frame(&mut app, &c, vec![]);
        assert_eq!(app.tabs[0].model.doc.to_string(), expected);
        assert_eq!(app.tabs[1].model.doc.to_string(), "beta\nsecond\nthird");
        assert!(app.group_present.ready.is_none());
    }

    #[test]
    fn actual_passive_scroll_and_tab_close_preserve_shared_dirty_copy_until_final_confirmation() {
        let c = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let path = root.join("a.txt");
        let original = "row\n".repeat(1600);
        std::fs::write(&path, &original).unwrap();
        let mut app = App::new(&c, Some(root));
        app.open(path.clone());
        app.split_working_view(Direction::Right).unwrap();
        let ids = app.groups.as_ref().unwrap().layout().groups();
        for _ in 0..3 {
            frame(&mut app, &c, vec![]);
        }
        let left = visible(&app, ids[0]);
        let right = visible(&app, ids[1]);
        let lv = left.view.unwrap();
        let rv = right.view.unwrap();
        let point = left.content.unwrap().center();
        frame(&mut app, &c, vec![Event::PointerMoved(point)]);
        frame(
            &mut app,
            &c,
            vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0., -240.),
                modifiers: Modifiers::NONE,
            }],
        );
        let g = app.groups.as_ref().unwrap();
        let doc = &app.tabs[0].model.doc;
        assert!(g.view(lv).unwrap().positions(doc).scroll.first_row > 0);
        assert_eq!(g.view(rv).unwrap().positions(doc).scroll.first_row, 0);
        assert_eq!(g.active_group(), ids[1]);
        // One actual canonical native edit, both views keep the same Model.
        frame(&mut app, &c, vec![Event::Text("!".into())]);
        assert!(app.tabs[0].model.doc.is_dirty());
        assert_eq!(app.tabs.len(), 1);
        let dirty = app.tabs[0].model.doc.to_string();
        let close_box = |app: &App, group: GroupId| {
            app.group_present
                .rendered_tabs
                .iter()
                .find(|(t, _, _)| t.group == group.get())
                .unwrap()
                .2
                .center()
        };
        let close = close_box(&app, ids[0]);
        click(&mut app, &c, close);
        assert!(app.pending.is_none());
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].model.doc.to_string(), dirty);
        assert_eq!(app.groups.as_ref().unwrap().tab_count(), 1);
        frame(&mut app, &c, vec![]);
        let close = close_box(&app, ids[1]);
        click(&mut app, &c, close);
        assert!(matches!(app.pending, Some(DiscardIntent::GroupView(_))));
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].model.doc.to_string(), dirty);
        assert_eq!(std::fs::read_to_string(path).unwrap(), original);
    }

    #[test]
    fn actual_group_toolbar_split_targets_its_selected_view_not_the_other_focused_copy() {
        let c = egui::Context::default();
        let (_dir, mut app, left, right) = two_files(&c);
        let left_handle = app
            .groups
            .as_ref()
            .unwrap()
            .handle(&app.tabs, visible(&app, left).view.unwrap())
            .unwrap();
        let right_handle = app
            .groups
            .as_ref()
            .unwrap()
            .handle(&app.tabs, visible(&app, right).view.unwrap())
            .unwrap();
        assert_ne!(left_handle.document_id, right_handle.document_id);
        assert_eq!(app.groups.as_ref().unwrap().active_group(), right);
        let split = app.group_present.rendered_splits[&left].center();
        click(&mut app, &c, split);
        frame(&mut app, &c, vec![]);
        let groups = app.groups.as_ref().unwrap();
        assert_eq!(groups.layout().groups().len(), 3);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(
            groups.active(&app.tabs).unwrap().unwrap().document_id,
            left_handle.document_id
        );
        assert_eq!(
            groups
                .handle(&app.tabs, right_handle.view)
                .unwrap()
                .document_id,
            right_handle.document_id
        );
        assert!(groups.validate(&app.tabs));
        assert_eq!(app.tabs[1].model.doc.to_string(), "beta\nsecond\nthird");
    }

    #[test]
    fn actual_three_columns_auto_distribute_adjacent_drag_reset_and_merge_close() {
        let c=egui::Context::default();
        let (_dir,mut app,left,right)=two_files(&c);
        app.split_working_view(Direction::Right).unwrap();
        frame(&mut app,&c,vec![]);
        frame(&mut app,&c,vec![]);
        let ids=app.groups.as_ref().unwrap().layout().groups();
        assert_eq!(ids[..2],[left,right]);
        let widths=|app:&App|ids.iter().map(|&id|visible(app,id).pane.width()).collect::<Vec<_>>();
        let before=widths(&app);
        assert!(before.iter().all(|w|(*w-before[0]).abs()<=2.),"actual equal source siblings {before:?}");
        assert_eq!(visible(&app,left).pane.right(),visible(&app,right).pane.left());
        let selected=app.groups.as_ref().unwrap().active_view().unwrap();
        let original:Vec<_>=app.tabs.iter().map(|t|t.model.doc.to_string()).collect();
        let divider=|app:&App| {
            let a=visible(app,left).pane;let b=visible(app,right).pane;
            egui::pos2((a.right()+b.left())*0.5,a.center().y)
        };
        // The overlay sash overlaps the last 2pt of the *other* editor.
        // A physical press there owns the divider, never that editor's
        // selection or any same-frame keystrokes.
        let p=divider(&app)-egui::vec2(1.,0.);let q=p+egui::vec2(45.,0.);
        assert!(visible(&app,left).pane.contains(p));
        assert!(app.group_present.sashes.iter().any(|r|r.contains(p)));
        frame(&mut app,&c,vec![Event::PointerMoved(p)]);
        frame(&mut app,&c,vec![pointer(p,true),Event::Text("SASH_MUST_NOT_EDIT".into())]);
        assert!(c.dragged_id().is_some(),"real workbench divider capture");
        frame(&mut app,&c,vec![Event::PointerMoved(q)]);
        frame(&mut app,&c,vec![pointer(q,false)]);
        frame(&mut app,&c,vec![]);
        let after=widths(&app);
        assert!(after[0]>before[0]+35. && after[1]<before[1]-35.,"real adjacent drag {before:?}->{after:?}");
        assert!((after[2]-before[2]).abs()<2.,"unrelated third editor must retain its width");
        assert_eq!(app.groups.as_ref().unwrap().active_view(),Some(selected));
        assert_eq!(app.tabs.iter().map(|t|t.model.doc.to_string()).collect::<Vec<_>>(),original);
        let p=divider(&app);
        click(&mut app,&c,p);click(&mut app,&c,p);
        frame(&mut app,&c,vec![]);
        let reset=widths(&app);
        assert!(reset.iter().all(|w|(*w-reset[0]).abs()<=2.),"source whole sibling run double-click reset {reset:?}");
        assert_eq!(app.groups.as_ref().unwrap().active_view(),Some(selected));
        app.collapse_focused_group();
        frame(&mut app,&c,vec![]);
        let remaining=app.groups.as_ref().unwrap().layout().groups();
        assert_eq!(remaining.len(),2);
        assert!((visible(&app,remaining[0]).pane.width()-visible(&app,remaining[1]).pane.width()).abs()<=2.);
        assert_eq!(app.tabs.iter().map(|t|t.model.doc.to_string()).collect::<Vec<_>>(),original);
        assert!(app.groups.as_ref().unwrap().validate(&app.tabs));
    }

    fn tab_drag_point(app:&App,group:GroupId,view:TabId)->egui::Pos2{
        let hit=app.group_present.drag_hits.iter().find(|h|h.target.group==group.get()&&h.target.view==view.get()).expect("actual visible tab body");
        let p=egui::pos2(hit.rect.left()+12.,hit.rect.center().y);
        assert!(hit.rect.contains(p)&&!hit.close.contains(p));p
    }
    fn drag_tab(app:&mut App,ctx:&egui::Context,from:egui::Pos2,to:egui::Pos2){
        drag_tab_modifiers(app,ctx,from,to,Modifiers::NONE);
    }
    #[track_caller]
    fn drag_tab_modifiers(app:&mut App,ctx:&egui::Context,from:egui::Pos2,to:egui::Pos2,modifiers:Modifiers)->egui::Rect{
        let original=app.group_present.drag_hits.iter().find(|hit|exact_contains(hit.rect,from)&&!exact_contains(hit.close,from)).copied();
        frame_modifiers(app,ctx,modifiers,vec![Event::PointerMoved(from)]);
        let hover_layer=ctx.layer_id_at(from);
        let hover_hit=app.group_present.drag_hits.iter().find(|hit|exact_contains(hit.rect,from)&&!exact_contains(hit.close,from)).copied();
        frame_modifiers(app,ctx,modifiers,vec![pointer_modifiers(from,true,modifiers)]);
        let pressed=(app.group_present.tab_candidate,ctx.dragged_id(),app.group_present.blocked_pass);
        frame_modifiers(app,ctx,modifiers,vec![Event::PointerMoved(from+egui::vec2(9.,0.))]);
        assert!(app.group_present.dragging.is_some(),
            "actual native tab drag did not start: from={from:?} to={to:?} modifiers={modifiers:?} original={original:?} hover_hit={hover_hit:?} hover_layer={hover_layer:?} pressed={pressed:?} candidate={:?} egui_dragged={:?} pointer={:?} interactive={} current_hits={:?} status={}",
            app.group_present.tab_candidate,ctx.dragged_id(),
            ctx.input(|input|(input.pointer.press_origin(),input.pointer.interact_pos(),input.pointer.primary_down())),
            app.groups_interactive(),app.group_present.drag_hits,app.status);
        frame_modifiers(app,ctx,modifiers,vec![Event::PointerMoved(to)]);
        let preview=app.group_present.drop_preview.expect("actual editor drop overlay missing");
        frame_modifiers(app,ctx,modifiers,vec![pointer_modifiers(to,false,modifiers)]);
        frame(app,ctx,vec![]);
        assert!(app.group_present.dragging.is_none());
        preview
    }
    fn policy_app(c:&egui::Context,settings:&str)->(tempfile::TempDir,App,std::path::PathBuf){
        let dir=tempfile::tempdir().unwrap();let root=dir.path().canonicalize().unwrap();
        std::fs::create_dir(root.join(".vscode")).unwrap();
        std::fs::write(root.join(".vscode/settings.json"),settings).unwrap();
        let a=root.join("a.txt");let b=root.join("b.txt");
        std::fs::write(&a,"alpha\nsecond\nthird").unwrap();
        std::fs::write(&b,"beta\nsecond\nthird").unwrap();
        let mut app=App::new(c,Some(root));app.open(a);
        frame(&mut app,c,vec![]);frame(&mut app,c,vec![]);
        (dir,app,b)
    }

    #[test]
    fn actual_group_settings_preferred_generic_and_toolbar_split_enforce_measured_sizing(){
        for (value,sizing) in [("split",fe_settings::SplitSizing::Split),("distribute",fe_settings::SplitSizing::Distribute)] {
            let c=egui::Context::default();let settings=format!(r#"{{"workbench.editor.openSideBySideDirection":"down","workbench.editor.splitSizing":"{value}"}}"#);
            let (_dir,mut app,_)=policy_app(&c,&settings);
            assert_eq!(app.prefs.values.open_side_by_side_direction,fe_settings::SideBySideDirection::Down);
            assert_eq!(app.prefs.values.split_sizing,sizing);
            app.act(Action::SplitEditor);frame(&mut app,&c,vec![]);frame(&mut app,&c,vec![]);
            let first=app.groups.as_ref().unwrap().layout().groups();
            assert_eq!(first.len(),2);let top=visible(&app,first[0]).pane;let bottom=visible(&app,first[1]).pane;
            assert!((top.width()-bottom.width()).abs()<0.01&&top.bottom()==bottom.top());
            let original=top.height();
            let button=app.group_present.rendered_splits[&first[1]].center();
            click(&mut app,&c,button);frame(&mut app,&c,vec![]);
            let leaves=app.groups.as_ref().unwrap().layout().groups();assert_eq!(leaves.len(),3);
            let heights=leaves.iter().map(|g|visible(&app,*g).pane.height()).collect::<Vec<_>>();
            if sizing==fe_settings::SplitSizing::Split{
                assert!((heights[0]-original).abs()<2.&&heights[0]>heights[1]*1.8&& (heights[1]-heights[2]).abs()<2.,"forced source-target split: {heights:?}");
            }else{
                assert!(heights.iter().all(|v|(*v-heights[0]).abs()<=2.),"forced whole run distribution: {heights:?}");
            }
            assert_eq!(app.tabs.len(),1);
            assert!(app.groups.as_ref().unwrap().validate(&app.tabs));
        }
    }

    #[test]
    fn actual_group_settings_disable_edge_split_toggle_preferred_axis_copy_and_retain_empty_groups(){
        let c=egui::Context::default();
        let (_dir,mut app,b)=policy_app(&c,r#"{"workbench.editor.openSideBySideDirection":"down","workbench.editor.splitOnDragAndDrop":false,"workbench.editor.closeEmptyGroups":false}"#);
        assert!(!app.prefs.values.split_on_drag_and_drop&&!app.prefs.values.close_empty_groups);
        app.act(Action::SplitEditor);app.open(b);frame(&mut app,&c,vec![]);frame(&mut app,&c,vec![]);
        let leaves=app.groups.as_ref().unwrap().layout().groups();let(top,bottom)=(leaves[0],leaves[1]);
        let view=visible(&app,bottom).view.unwrap();let copy=app.groups.as_ref().unwrap().handle(&app.tabs,view).unwrap().document_id;
        // Despite dropping into an edge, configured false shows a center
        // overlay and moves into the top group rather than creating a split.
        let from=tab_drag_point(&app,bottom,view);let body=visible(&app,top).body.unwrap();
        let preview=drag_tab_modifiers(&mut app,&c,from,body.left_top()+egui::vec2(8.,8.),Modifiers::NONE);
        assert_eq!(preview,body);
        assert_eq!(app.groups.as_ref().unwrap().layout().groups(),[top,bottom]);
        assert_eq!(app.groups.as_ref().unwrap().handle(&app.tabs,view).unwrap().group,top);
        // Close the other top reference. That makes the dragged editor the
        // sole source; closeEmptyGroups=false must not rehome/remove it.
        let other=app.groups.as_ref().unwrap().group(top).unwrap().tabs().iter().find(|r|r.id!=view).unwrap().id;
        let close=app.group_present.rendered_tabs.iter().find(|(t,_,_)|t.view==other.get()).unwrap().2.center();
        click(&mut app,&c,close);frame(&mut app,&c,vec![]);
        assert_eq!(app.groups.as_ref().unwrap().group(top).unwrap().tabs().len(),1);
        // Toggle the false setting with the real platform modifier. The
        // same upper-left corner is Up (preferred Down), not Left.
        let modifier=if cfg!(target_os="macos"){Modifiers::SHIFT}else{Modifiers::ALT};
        let from=tab_drag_point(&app,top,view);let body=visible(&app,bottom).body.unwrap();
        let preview=drag_tab_modifiers(&mut app,&c,from,body.left_top()+egui::vec2(8.,8.),modifier);
        assert_eq!(preview,drag::preview(body,drag::DropRegion::Edge(Direction::Up)));
        let new=app.groups.as_ref().unwrap().active_group();assert_ne!(new,top);
        assert_eq!(app.groups.as_ref().unwrap().layout().groups(),[top,new,bottom]);
        assert!(app.groups.as_ref().unwrap().group(top).unwrap().tabs().is_empty());
        assert_eq!(app.groups.as_ref().unwrap().handle(&app.tabs,view).unwrap().group,new);
        // Platform copy modifier keeps the actual source view while the
        // destination creates a second view of the same dirty document.
        frame(&mut app,&c,vec![Event::Text("dirty".into())]);
        let index=app.tabs.iter().position(|t|t.id==copy).unwrap();assert!(app.tabs[index].model.doc.is_dirty());
        let text=app.tabs[index].model.doc.to_string();
        let copy_mod=if cfg!(target_os="macos"){Modifiers::ALT}else{Modifiers::CTRL};
        let from=tab_drag_point(&app,new,view);let body=visible(&app,bottom).body.unwrap();
        drag_tab_modifiers(&mut app,&c,from,body.center(),copy_mod);
        let dest=app.groups.as_ref().unwrap().active_view().unwrap();assert_ne!(dest,view);
        assert_eq!(app.groups.as_ref().unwrap().handle(&app.tabs,dest).unwrap().document_id,copy);
        assert_eq!(app.groups.as_ref().unwrap().handle(&app.tabs,view).unwrap().group,new);
        assert_eq!(app.tabs[index].model.doc.to_string(),text);assert_eq!(app.tabs.len(),2);
        // Closing the duplicate dirty view is allowed; closing the last
        // clean tab leaves an empty group. Explicit Close Group still closes.
        let close=app.group_present.rendered_tabs.iter().find(|(t,_,_)|t.view==dest.get()).unwrap().2.center();
        click(&mut app,&c,close);frame(&mut app,&c,vec![]);assert!(app.pending.is_none());
        let clean=app.groups.as_ref().unwrap().group(bottom).unwrap().tabs()[0].id;
        let close=app.group_present.rendered_tabs.iter().find(|(t,_,_)|t.view==clean.get()).unwrap().2.center();
        click(&mut app,&c,close);frame(&mut app,&c,vec![]);
        assert!(app.groups.as_ref().unwrap().group(bottom).unwrap().tabs().is_empty());
        assert_eq!(app.groups.as_ref().unwrap().layout().groups().len(),3);
        assert_eq!(app.groups.as_ref().unwrap().active_group(),bottom);
        app.act(Action::CloseGroup);frame(&mut app,&c,vec![]);
        assert_eq!(app.groups.as_ref().unwrap().layout().groups(),[top,new]);
        assert_eq!(app.tabs.len(),1);assert_eq!(app.tabs[0].model.doc.to_string(),text);
        assert!(app.groups.as_ref().unwrap().validate(&app.tabs));
    }

    #[test]
    fn actual_move_next_previous_honor_preferred_down_up_and_empty_group_policy(){
        let c=egui::Context::default();
        let (_dir,mut app,_)=policy_app(&c,r#"{"workbench.editor.openSideBySideDirection":"down","workbench.editor.closeEmptyGroups":false}"#);
        let copy=app.tabs[0].id;
        app.act(Action::MoveToNextGroup);frame(&mut app,&c,vec![]);frame(&mut app,&c,vec![]);
        let groups=app.groups.as_ref().unwrap();let leaves=groups.layout().groups();assert_eq!(leaves.len(),2);
        let(top,bottom)=(leaves[0],leaves[1]);let view=groups.active_view().unwrap();
        assert_eq!(groups.active_group(),bottom);assert!(groups.group(top).unwrap().tabs().is_empty());
        assert_eq!(visible(&app,top).pane.bottom(),visible(&app,bottom).pane.top());
        app.act(Action::MoveToPreviousGroup);frame(&mut app,&c,vec![]);
        assert_eq!(app.groups.as_ref().unwrap().active_group(),top);
        app.act(Action::MoveToPreviousGroup);frame(&mut app,&c,vec![]);
        let groups=app.groups.as_ref().unwrap();let leaves=groups.layout().groups();assert_eq!(leaves.len(),3);
        assert_eq!(groups.active_group(),leaves[0]);assert_eq!(&leaves[1..],&[top,bottom]);
        assert_eq!(groups.active_view(),Some(view));assert_eq!(groups.active(&app.tabs).unwrap().unwrap().document_id,copy);
        assert_eq!(visible(&app,leaves[0]).pane.bottom(),visible(&app,top).pane.top());
        assert!(groups.group(top).unwrap().tabs().is_empty()&&groups.group(bottom).unwrap().tabs().is_empty());
        assert_eq!(app.tabs.len(),1);assert!(groups.validate(&app.tabs));
    }

    #[test]
    fn actual_tab_drag_center_edge_rehome_reorder_and_close_preserve_dirty_copy() {
        let c=egui::Context::default();let (_dir,mut app,left,right)=two_files(&c);
        let view=visible(&app,right).view.unwrap();
        let copy=app.groups.as_ref().unwrap().handle(&app.tabs,view).unwrap().document_id;
        frame(&mut app,&c,vec![Event::Text("dirty".into())]);
        let index=app.tabs.iter().position(|t|t.id==copy).unwrap();
        assert!(app.tabs[index].model.doc.is_dirty());
        let text=app.tabs[index].model.doc.to_string();
        // Move a real tab from right into the center of left. Both source
        // and destination panes remain because source has another editor.
        let from=tab_drag_point(&app,right,view);let to=visible(&app,left).body.unwrap().center();
        drag_tab(&mut app,&c,from,to);
        assert_eq!(app.groups.as_ref().unwrap().handle(&app.tabs,view).unwrap().group,left);
        assert_eq!(app.groups.as_ref().unwrap().active_group(),left);
        assert_eq!(app.tabs.len(),2);
        // Drop that same view near the right edge of the right editor,
        // making a real third pane while keeping the original view ID.
        let from=tab_drag_point(&app,left,view);let body=visible(&app,right).body.unwrap();
        drag_tab(&mut app,&c,from,egui::pos2(body.right()-8.,body.center().y));
        let moved=app.groups.as_ref().unwrap().active_group();
        assert_eq!(app.groups.as_ref().unwrap().layout().groups(),[left,right,moved]);
        assert_eq!(app.groups.as_ref().unwrap().handle(&app.tabs,view).unwrap().group,moved);
        // Sole-tab edge move uses source moveGroup optimization and keeps
        // both actual group and view identity; no empty group leaks.
        let from=tab_drag_point(&app,moved,view);let body=visible(&app,left).body.unwrap();
        drag_tab(&mut app,&c,from,egui::pos2(body.left()+8.,body.center().y));
        assert_eq!(app.groups.as_ref().unwrap().layout().groups(),[moved,left,right]);
        assert_eq!(app.groups.as_ref().unwrap().handle(&app.tabs,view).unwrap().group,moved);
        let from=tab_drag_point(&app,moved,view);let to=visible(&app,right).body.unwrap().center();
        drag_tab(&mut app,&c,from,to);
        assert_eq!(app.groups.as_ref().unwrap().layout().groups(),[left,right]);
        assert_eq!(app.groups.as_ref().unwrap().handle(&app.tabs,view).unwrap().group,right);
        let first=app.groups.as_ref().unwrap().group(right).unwrap().tabs()[0].id;
        assert_ne!(first,view);
        let from=tab_drag_point(&app,right,view);let to=tab_drag_point(&app,right,first);
        drag_tab(&mut app,&c,from,to);
        assert_eq!(app.groups.as_ref().unwrap().group(right).unwrap().tabs()[0].id,view);
        assert_eq!(app.groups.as_ref().unwrap().active_view(),Some(view));
        assert_eq!(app.tabs[index].model.doc.to_string(),text);
        assert!(app.tabs[index].model.doc.is_dirty());
        assert!(app.groups.as_ref().unwrap().validate(&app.tabs));
        let close=app.group_present.rendered_tabs.iter().find(|(t,_,_)|t.view==view.get()).unwrap().2.center();
        click(&mut app,&c,close);
        assert!(matches!(app.pending,Some(DiscardIntent::GroupView(_))));
        assert_eq!(app.tabs[index].model.doc.to_string(),text);
    }

    #[test]
    fn actual_legacy_tab_drag_adopts_exact_working_copy_and_splits_on_edge(){
        let c=egui::Context::default();
        let dir=tempfile::tempdir().unwrap();let root=dir.path().canonicalize().unwrap();
        let a=root.join("a.txt");let b=root.join("b.txt");
        std::fs::write(&a,"alpha").unwrap();std::fs::write(&b,"beta").unwrap();
        let mut app=App::new(&c,Some(root));app.open(a);app.open(b);
        frame(&mut app,&c,vec![]);frame(&mut app,&c,vec![]);
        assert!(app.groups.is_none());
        let copy=app.tabs[0].id;
        let hit=app.group_present.legacy_drag_hits.iter().find(|h|h.target.copy_id==copy).unwrap();
        let from=egui::pos2(hit.rect.left()+12.,hit.rect.center().y);
        frame(&mut app,&c,vec![Event::PointerMoved(from)]);
        frame(&mut app,&c,vec![pointer(from,true)]);
        frame(&mut app,&c,vec![Event::PointerMoved(from+egui::vec2(9.,0.))]);
        let source=app.group_present.dragging.expect("legacy actual drag must adopt its source");
        assert_eq!(source.handle.document_id,copy);
        let group=source.handle.group;let body=visible(&app,group).body.unwrap();
        let to=egui::pos2(body.right()-8.,body.center().y);
        frame(&mut app,&c,vec![Event::PointerMoved(to)]);
        assert!(app.group_present.drop_preview.is_some());
        frame(&mut app,&c,vec![pointer(to,false)]);
        frame(&mut app,&c,vec![]);
        let groups=app.groups.as_ref().unwrap();
        assert_eq!(groups.layout().groups().len(),2);
        assert_eq!(groups.active_view(),Some(source.handle.view));
        assert_eq!(groups.active(&app.tabs).unwrap().unwrap().document_id,copy);
        assert_eq!(app.tabs.len(),2);
        assert!(groups.validate(&app.tabs));
    }

    #[test]
    fn actual_grouped_render_uses_approved_copy_settings_not_active_root_or_replaced_owner() {
        let c = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let sandbox = dir.path().canonicalize().unwrap();
        let a = sandbox.join("a");
        let b = sandbox.join("b");
        for root in [&a, &b] {
            std::fs::create_dir_all(root.join(".vscode")).unwrap();
        }
        std::fs::write(a.join(".vscode/settings.json"),
            r#"{"workbench.colorTheme":"Light 2026","[rust]":{"editor.tabSize":3,"editor.lineNumbers":"off"}}"#).unwrap();
        std::fs::write(b.join(".vscode/settings.json"),
            r#"{"workbench.colorTheme":"Dark 2026","[rust]":{"editor.tabSize":7,"editor.lineNumbers":"relative"}}"#).unwrap();
        let af = a.join("alpha.rs");
        let bf = b.join("beta.rs");
        std::fs::write(&af, "\talpha\n").unwrap();
        std::fs::write(&bf, "\tbeta\n").unwrap();
        let manifest = sandbox.join("test.code-workspace");
        std::fs::write(&manifest, r#"{"folders":[{"path":"a"},{"path":"b"}]}"#).unwrap();
        let mut app = App::new(&c, None);
        let approved = app.multi_root.approve_fixture(&manifest, &[0, 1]).unwrap();
        app.apply_workspace_event(multiroot_ui::Event::ActiveRoot(approved));
        app.open(af.clone());
        app.split_working_view(Direction::Right).unwrap();
        app.open(bf.clone());
        let groups = app.groups.as_ref().unwrap().layout().groups();
        let left = app
            .groups
            .as_ref()
            .unwrap()
            .group(groups[0])
            .unwrap()
            .active()
            .unwrap();
        let right = app
            .groups
            .as_ref()
            .unwrap()
            .group(groups[1])
            .unwrap()
            .active()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
        loop {
            frame(&mut app, &c, vec![]);
            let ready = app
                .group_present
                .caches
                .get(&left)
                .and_then(|v| v.settings.as_ref())
                .is_some_and(|s| s.tab_size == 3);
            if ready {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "passive copy settings did not resolve"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let a_settings = app.group_present.caches[&left].settings.as_ref().unwrap();
        let b_settings = app.group_present.caches[&right].settings.as_ref().unwrap();
        assert_eq!(
            (a_settings.tab_size, a_settings.line_numbers),
            (3, fe_settings::LineNumbers::Off)
        );
        assert_eq!(
            (b_settings.tab_size, b_settings.line_numbers),
            (7, fe_settings::LineNumbers::Relative)
        );
        assert_eq!(app.prefs.values.tab_size, 7);
        assert_eq!(
            app.theme.selected_builtin(),
            theme_ui::Builtin::from_id("Dark 2026")
        );
        // The actual active editor's tab advance/status column uses its own
        // active keyboard setting; passive preference never changes it.
        app.select = Some((1, 1));
        frame(&mut app, &c, vec![]);
        assert_eq!(app.col, 8);
        // The old approved path is replaced by a new directory with its own
        // settings. An explicit settings refresh must not pick its values.
        std::fs::rename(&a, sandbox.join("held-a")).unwrap();
        std::fs::create_dir_all(a.join(".vscode")).unwrap();
        std::fs::write(
            a.join(".vscode/settings.json"),
            r#"{"editor.tabSize":99,"editor.lineNumbers":"interval"}"#,
        )
        .unwrap();
        std::fs::write(&af, "new file").unwrap();
        app.prefs.invalidate();
        frame(&mut app, &c, vec![]);
        assert_eq!(
            app.group_present.caches[&left]
                .settings
                .as_ref()
                .unwrap()
                .tab_size,
            fe_settings::Settings::default().tab_size
        );
        for _ in 0..8 {
            frame(&mut app, &c, vec![]);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(
            app.group_present.caches[&left]
                .settings
                .as_ref()
                .unwrap()
                .tab_size,
            fe_settings::Settings::default().tab_size
        );
        assert_eq!(
            app.group_present.caches[&right]
                .settings
                .as_ref()
                .unwrap()
                .tab_size,
            7
        );
        assert_eq!(app.prefs.values.tab_size, 7);
        assert_eq!(app.tabs[0].model.doc.to_string(), "\talpha\n");
        assert_eq!(app.tabs[1].model.doc.to_string(), "\tbeta\n");
    }
}
