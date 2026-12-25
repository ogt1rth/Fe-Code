//! Lifecycle glue for the real canonical working-copy list. A grouped editor
//! never creates an additional tab merely to display the same working copy.
use super::*;
use fe_editor_groups::{Direction, SplitMode, TabId};
use group_workspace::{CloseDecision, CloseReceipt, GroupWorkspace, ViewInput};
use std::io;
impl App {
    pub(crate) fn focused_editor_widget(&self) -> Option<egui::Id> {
        if let Some(store) = &self.groups {
            return store
                .active_view()
                .map(|v| egui::Id::new(("editor-group-view", v.get())));
        }
        self.current
            .and_then(|i| self.tabs.get(i))
            .map(|t| egui::Id::new(("editor", t.id)))
    }
    pub(crate) fn active_input_selection(&self, c: &egui::Context, raw: bool) -> (usize, usize) {
        let Some(t) = self.current.and_then(|i| self.tabs.get(i)) else {
            return (0, 0);
        };
        let Some(store) = &self.groups else {
            return if raw {
                editor_ops::raw_selection(c, t)
            } else {
                editor_ops::selection(c, t)
            };
        };
        let Some(view) = store.active_view().and_then(|v| store.view(v)) else {
            return (0, 0);
        };
        if let Some(v) = view.virtual_state() {
            return v.endpoints(&t.model.doc);
        }
        let fallback = view.positions(&t.model.doc);
        let selection = self
            .focused_editor_widget()
            .and_then(|id| egui::TextEdit::load_state(c, id))
            .and_then(|s| s.cursor.char_range())
            .map_or((fallback.anchor, fallback.head), |r| {
                (r.secondary.index, r.primary.index)
            });
        if raw {
            selection
        } else {
            small_input::snap_selection_with_mirror(&t.model.doc, &t.model.text, selection)
        }
    }
    /// Enroll the actual copy store only for an explicit editor-group action.
    /// Once present, no fallback writes to the ungrouped copy list.
    pub(super) fn ensure_editor_groups(&mut self) -> io::Result<()> {
        if self.current.is_none() {
            return Err(io::Error::other(
                "Open a document before using editor group actions.",
            ));
        }
        if self.groups.is_none() {
            let mut initial = BTreeMap::new();
            for (i, t) in self.tabs.iter().enumerate() {
                let (anchor, head) = if Some(i) == self.current {
                    self.select
                        .unwrap_or_else(|| editor_ops::selection(&self.ui_ctx, t))
                } else {
                    editor_ops::selection(&self.ui_ctx, t)
                };
                let first = t.viewport.as_ref().map_or(0, |v| v.first_visible_row());
                initial.insert(
                    t.id,
                    ViewInput {
                        anchor,
                        head,
                        scroll: group_workspace::ScrollAnchor {
                            first_row: first,
                            ..Default::default()
                        },
                    },
                );
            }
            self.groups = Some(
                GroupWorkspace::adopt(&mut self.tabs, self.current, &initial)
                    .map_err(io::Error::other)?,
            );
        }
        // Transfer the old single-view command state to its actual adopted view
        // before parking it, not to the new split that happens to receive focus.
        if self.group_focus.is_none() {
            self.group_focus = self.groups.as_ref().and_then(GroupWorkspace::active_view);
        }
        Ok(())
    }
    /// Code OSS's generic Split Editor and edge move/open operations use
    /// the workbench-wide preferred side-by-side direction.
    pub(crate) fn preferred_group_direction(&self) -> Direction {
        match self.prefs.values.open_side_by_side_direction {
            fe_settings::SideBySideDirection::Right => Direction::Right,
            fe_settings::SideBySideDirection::Down => Direction::Down,
        }
    }
    pub(crate) fn split_working_view(&mut self, direction: Direction) -> io::Result<()> {
        self.ensure_editor_groups()?;
        let sizing={
            let store=self.groups.as_ref().expect("adopted groups");
            self.measured_group_split_sizing(store.layout(),store.active_group(),direction)
        };
        let store = self.groups.as_mut().expect("adopted groups");
        let source = store.active_group();
        let split = store
            .split_sized(&self.tabs,source,direction,SplitMode::ActiveTab,sizing)
            .map_err(io::Error::other)?;
        store
            .activate_group(split.group)
            .map_err(io::Error::other)?;
        self.sync_group_focus()
    }
    pub(super) fn sync_group_focus(&mut self) -> io::Result<()> {
        let store = self
            .groups
            .as_ref()
            .ok_or_else(|| io::Error::other("Editor groups not active"))?;
        let active = store.active(&self.tabs).map_err(io::Error::other)?;
        let next = active.map(|h| h.view);
        if self.group_focus != next {
            if let Some(previous) = self.group_focus {
                let previous_alive = self
                    .groups
                    .as_ref()
                    .is_some_and(|g| g.view(previous).is_some());
                if previous_alive {
                    self.parked_drivers.insert(
                        previous,
                        (
                            std::mem::take(&mut self.edits),
                            std::mem::take(&mut self.multi),
                        ),
                    );
                    if let Some(v) = self
                        .groups
                        .as_mut()
                        .and_then(|g| g.resolve_mut(&mut self.tabs, previous).ok())
                        .and_then(|v| v.view.virtual_state_mut())
                    {
                        v.cancel_ime();
                    }
                } else {
                    self.edits = Default::default();
                    self.multi = Default::default();
                }
            }
            if let Some(parked) = next.and_then(|v| self.parked_drivers.remove(&v)) {
                (self.edits, self.multi) = parked;
            }
            self.clear_view_effects();
            self.group_focus = next;
        }
        self.current = active.map(|h| h.index);
        self.focus_editor = self.current.is_some();
        Ok(())
    }
    pub(super) fn neighbor_copy(&self, direction: isize, wrap: bool) -> Option<usize> {
        fn offset(i: usize, count: usize, d: isize, wrap: bool) -> Option<usize> {
            if count == 0 {
                return None;
            }
            if wrap {
                Some((i as isize + d).rem_euclid(count as isize) as usize)
            } else {
                i.checked_add_signed(d).filter(|&n| n < count)
            }
        }
        if let Some(store) = self.groups.as_ref() {
            let group = store.group(store.active_group())?;
            let tabs = group.tabs();
            let id = group.active()?;
            let i = tabs.iter().position(|x| x.id == id)?;
            let next = tabs.get(offset(i, tabs.len(), direction, wrap)?)?;
            return store.handle(&self.tabs, next.id).ok().map(|h| h.index);
        }
        offset(self.current?, self.tabs.len(), direction, wrap)
    }
    pub(super) fn focus_group_at(&mut self, ordinal: usize) {
        if let Some(store) = self.groups.as_mut() {
            if let Some(id) = store.layout().groups().get(ordinal).copied() {
                if let Err(e) = store
                    .activate_group(id)
                    .map_err(io::Error::other)
                    .and_then(|_| self.sync_group_focus())
                {
                    self.status = format!("Focus editor group: {e}");
                }
            }
        } else if ordinal == 0 && self.current.is_some() {
            self.focus_editor = true;
        }
    }
    pub(super) fn group_view_for_copy(&self, index: usize) -> io::Result<TabId> {
        let store = self
            .groups
            .as_ref()
            .ok_or_else(|| io::Error::other("No editor groups"))?;
        let group = store
            .group(store.active_group())
            .ok_or_else(|| io::Error::other("Active editor group missing"))?;
        group
            .tabs()
            .iter()
            .find(|tab| {
                store
                    .handle(&self.tabs, tab.id)
                    .is_ok_and(|h| h.index == index)
            })
            .map(|tab| tab.id)
            .ok_or_else(|| io::Error::other("Editor view no longer belongs to this group"))
    }
    pub(super) fn activate_copy_in_group(&mut self, index: usize) -> io::Result<()> {
        let view = self.group_view_for_copy(index).ok();
        let store = self
            .groups
            .as_mut()
            .ok_or_else(|| io::Error::other("No editor groups"))?;
        if let Some(view) = view {
            store
                .activate_view(&self.tabs, view)
                .map_err(io::Error::other)?;
        } else {
            let t = self
                .tabs
                .get(index)
                .ok_or_else(|| io::Error::other("Unknown document"))?;
            let target = store.active_group();
            if let Some(path) = t.path.as_ref() {
                store
                    .open_existing(
                        &self.tabs,
                        target,
                        path,
                        t.file_identity,
                        Default::default(),
                    )
                    .map_err(io::Error::other)?
                    .ok_or_else(|| io::Error::other("Document is not enrolled"))?;
            } else {
                let source = store
                    .layout()
                    .groups()
                    .iter()
                    .find_map(|g| {
                        store
                            .group(*g)?
                            .tabs()
                            .iter()
                            .find(|v| {
                                store
                                    .handle(&self.tabs, v.id)
                                    .is_ok_and(|h| h.index == index)
                            })
                            .map(|v| v.id)
                    })
                    .ok_or_else(|| io::Error::other("Unnamed document is not enrolled"))?;
                store
                    .copy_view(&self.tabs, source, target, Default::default())
                    .map_err(io::Error::other)?;
            }
        }
        self.sync_group_focus()
    }
    /// Pinned editorPart.removeGroup never removes the sole root group. Editors
    /// of an explicitly closed nonempty group merge into the most recent group
    /// without discarding a dirty copy or creating a duplicate text model.
    pub(super) fn collapse_focused_group(&mut self) {
        let Some(store) = self.groups.as_mut() else {
            return;
        };
        if store.layout().groups().len() <= 1 {
            return;
        }
        let id = store.active_group();
        match store.remove_group(&self.tabs, id) {
            Ok(moves) => {
                for m in moves {
                    if let Some(v) = m.removed_duplicate {
                        self.parked_drivers.remove(&v);
                    }
                }
                if let Err(e) = self.sync_group_focus() {
                    self.status = e.to_string();
                }
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    pub(super) fn request_group_view_close(&mut self, view: TabId) {
        let Some(store) = &mut self.groups else {
            return;
        };
        let Ok(handle) = store.handle(&self.tabs, view) else {
            return;
        };
        let closing_group = handle.group;
        match store.request_close_view(&mut self.tabs, view) {
            Ok(CloseDecision::Closed(receipt)) => self.finish_group_close(receipt, closing_group),
            Ok(CloseDecision::NeedsDiscard(token)) => {
                self.pending = Some(DiscardIntent::GroupView((closing_group, token)))
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    pub(super) fn finish_group_close(
        &mut self,
        receipt: CloseReceipt,
        closing_group: fe_editor_groups::GroupId,
    ) {
        for id in receipt.closed_views {
            self.parked_drivers.remove(&id);
        }
        for released in receipt.released {
            self.big_syntax.forget(released.document_id);
            self.textmate.forget(released.document_id);
            self.multi.forget(released.document_id);
            self.edits.forget(released.document_id);
            if let Some(p) = released.path {
                self.language.editor_closed(&p);
            }
        }
        if let Some(store) = &mut self.groups {
            // Close only the actual group whose last view was just closed,
            // when the configured policy allows it. Explicit Close Group
            // remains independent of this automatic empty-group policy.
            if self.prefs.values.close_empty_groups && store.layout().groups().len() > 1
                && store
                    .group(closing_group)
                    .is_some_and(|g| g.tabs().is_empty())
            {
                if let Err(e) = store.remove_group(&self.tabs, closing_group) {
                    self.status = e.to_string();
                }
            }
        }
        self.watched_dirty = true;
        if let Err(e) = self.sync_group_focus() {
            self.status = e.to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn close_group_merges_dirty_distinct_documents_without_releasing_them() {
        use egui::TextBuffer;
        let c = egui::Context::default();
        let mut a = App::new(&c, None);
        a.act(Action::New);
        a.tabs[0].model.insert_text("shared", 0);
        a.split_working_view(Direction::Right).unwrap();
        a.act(Action::New);
        a.tabs[1].model.insert_text("right-only", 0);
        let instances: Vec<_> = a.tabs.iter().map(|t| t.model.doc.instance_id()).collect();
        a.act(Action::CloseGroup);
        let groups = a.groups.as_ref().unwrap();
        assert!(groups.validate(&a.tabs));
        assert_eq!(groups.layout().groups().len(), 1);
        assert_eq!(groups.tab_count(), 2);
        assert!(a.pending.is_none());
        assert_eq!(a.tabs.len(), 2);
        assert_eq!(
            a.tabs
                .iter()
                .map(|t| t.model.doc.instance_id())
                .collect::<Vec<_>>(),
            instances
        );
        assert_eq!(a.tabs[0].model.text, "shared");
        assert_eq!(a.tabs[1].model.text, "right-only");
        assert!(a.tabs.iter().all(|t| t.model.doc.is_dirty()));
        a.act(Action::CloseGroup);
        assert_eq!(a.groups.as_ref().unwrap().layout().groups().len(), 1);
    }
    #[test]
    fn shared_copy_via_live_open_save_restore_close_lifecycle() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let path = root.join("a.rs");
        std::fs::write(&path, "// a").unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(root.clone()));
        app.open(path.clone());
        let copy = app.tabs[0].id;
        let doc = app.tabs[0].model.doc.instance_id();
        app.split_working_view(Direction::Right).unwrap();
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.groups.as_ref().unwrap().tab_count(), 2);
        egui::TextBuffer::insert_text(&mut app.tabs[0].model, "!", 4);
        app.open(path.clone());
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].id, copy);
        assert_eq!(app.tabs[0].model.doc.instance_id(), doc);
        app.save_tab_to(0, &path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "// a!");
        assert!(app.groups.as_ref().unwrap().validate(&app.tabs));
        let external = "// b";
        std::fs::write(&path, external).unwrap();
        app.tabs[0].disk_state = Some(disk_changes::DiskState::Changed);
        app.reload_external(0);
        assert_eq!(app.tabs[0].id, copy);
        assert_ne!(app.tabs[0].model.doc.instance_id(), doc);
        assert_eq!(app.tabs[0].model.text, external);
        assert_eq!(app.groups.as_ref().unwrap().tab_count(), 2);
        egui::TextBuffer::insert_text(&mut app.tabs[0].model, "!", 4);
        let ids = app.groups.as_ref().unwrap().layout().groups();
        app.request_close_tab(0);
        assert!(app.pending.is_none());
        assert_eq!(app.tabs.len(), 1);
        assert!(app.tabs[0].model.doc.is_dirty());
        app.groups.as_mut().unwrap().activate_group(ids[0]).unwrap();
        app.sync_group_focus().unwrap();
        app.request_close_tab(0);
        assert!(matches!(&app.pending, Some(DiscardIntent::GroupView(_))));
        let intent = app.pending.take().unwrap();
        app.tabs[0].model.doc.replace_text("still editing");
        app.confirm_discard(intent);
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].model.doc.to_string(), "still editing");
        assert_eq!(std::fs::read_to_string(path).unwrap(), external);
    }
}
