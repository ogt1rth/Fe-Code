//! Focused editor input over one canonical copy and independent group views.
//! The actual view widget owns composition/selection; no grouped command may
//! fall back to a detached legacy Tab.viewport.
use super::*;
use group_workspace::{DocumentStamp, ViewInput};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VirtualImeOwner {
    Legacy(u64),
    Group(fe_editor_groups::TabId),
    /// A canceled virtual owner cannot hand a delayed IME Commit to a small
    /// editor/new modal. Release this fence on a fresh native Enabled.
    Fenced,
}

fn discard_virtual_ime_events(c: &egui::Context) {
    c.input_mut(|input| {
        let echoes = input
            .events
            .iter()
            .filter_map(|e| match e {
                egui::Event::Ime(egui::ImeEvent::Commit(text)) if !text.is_empty() => {
                    Some(text.as_str())
                }
                _ => None,
            })
            .collect::<std::collections::BTreeSet<_>>();
        let keep = input
            .events
            .iter()
            .map(|e| {
                !(matches!(e, egui::Event::Ime(_))
                    || matches!(e,egui::Event::Text(s) if echoes.contains(s.as_str())))
            })
            .collect::<Vec<_>>();
        let mut keep = keep.into_iter();
        input.events.retain(|_| keep.next().unwrap_or(false));
    });
}

impl App {
    pub(crate) fn checked_focused_copy(&self) -> Result<Option<usize>, String> {
        if let Some(store) = &self.groups {
            let active = store.active(&self.tabs).map_err(|e| e.to_string())?;
            let index = active.map(|h| h.index);
            if index != self.current {
                return Err("Focused group and canonical working copy disagree".into());
            }
            Ok(index)
        } else {
            Ok(self.current.filter(|&i| i < self.tabs.len()))
        }
    }

    fn editor_ime_eligible(&self, c: &egui::Context) -> bool {
        self.palette.is_none()
            && self.pending.is_none()
            && self.fs_prompt.is_none()
            && !self.snippets.is_open()
            && !self.theme.is_open()
            && !self.multi_root.preview_visible()
            && self.pending_session.is_none()
            && self.select.is_none()
            && !self.terminal.focused(c)
            && c.input(|i| i.focused)
            && self
                .focused_editor_widget()
                .is_some_and(|id| c.memory(|m| m.has_focus(id)))
    }

    fn cancel_virtual_owner(&mut self, owner: VirtualImeOwner) {
        match owner {
            VirtualImeOwner::Legacy(copy) => {
                if let Some(state) = self
                    .tabs
                    .iter_mut()
                    .find(|t| t.id == copy)
                    .and_then(|t| t.viewport.as_mut())
                {
                    state.cancel_ime();
                }
            }
            VirtualImeOwner::Group(view) => {
                if let Some(state) = self
                    .groups
                    .as_mut()
                    .and_then(|store| store.resolve_mut(&mut self.tabs, view).ok())
                    .and_then(|resolved| resolved.view.virtual_state_mut())
                {
                    state.cancel_ime();
                }
            }
            VirtualImeOwner::Fenced => {}
        }
    }

    pub(crate) fn active_virtual_composing(&self) -> bool {
        let Ok(Some(i)) = self.checked_focused_copy() else {
            return false;
        };
        if let Some(store) = &self.groups {
            store
                .active_view()
                .and_then(|id| store.view(id))
                .and_then(|v| v.virtual_state())
                .is_some_and(|v| v.ime_active())
        } else {
            self.tabs[i]
                .viewport
                .as_ref()
                .is_some_and(|v| v.ime_active())
        }
    }

    /// Run once before dispatching commands or drawing any editor view.
    /// Modal/palette/terminal controls keep their own text events. Stale
    /// composition events never cross the previous owner into a replacement
    /// model, a different group view, or a different rendering strategy.
    pub(crate) fn route_editor_ime(&mut self, c: &egui::Context) -> bool {
        let index = match self.checked_focused_copy() {
            Ok(i) => i,
            Err(reason) => {
                self.status = reason;
                None
            }
        };
        let eligible = index.is_some() && self.editor_ime_eligible(c);
        let view = self.groups.as_ref().and_then(|g| g.active_view());
        let widget = self.focused_editor_widget();
        let virtual_owner = if eligible {
            index.and_then(|i| {
                if let Some(store) = &self.groups {
                    let view = view?;
                    store
                        .view(view)
                        .filter(|v| v.is_virtual())
                        .map(|_| VirtualImeOwner::Group(view))
                } else {
                    self.tabs[i]
                        .viewport
                        .as_ref()
                        .map(|_| VirtualImeOwner::Legacy(self.tabs[i].id))
                }
            })
        } else {
            None
        };
        let old = self.ime_view_owner;
        // Legacy-to-group adoption moves actual virtual state out of Tab.
        // Cancel both previous owner and transferred active state before a
        // fresh owner can accept any newly delivered marked text.
        if old.is_some_and(|o| o != VirtualImeOwner::Fenced && Some(o) != virtual_owner) {
            if let Some(previous) = old {
                self.cancel_virtual_owner(previous);
            }
            if let Some(next) = virtual_owner {
                self.cancel_virtual_owner(next);
            }
            if c.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Ime(_)))) {
                discard_virtual_ime_events(c);
            }
            self.ime_view_owner = virtual_owner.or(Some(VirtualImeOwner::Fenced));
        } else if old == Some(VirtualImeOwner::Fenced) {
            let fresh = c.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Ime(egui::ImeEvent::Enabled)))
            });
            if !fresh && c.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Ime(_)))) {
                discard_virtual_ime_events(c);
            }
            if fresh || virtual_owner.is_some() {
                self.ime_view_owner = virtual_owner;
            }
        } else {
            self.ime_view_owner = virtual_owner;
        }
        let selection = self.active_input_selection(c, false);
        let read_only = self.edit_options().read_only;
        let mut route = if self.groups.is_some() {
            let target = index.zip(widget).map(|(i, widget)| {
                let tab = &mut self.tabs[i];
                (
                    small_ime::View {
                        widget,
                        copy: tab.id,
                        path: tab.path.as_deref(),
                    },
                    &mut tab.model,
                )
            });
            self.small_ime
                .route_model(c, target, eligible, selection, read_only)
        } else {
            self.small_ime.route(
                c,
                index.and_then(|i| self.tabs.get_mut(i)),
                eligible,
                selection,
                read_only,
            )
        };
        let owned = route.owned || self.small_ime.active();
        if let Some(reason) = route.notice {
            self.status = reason.into();
        }
        let committed_after = route.commits.last().map(|edit| edit.after);
        for edit in route.commits.drain(..) {
            self.edits.note_external(
                edit.copy,
                edit.before_revision,
                edit.after_revision,
                edit.before,
                edit.after,
            );
            self.select = Some(edit.after);
            self.focus_editor = true;
        }
        if let Some(after) = committed_after {
            if let Err(reason) = self.finish_focused_selection(after) {
                self.status = reason;
            }
        }
        owned
            || eligible
                && virtual_owner.is_some()
                && (self.active_virtual_composing()
                    || c.input(|i| {
                        i.events
                            .iter()
                            .any(|event| matches!(event, egui::Event::Ime(_)))
                    }))
    }

    /// Publish the actual selection/revision to the coordinator before
    /// resolving a *new* token. The old pre-edit token is not current after
    /// a canonical splice; never mutate sibling view state using it.
    fn record_focused_selection(&mut self, selection: (usize, usize)) -> Result<(), String> {
        let Some(index) = self.checked_focused_copy()? else {
            return Err("No focused editor".into());
        };
        let Some(store) = self.groups.as_mut() else {
            return Ok(());
        };
        let view = store.active_view().ok_or("Active group view missing")?;
        let doc = &self.tabs[index].model.doc;
        let scroll = store
            .view(view)
            .ok_or("Active editor view missing")?
            .positions(doc)
            .scroll;
        let input = ViewInput {
            anchor: selection.0,
            head: selection.1,
            scroll,
        };
        store
            .record_after_render(&self.tabs, view, DocumentStamp::capture(doc), input)
            .map_err(|e| e.to_string())
    }

    /// Promote before large ordinary input or after a real canonical command
    /// crosses the threshold, retaining the copy-wide view coordination.
    /// The active composition's preview bytes are never counted as input.
    pub(crate) fn promote_focused_if_needed(
        &mut self,
        incoming_bytes: usize,
        selection: (usize, usize),
    ) -> Result<bool, String> {
        let Some(index) = self.checked_focused_copy()? else {
            return Ok(false);
        };
        let model = &self.tabs[index].model;
        if model.is_virtualized()
            || model.doc.len_bytes().saturating_add(incoming_bytes) < model::VIRTUAL_THRESHOLD
            || self.small_ime.active() && incoming_bytes != 0
        {
            return Ok(false);
        }
        if self.groups.is_some() {
            self.record_focused_selection(selection)?;
            let store = self.groups.as_mut().unwrap();
            let view = store.active_view().ok_or("Active group view missing")?;
            let (token, input) = {
                let resolved = store
                    .resolve_mut(&mut self.tabs, view)
                    .map_err(|e| e.to_string())?;
                if !resolved.focused {
                    return Err("Promotion requires the current focused view".into());
                }
                let input = ViewInput {
                    anchor: selection.0,
                    head: selection.1,
                    scroll: resolved.view.positions(&resolved.copy.model.doc).scroll,
                };
                (resolved.token, input)
            };
            store
                .promote_if_needed(&mut self.tabs, token, incoming_bytes, input)
                .map_err(|e| e.to_string())
        } else {
            let tab = &mut self.tabs[index];
            let mut state = virtual_editor::State::default();
            state.select(&tab.model.doc, selection.0, selection.1);
            tab.promote(state);
            Ok(true)
        }
    }

    /// Call after a canonical edit that already updated a small mirror (or
    /// deliberately left it unmaterialized when crossing the threshold).
    /// Keeps sibling view stamps/anchors coherent even when no promotion.
    pub(crate) fn finish_focused_selection(
        &mut self,
        selection: (usize, usize),
    ) -> Result<(), String> {
        if !self.promote_focused_if_needed(0, selection)? {
            self.record_focused_selection(selection)?;
        }
        Ok(())
    }

    pub(crate) fn open_active_snippet(&mut self, selection: (usize, usize)) {
        if self.small_ime.active() || self.active_virtual_composing() {
            self.status = "Finish the current input composition before inserting a snippet.".into();
            return;
        }
        if let (Ok(Some(index)), Some(widget)) =
            (self.checked_focused_copy(), self.focused_editor_widget())
        {
            self.snippets
                .open_for_view(&self.tabs[index], widget, selection);
        } else {
            self.status = "Open a document before inserting a snippet.".into();
        }
    }

    pub(crate) fn show_active_snippet(&mut self, c: &egui::Context) -> Option<(usize, usize)> {
        if self.pending.is_some()
            || self.fs_prompt.is_some()
            || self.palette.is_some()
            || self.theme.is_open()
            || self.multi_root.preview_visible()
            || self.pending_session.is_some()
        {
            self.snippets.close();
            self.snippets.cancel_session();
            return None;
        }
        let (Ok(Some(index)), Some(widget)) =
            (self.checked_focused_copy(), self.focused_editor_widget())
        else {
            self.snippets.close();
            self.snippets.cancel_session();
            return None;
        };
        let edit = self
            .snippets
            .show_for_view(c, &mut self.tabs[index], widget)?;
        self.edits.note_external(
            self.tabs[index].id,
            edit.before_revision,
            edit.after_revision,
            edit.before,
            edit.after,
        );
        if let Err(reason) = self.finish_focused_selection(edit.after) {
            self.status = reason;
        }
        Some(edit.after)
    }

    pub(crate) fn navigate_active_snippet(&mut self, backwards: bool) -> Option<(usize, usize)> {
        let (Ok(Some(index)), Some(widget)) =
            (self.checked_focused_copy(), self.focused_editor_widget())
        else {
            self.snippets.cancel_session();
            return None;
        };
        self.snippets
            .navigate_for_view(&self.tabs[index], widget, backwards)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, ImeEvent, RawInput};
    fn synthetic_tab(id: u64, text: String) -> Tab {
        let mut t = Tab::new(id);
        t.model = model::Model::new(text);
        t
    }
    fn frame(
        c: &egui::Context,
        app: &mut App,
        events: Vec<Event>,
        selection: (usize, usize),
    ) -> bool {
        let mut owned = false;
        let _ = c.run(
            RawInput {
                focused: true,
                events,
                ..Default::default()
            },
            |c| {
                let widget = app.focused_editor_widget().unwrap();
                c.memory_mut(|m| m.request_focus(widget));
                let mut state = egui::TextEdit::load_state(c, widget).unwrap_or_default();
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(selection.0),
                        egui::text::CCursor::new(selection.1),
                    )));
                egui::TextEdit::store_state(c, widget, state);
                app.select = None;
                owned = app.route_editor_ime(c);
            },
        );
        owned
    }
    #[test]
    fn group_small_ime_commit_promotes_all_views_of_one_canonical_copy_once() {
        let c = egui::Context::default();
        let mut app = App::new(&c, None);
        let original = "a".repeat(model::VIRTUAL_THRESHOLD - 1);
        let at = original.len();
        app.tabs.push(synthetic_tab(100, original.clone()));
        app.current = Some(0);
        app.split_working_view(fe_editor_groups::Direction::Right)
            .unwrap();
        let instance = app.tabs[0].model.doc.instance_id();
        let active = app.groups.as_ref().unwrap().active_view().unwrap();
        let events = vec![
            Event::Ime(ImeEvent::Enabled),
            Event::Ime(ImeEvent::Preedit("中文".into())),
        ];
        assert!(frame(&c, &mut app, events, (at, at)));
        assert!(app.small_ime.active());
        assert!(!app.tabs[0].model.doc.is_dirty());
        assert_eq!(app.tabs[0].model.text, original);
        let events = vec![
            Event::Ime(ImeEvent::Disabled),
            Event::Ime(ImeEvent::Commit("中文".into())),
            Event::Ime(ImeEvent::Disabled),
            Event::Text("中文".into()),
        ];
        assert!(frame(&c, &mut app, events, (at, at)));
        assert_eq!(app.select, Some((at + 2, at + 2)));
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].model.doc.instance_id(), instance);
        assert!(app.tabs[0].model.is_virtualized());
        assert!(app.tabs[0].model.text.is_empty());
        assert!(app.tabs[0].viewport.is_none());
        let store = app.groups.as_ref().unwrap();
        assert!(store.validate(&app.tabs));
        for group in store.layout().groups() {
            for reference in store.group(group).unwrap().tabs() {
                let v = store.view(reference.id).unwrap().virtual_state().unwrap();
                let endpoint = v.endpoints(&app.tabs[0].model.doc);
                if reference.id == active {
                    assert_eq!(endpoint, (at + 2, at + 2));
                } else {
                    assert_eq!(endpoint, (0, 0));
                }
            }
        }
        assert!(app.tabs[0].model.doc.undo());
        assert_eq!(app.tabs[0].model.doc.to_string(), original);
        assert!(!app.tabs[0].model.doc.can_undo());
    }
    #[test]
    fn shared_copy_group_handoff_drops_stale_ime_and_accepts_fresh_owner() {
        let c = egui::Context::default();
        let mut app = App::new(&c, None);
        app.tabs.push(synthetic_tab(101, "abc".into()));
        app.current = Some(0);
        app.split_working_view(fe_editor_groups::Direction::Right)
            .unwrap();
        let group = app.groups.as_ref().unwrap().active_group();
        assert!(frame(
            &c,
            &mut app,
            vec![
                Event::Ime(ImeEvent::Enabled),
                Event::Ime(ImeEvent::Preedit("候".into()))
            ],
            (1, 2)
        ));
        let other = app
            .groups
            .as_ref()
            .unwrap()
            .layout()
            .groups()
            .into_iter()
            .find(|g| *g != group)
            .unwrap();
        app.groups.as_mut().unwrap().activate_group(other).unwrap();
        app.sync_group_focus().unwrap();
        frame(
            &c,
            &mut app,
            vec![
                Event::Ime(ImeEvent::Commit("stale".into())),
                Event::Text("stale".into()),
            ],
            (1, 2),
        );
        assert_eq!(app.tabs[0].model.text, "abc");
        assert!(!app.tabs[0].model.doc.is_dirty());
        assert!(frame(
            &c,
            &mut app,
            vec![
                Event::Ime(ImeEvent::Enabled),
                Event::Ime(ImeEvent::Commit("新".into()))
            ],
            (1, 2)
        ));
        assert_eq!(app.tabs[0].model.text, "a新c");
    }
    #[test]
    fn virtual_to_small_focus_fences_late_commit_until_fresh_enabled() {
        let c = egui::Context::default();
        let mut app = App::new(&c, None);
        let mut large = synthetic_tab(102, "a".repeat(model::VIRTUAL_THRESHOLD));
        large.promote(Default::default());
        app.tabs.push(large);
        app.tabs.push(synthetic_tab(103, "xyz".into()));
        app.current = Some(0);
        frame(&c, &mut app, vec![], (0, 0));
        assert_eq!(app.ime_view_owner, Some(VirtualImeOwner::Legacy(102)));
        app.current = Some(1);
        frame(
            &c,
            &mut app,
            vec![
                Event::Ime(ImeEvent::Commit("old".into())),
                Event::Text("old".into()),
            ],
            (1, 2),
        );
        assert_eq!(app.ime_view_owner, Some(VirtualImeOwner::Fenced));
        frame(
            &c,
            &mut app,
            vec![
                Event::Ime(ImeEvent::Commit("later".into())),
                Event::Text("later".into()),
            ],
            (1, 2),
        );
        assert_eq!(app.tabs[1].model.text, "xyz");
        assert!(frame(
            &c,
            &mut app,
            vec![
                Event::Ime(ImeEvent::Enabled),
                Event::Ime(ImeEvent::Commit("新".into()))
            ],
            (1, 2)
        ));
        assert_eq!(app.tabs[1].model.text, "x新z");
    }
}
