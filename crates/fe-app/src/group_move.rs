//! Active-editor group movement, adapted from pinned MIT Code-OSS
//! src/vs/workbench/browser/parts/editor/editorCommands.ts
//! (moveCopyEditorsToGroup, next/previous), and editorGroupView.ts
//! (doMoveOrCopyEditorAcrossGroups). Keep the source's actual editor working
//! copy and view state. The default side-by-side direction is horizontal;
//! moving beyond an edge creates an empty neighboring group, never a duplicate
//! document. Source notices in docs/parity/CODE-OSS-LICENSE.txt.
use super::*;
use fe_editor_groups::{Direction, OpenOptions, SplitMode, MAX_GROUPS};
use group_workspace::ScrollAnchor;

impl App {
    pub(crate) fn move_focused_view(&mut self, next: bool) -> Result<(), String> {
        if self.pending.is_some() || self.fs_prompt.is_some() || self.pending_session.is_some() {
            return Err("Finish the pending editor action before moving its group.".into());
        }
        if self.small_ime.active() || self.active_virtual_composing() {
            return Err("Finish the current input composition before moving the editor.".into());
        }
        self.ensure_editor_groups().map_err(|e| e.to_string())?;
        let store = self.groups.as_ref().ok_or("Editor groups missing")?;
        let source = store
            .active(&self.tabs)
            .map_err(|e| e.to_string())?
            .ok_or("Open a document before moving its editor group.")?;
        if self.current != Some(source.index) || self.group_focus != Some(source.view) {
            return Err(
                "The active editor view no longer matches the focused working copy.".into(),
            );
        }
        let leaves = store.layout().groups();
        let index = leaves
            .iter()
            .position(|&g| g == source.group)
            .ok_or("Active group is missing from the editor layout")?;
        let neighbor = if next {
            leaves.get(index + 1).copied()
        } else {
            index.checked_sub(1).and_then(|i| leaves.get(i).copied())
        };
        if neighbor.is_none() && leaves.len() >= MAX_GROUPS {
            return Err(
                "Editor group limit reached; close an empty group before adding another.".into(),
            );
        }
        // A pending command selection is the latest active-view state. The
        // existing small egui widget is authoritative only when it actually
        // holds native focus; an adopted not-yet-rendered group has no such
        // widget. Otherwise use the coordinator's saved actual view.
        let live = self.select.or_else(|| {
            self.focused_editor_widget()
                .filter(|id| self.ui_ctx.memory(|m| m.has_focus(*id)))
                .map(|_| self.active_input_selection(&self.ui_ctx, false))
        });
        let (stamp, input) = {
            let store = self.groups.as_mut().ok_or("Editor groups missing")?;
            let r = store
                .resolve_mut(&mut self.tabs, source.view)
                .map_err(|e| e.to_string())?;
            if !r.focused || r.handle != source {
                return Err("The editor changed before its move.".into());
            }
            let doc = &r.copy.model.doc;
            let mut input = r.view.positions(doc);
            if let Some(v) = r.view.virtual_state() {
                (input.anchor, input.head) = v.endpoints(doc);
                let (first_row, within_row, left) = v.session_scroll();
                input.scroll = ScrollAnchor {
                    first_row,
                    within_row,
                    horizontal: left as f32,
                };
            }
            if let Some(selection) = live {
                (input.anchor, input.head) = small_input::snap_selection(doc, selection);
            }
            (r.token.stamp, input)
        };
        // Code-OSS next/previous do not wrap: when the visual neighbor is
        // missing, add a group in the preferred direction/opposite. Existing
        // leaves may have any nested axis.
        let preferred=self.preferred_group_direction();
        let direction=if next{preferred}else if preferred==Direction::Down{Direction::Up}else{Direction::Left};
        let sizing=neighbor.is_none().then(||self.measured_group_split_sizing(
            self.groups.as_ref().expect("adopted groups").layout(),source.group,direction));
        let close_empty=self.prefs.values.close_empty_groups;
        let (moved, restore, cleanup) = {
            let store = self.groups.as_mut().ok_or("Editor groups missing")?;
            let (target, created) = if let Some(target) = neighbor {
                (target, false)
            } else {
                (
                    store
                        .split_sized(&self.tabs, source.group, direction, SplitMode::Empty,sizing.expect("edge sizing"))
                        .map_err(|e| e.to_string())?
                        .group,
                    true,
                )
            };
            let moved = match store.move_view(
                &self.tabs,
                source.view,
                target,
                OpenOptions::default(),
            ) {
                Ok(result) => result,
                Err(reason) => {
                    // Split only created an empty leaf. If the actual move
                    // is refused, undo that empty layout change; never remove
                    // any nonempty group or dispose the canonical document.
                    let rollback =
                        if created && store.group(target).is_some_and(|g| g.tabs().is_empty()) {
                            store
                                .remove_group(&self.tabs, target)
                                .map(|_| ())
                                .and_then(|_| store.activate_group(source.group))
                        } else {
                            Ok(())
                        };
                    let message=match rollback {
                        Ok(())=>reason.to_string(),
                        Err(error)=>format!("Editor move refused: {reason}; could not restore empty group layout: {error}"),
                    };
                    if let Err(error) = self.sync_group_focus() {
                        return Err(format!("{message}; focus restoration: {error}"));
                    }
                    return Err(message);
                }
            };
            // Destination duplicate reuses its ID; upstream passes the
            // source active editor's view state during that open. Queue
            // selection/scroll restoration for the real destination widget.
            // A nonduplicate keeps its original actual EditorView and ID.
            let restore = store.queue_view_restore(&self.tabs, moved.tab, stamp, input);
            let cleanup = if close_empty && store
                .group(source.group)
                .is_some_and(|g| g.tabs().is_empty())
            {
                store.remove_group(&self.tabs, source.group).map(|results| {
                    debug_assert!(results.is_empty(), "only remove an empty source group");
                })
            } else {
                Ok(())
            };
            (moved, restore, cleanup)
        };
        if let Some(retired) = moved.removed_duplicate {
            // Dedup removes only the old source view reference. Preserve the
            // active editor's real command/caret history under the retained
            // destination view ID, rather than reusing its older parked input.
            self.parked_drivers.remove(&retired);
            if self.group_focus == Some(retired) {
                self.parked_drivers.insert(
                    moved.tab,
                    (
                        std::mem::take(&mut self.edits),
                        std::mem::take(&mut self.multi),
                    ),
                );
            }
            if self.ime_view_owner == Some(group_input::VirtualImeOwner::Group(retired)) {
                self.ime_view_owner = Some(group_input::VirtualImeOwner::Fenced);
            }
        }
        self.sync_group_focus()
            .map_err(|e| format!("Editor moved; could not refresh focus: {e}"))?;
        if restore.is_ok() {
            // The coordinator now owns this directed selection and exact
            // scroll anchor. A pending command selection would force caret
            // reveal on the next virtual/small paint, discarding a hidden
            // source caret's independent scroll. Bind the small widget's
            // cached scalar endpoints immediately for the next command, and
            // allow its queued geometry restoration to paint without reveal.
            self.select = None;
            if let Some(index) = self.current {
                if !self.tabs[index].model.is_virtualized() {
                    let widget = editor_surface::SurfaceKey::Group(moved.tab.get()).widget_id();
                    let mut state = egui::text_edit::TextEditState::default();
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(input.anchor),
                            egui::text::CCursor::new(input.head),
                        )));
                    state.clear_undoer();
                    egui::TextEdit::store_state(&self.ui_ctx, widget, state);
                }
            }
        }
        self.focus_editor = true;
        self.ui_ctx.request_repaint();
        restore.map_err(|e| format!("Editor moved; view-state restoration failed: {e}"))?;
        cleanup
            .map_err(|e| format!("Editor moved; empty source group could not be removed: {e}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fe_editor_groups::{GroupId, TabId};
    use group_workspace::{DocumentStamp, ViewInput};
    use std::sync::Arc;
    fn file(id: u64, text: &str) -> Tab {
        Tab::from_opened(id, format!("/synthetic/move-{id}.rs").into(), text.into()).unwrap()
    }
    fn app_with(texts: &[&str]) -> App {
        let c = egui::Context::default();
        let mut app = App::new(&c, None);
        app.tabs = texts
            .iter()
            .enumerate()
            .map(|(i, text)| file(100 + i as u64, text))
            .collect();
        app.current = (!app.tabs.is_empty()).then_some(0);
        app
    }
    fn active(app: &App) -> (GroupId, TabId, u64) {
        let h = app
            .groups
            .as_ref()
            .unwrap()
            .active(&app.tabs)
            .unwrap()
            .unwrap();
        (h.group, h.view, h.document_id)
    }
    fn set_view(app: &mut App, id: TabId, input: ViewInput) {
        let store = app.groups.as_mut().unwrap();
        let index = store.handle(&app.tabs, id).unwrap().index;
        let stamp = DocumentStamp::capture(&app.tabs[index].model.doc);
        store
            .queue_view_restore(&app.tabs, id, stamp, input)
            .unwrap();
    }
    fn pos(a: usize, h: usize, row: usize, within: f32, x: f32) -> ViewInput {
        ViewInput {
            anchor: a,
            head: h,
            scroll: ScrollAnchor {
                first_row: row,
                within_row: within,
                horizontal: x,
            },
        }
    }
    #[test]
    fn legacy_move_next_creates_group_then_previous_merges_empty_source_preserving_view() {
        let mut app = app_with(&["abc\nxyz", "second"]);
        let id = app.tabs[0].model.doc.instance_id();
        app.tabs[0].model.doc.replace_bytes(1..2, "B").unwrap();
        app.tabs[0].model.sync_small_mirror();
        let baseline = app.tabs[0].saved.as_ref().unwrap().clone();
        let revision = app.tabs[0].model.doc.revision();
        app.select = Some((3, 1));
        app.move_focused_view(true).unwrap();
        let (target, view, copy) = active(&app);
        let leaves = app.groups.as_ref().unwrap().layout().groups();
        assert_eq!(leaves.len(), 2);
        assert_eq!(target, leaves[1]);
        assert_eq!(copy, 100);
        assert!(app.select.is_none());
        assert_eq!(app.active_input_selection(&app.ui_ctx, false), (3, 1));
        assert_eq!(
            app.groups
                .as_ref()
                .unwrap()
                .group(leaves[0])
                .unwrap()
                .tabs()
                .len(),
            1
        );
        app.move_focused_view(false).unwrap();
        let (dest, same, same_copy) = active(&app);
        assert_eq!((dest, same, same_copy), (leaves[0], view, copy));
        assert_eq!(app.groups.as_ref().unwrap().layout().groups(), vec![dest]);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.tabs[0].model.doc.instance_id(), id);
        assert_eq!(app.tabs[0].model.doc.revision(), revision);
        assert_eq!(app.tabs[0].model.text, "aBc\nxyz");
        assert!(app.tabs[0].model.doc.is_dirty());
        assert!(Arc::ptr_eq(app.tabs[0].saved.as_ref().unwrap(), &baseline));
        assert!(app.groups.as_ref().unwrap().validate(&app.tabs));
    }

    #[test]
    fn next_previous_traverse_actual_three_leaf_layout_for_horizontal_vertical_nested_axes() {
        for (first, second) in [
            (Direction::Right, Direction::Right),
            (Direction::Down, Direction::Down),
            (Direction::Right, Direction::Down),
        ] {
            let mut app = app_with(&["aa\nline\ncc", "keep"]);
            app.ensure_editor_groups().unwrap();
            let (source, view, copy) = active(&app);
            let store = app.groups.as_mut().unwrap();
            store
                .split(&app.tabs, source, first, SplitMode::Empty)
                .unwrap();
            store
                .split(&app.tabs, source, second, SplitMode::Empty)
                .unwrap();
            store.activate_view(&app.tabs, view).unwrap();
            app.sync_group_focus().unwrap();
            let leaves = app.groups.as_ref().unwrap().layout().groups();
            assert_eq!(leaves.len(), 3);
            assert_eq!(leaves[0], source);
            let input = pos(7, 3, 1, 2.5, 13.);
            set_view(&mut app, view, input);
            app.move_focused_view(true).unwrap();
            assert_eq!(active(&app), (leaves[1], view, copy));
            assert_eq!(
                app.groups
                    .as_ref()
                    .unwrap()
                    .view(view)
                    .unwrap()
                    .positions(&app.tabs[0].model.doc),
                input
            );
            app.move_focused_view(true).unwrap();
            assert_eq!(active(&app), (leaves[2], view, copy));
            assert_eq!(
                app.groups.as_ref().unwrap().layout().groups(),
                vec![leaves[0], leaves[2]]
            );
            app.move_focused_view(false).unwrap();
            assert_eq!(active(&app), (leaves[0], view, copy));
            assert_eq!(
                app.groups.as_ref().unwrap().layout().groups(),
                vec![leaves[0]]
            );
            assert_eq!(app.tabs[0].model.text, "aa\nline\ncc");
        }
    }

    #[test]
    fn existing_destination_duplicate_keeps_destination_id_and_source_actual_view_state() {
        let mut app = app_with(&["first\nsecond\nthird"]);
        app.tabs[0].model.doc.replace_bytes(0..1, "F").unwrap();
        app.tabs[0].model.sync_small_mirror();
        let identity = app.tabs[0].model.doc.instance_id();
        let before = DocumentStamp::capture(&app.tabs[0].model.doc);
        app.split_working_view(Direction::Right).unwrap();
        let (source, source_view, copy) = active(&app);
        let groups = app.groups.as_ref().unwrap();
        let destination = groups.layout().groups()[0];
        let destination_view = groups.group(destination).unwrap().active().unwrap();
        assert_ne!(source_view, destination_view);
        set_view(&mut app, destination_view, pos(0, 0, 0, 0., 0.));
        let original = pos(11, 6, 1, 5., 17.);
        set_view(&mut app, source_view, original);
        app.move_focused_view(false).unwrap();
        assert_eq!(active(&app), (destination, destination_view, copy));
        let groups = app.groups.as_mut().unwrap();
        assert!(groups.group(source).is_none());
        assert!(groups.view(source_view).is_none());
        assert_eq!(groups.tab_count(), 1);
        assert_eq!(groups.working_copy_count(), 1);
        let resolved = groups.resolve_mut(&mut app.tabs, destination_view).unwrap();
        assert_eq!(
            resolved.view.take_restore(&resolved.copy.model.doc),
            Some(original)
        );
        assert_eq!(resolved.view.positions(&resolved.copy.model.doc), original);
        assert_eq!(resolved.copy.model.doc.instance_id(), identity);
        assert_eq!(DocumentStamp::capture(&resolved.copy.model.doc), before);
        assert!(resolved.copy.model.doc.is_dirty());
        assert!(!app.parked_drivers.contains_key(&source_view));
        assert_eq!(app.tabs.len(), 1);
    }

    #[test]
    fn sole_view_edge_move_rehomes_group_without_releasing_dirty_copy_or_virtual_scroll() {
        let text = "abcdefghij\n".repeat(7000);
        let mut app = app_with(&[&text]);
        app.tabs[0].model.doc.replace_bytes(0..1, "A").unwrap();
        app.ensure_editor_groups().unwrap();
        let (old, view, copy) = active(&app);
        let before = DocumentStamp::capture(&app.tabs[0].model.doc);
        let original = pos(125, 112, 11, 3.25, 7.);
        set_view(&mut app, view, original);
        app.move_focused_view(false).unwrap();
        let (new, same, id) = active(&app);
        assert_ne!(old, new);
        assert_eq!((same, id), (view, copy));
        let store = app.groups.as_ref().unwrap();
        assert_eq!(store.layout().groups(), vec![new]);
        let v = store.view(view).unwrap().virtual_state().unwrap();
        assert_eq!(v.endpoints(&app.tabs[0].model.doc), (125, 112));
        assert_eq!(v.session_scroll(), (11, 3.25, 7));
        assert!(
            app.select.is_none(),
            "moving must not force caret reveal on next paint"
        );
        assert_eq!(DocumentStamp::capture(&app.tabs[0].model.doc), before);
        assert!(app.tabs[0].model.doc.is_dirty());
        assert!(app.tabs[0].viewport.is_none());
        assert!(store.validate(&app.tabs));
    }

    #[test]
    fn actual_first_paint_after_move_keeps_hidden_virtual_caret_scroll() {
        let source = "abcdefghij\n".repeat(7000);
        let mut app = app_with(&[&source, "keep source group"]);
        let c = app.ui_ctx.clone();
        app.ensure_editor_groups().unwrap();
        let (_, view, copy) = active(&app);
        let caret = app.tabs[0].model.doc.line_start_char(5000).unwrap() + 2;
        set_view(&mut app, view, pos(caret, caret, 11, 3.25, 0.));
        let draw = |app: &mut App| {
            let _ = c.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200., 800.),
                    )),
                    focused: true,
                    ..Default::default()
                },
                |c| app.draw(c),
            );
        };
        // Establish a real source viewport with a deliberately offscreen caret.
        draw(&mut app);
        let before = app
            .groups
            .as_ref()
            .unwrap()
            .view(view)
            .unwrap()
            .virtual_state()
            .unwrap();
        let before_top = before.first_visible_row();
        let before_scroll = before.session_scroll();
        assert!(before_top < 50);
        assert_eq!(before.endpoints(&app.tabs[0].model.doc), (caret, caret));
        app.move_focused_view(true).unwrap();
        assert!(app.select.is_none());
        draw(&mut app);
        assert_eq!(active(&app).1, view);
        assert_eq!(active(&app).2, copy);
        let after = app
            .groups
            .as_ref()
            .unwrap()
            .view(view)
            .unwrap()
            .virtual_state()
            .unwrap();
        assert_eq!(after.endpoints(&app.tabs[0].model.doc), (caret, caret));
        assert_eq!(after.first_visible_row(), before_top);
        assert_eq!(after.session_scroll(), before_scroll);
        assert_eq!(app.groups.as_ref().unwrap().layout().groups().len(), 2);
        assert!(!app.tabs[0].model.doc.is_dirty());
    }

    #[test]
    fn missing_editor_and_limit_refuse_without_layout_or_canonical_change() {
        let mut empty = app_with(&[]);
        assert!(empty.move_focused_view(true).is_err());
        assert!(empty.groups.is_none());
        let mut app = app_with(&["a", "b"]);
        app.ensure_editor_groups().unwrap();
        let (source, view, _) = active(&app);
        let store = app.groups.as_mut().unwrap();
        for _ in 1..MAX_GROUPS {
            store
                .split(&app.tabs, source, Direction::Right, SplitMode::Empty)
                .unwrap();
        }
        store.activate_view(&app.tabs, view).unwrap();
        app.sync_group_focus().unwrap();
        let layout = app.groups.as_ref().unwrap().layout().clone();
        let revision = DocumentStamp::capture(&app.tabs[0].model.doc);
        assert!(app.move_focused_view(false).is_err());
        assert_eq!(app.groups.as_ref().unwrap().layout(), &layout);
        assert_eq!(app.groups.as_ref().unwrap().active_view(), Some(view));
        assert_eq!(DocumentStamp::capture(&app.tabs[0].model.doc), revision);
        assert_eq!(app.tabs.len(), 2);
        let empty_group = layout.groups()[1];
        app.groups
            .as_mut()
            .unwrap()
            .activate_group(empty_group)
            .unwrap();
        app.sync_group_focus().unwrap();
        assert!(app.current.is_none());
        assert!(app.move_focused_view(true).is_err());
        assert_eq!(app.groups.as_ref().unwrap().layout(), &layout);
        assert!(app.groups.as_ref().unwrap().validate(&app.tabs));
    }
}
