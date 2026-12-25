//! Single-root Explorer keyboard and pointer selection over the actual
//! already-flattened visible workbench rows. No directory/file reads, buffer
//! mutation, command dispatch, shell actions, or alternate tree model.
//!
//! Source-derived navigation intent (pinned Code-OSS
//! 37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d):
//! src/vs/base/browser/ui/list/listWidget.ts (focusNext/Previous, Enter),
//! src/vs/base/browser/ui/tree/abstractTree.ts (onLeftArrow/onRightArrow),
//! src/vs/workbench/browser/actions/listCommands.ts (list.focusFirst/Last),
//! src/vs/workbench/contrib/files/browser/views/explorerView.ts (onDidOpen).
//! Test intent: src/vs/base/test/browser/ui/tree/objectTree.test.ts
//! (skip collapsed nodes; selection identity survives row splice) and
//! src/vs/base/test/browser/ui/list/listWidget.test.ts (focus navigation).
//! Copyright (c) Microsoft Corporation. All rights reserved.
//! MIT: see docs/parity/CODE-OSS-LICENSE.txt.

use eframe::egui::{self, Event, EventFilter, Id, Key, Modifiers};
use fe_workspace::Workspace;
use std::{
    path::{Component, Path, PathBuf},
    sync::{Arc, Weak},
};

/// Borrow the workbench's existing visible flattened rows (path, directory,
/// depth); never copy the full row list for navigation or an idle paint.
pub type ExplorerRow = (PathBuf, bool, usize);
pub const ROW_HEIGHT: f32 = 22.;
const MAX_KEYS: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExplorerAction {
    Expand(PathBuf),
    Collapse(PathBuf),
    Open(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Nav {
    Up,
    Down,
    Home,
    End,
    Left,
    Right,
    Enter,
}

fn plain(m: Modifiers) -> bool {
    !(m.alt || m.ctrl || m.shift || m.command || m.mac_cmd)
}

fn navigation(e: &Event) -> Option<(Nav, bool)> {
    let Event::Key {
        key,
        pressed: true,
        repeat,
        modifiers,
        ..
    } = e
    else {
        return None;
    };
    if !plain(*modifiers) {
        return None;
    }
    let action = match key {
        Key::ArrowUp => Nav::Up,
        Key::ArrowDown => Nav::Down,
        Key::Home => Nav::Home,
        Key::End => Nav::End,
        Key::ArrowLeft => Nav::Left,
        Key::ArrowRight => Nav::Right,
        Key::Enter => Nav::Enter,
        _ => return None,
    };
    Some((action, *repeat))
}

fn valid_row(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

/// One focus target, separate from the editor and from the currently active
/// file tab. The weak root binds selection to the actual selected Workspace
/// allocation, without retaining access to a closed workspace descriptor.
#[derive(Default)]
pub struct ExplorerKeys {
    root: Option<Weak<Workspace>>,
    selected: Option<PathBuf>,
    index: Option<usize>,
    reveal: bool,
}

impl ExplorerKeys {
    pub fn focus_id() -> Id {
        Id::new("fe.explorer.keyboard")
    }

    /// Call before navigating/drawing the single-root Explorer. Switching
    /// roots, even to an equivalent-looking path, clears stale selection and
    /// releases the old keyboard focus.
    pub fn bind_root(&mut self, c: &egui::Context, root: Option<&Arc<Workspace>>) {
        let same = match (self.root.as_ref(), root) {
            (Some(old), Some(new)) => old.as_ptr() == Arc::as_ptr(new),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.root = root.map(Arc::downgrade);
            self.selected = None;
            self.index = None;
            self.reveal = false;
            self.blur(c);
        }
    }

    fn root_bound(&self) -> bool {
        self.root.as_ref().is_some_and(|w| w.strong_count() > 0)
    }

    /// Register one actual tree-level egui keyboard focus target, independent
    /// of row virtualization. Call only while the real pane is displayed.
    pub fn register(&self, ui: &egui::Ui) {
        if !self.root_bound() {
            return;
        }
        // Hover-only focusability doesn't steal the pointer from row controls.
        let area = ui.max_rect().intersect(ui.clip_rect());
        let _response = ui.interact(
            area,
            Self::focus_id(),
            egui::Sense::focusable_noninteractive(),
        );
        ui.memory_mut(|m| {
            if m.has_focus(Self::focus_id()) {
                m.set_focus_lock_filter(
                    Self::focus_id(),
                    EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                );
            }
        });
    }

    pub fn focused(&self, c: &egui::Context) -> bool {
        self.root_bound()
            && c.input(|i| i.focused && i.viewport().focused.unwrap_or(true))
            && c.memory(|m| m.has_focus(Self::focus_id()))
    }

    pub fn blur(&self, c: &egui::Context) {
        c.memory_mut(|m| m.surrender_focus(Self::focus_id()));
    }

    /// The cached index is only a hint. Verify the exact relative path in the
    /// current rows in O(1); never use an old numerical row to open a file.
    pub fn selected_index(&self, rows: &[ExplorerRow]) -> Option<usize> {
        let i = self.index?;
        let path = self.selected.as_deref()?;
        rows.get(i)
            .filter(|r| r.0 == path && valid_row(path))
            .map(|_| i)
    }

    pub fn selected_path<'a>(&self, rows: &'a [ExplorerRow]) -> Option<&'a Path> {
        self.selected_index(rows).map(|i| rows[i].0.as_path())
    }

    fn select(&mut self, rows: &[ExplorerRow], index: usize, reveal: bool) -> bool {
        let Some(row) = rows.get(index).filter(|r| valid_row(&r.0)) else {
            return false;
        };
        if self.selected.as_ref() != Some(&row.0) || self.index != Some(index) {
            self.selected = Some(row.0.clone());
            self.index = Some(index);
        }
        self.reveal |= reveal;
        true
    }

    /// Run after an actual visible-row rebuild/sort. Fast path is constant
    /// time. A path that still exists retains selection independent of order;
    /// a collapsed descendant returns to its nearest visible directory
    /// ancestor. If the resource disappeared entirely, clear selection rather
    /// than silently opening an unrelated row at the old array index.
    pub fn reconcile(&mut self, rows: &[ExplorerRow]) {
        if self.selected.is_none() || self.selected_index(rows).is_some() {
            return;
        }
        let old = self.selected.as_deref().expect("selected path");
        let mut parent = None::<(usize, usize)>;
        let mut exact = None;
        for (i, row) in rows.iter().enumerate() {
            if row.0 == old && valid_row(&row.0) {
                exact = Some(i);
                break;
            }
            if row.1
                && valid_row(&row.0)
                && old.starts_with(&row.0)
                && old != row.0
                && parent.is_none_or(|(_, depth)| row.2 > depth)
            {
                parent = Some((i, row.2));
            }
        }
        if let Some(i) = exact.or_else(|| parent.map(|(i, _)| i)) {
            self.select(rows, i, true);
        } else {
            self.selected = None;
            self.index = None;
            self.reveal = false;
        }
    }

    /// Explicit Show/Focus Explorer action (or a keyboard focus affordance).
    /// Prefer the existing tree selection, then an actually visible current
    /// file, then the first visible row. It never implicitly opens a file.
    pub fn request_focus(
        &mut self,
        c: &egui::Context,
        rows: &[ExplorerRow],
        preferred: Option<&Path>,
    ) {
        if !self.root_bound() {
            return;
        }
        self.reconcile(rows);
        if self.selected_index(rows).is_none() {
            if let Some(i) = preferred
                .and_then(|path| {
                    rows.iter()
                        .position(|row| row.0 == path && valid_row(&row.0))
                })
                .or_else(|| rows.iter().position(|row| valid_row(&row.0)))
            {
                self.select(rows, i, true);
            }
        } else {
            self.reveal = true;
        }
        c.memory_mut(|m| m.request_focus(Self::focus_id()));
        // Establish the tree focus/filter on the next native frame.
        c.request_repaint();
    }

    /// Select the real clicked visible row before the caller's existing
    /// pointer toggle/open behavior. Directory clicks may keep tree focus;
    /// opening a file may transfer focus explicitly to the editor.
    pub fn pointer_select(
        &mut self,
        c: &egui::Context,
        rows: &[ExplorerRow],
        index: usize,
    ) -> bool {
        if !self.root_bound() || !self.select(rows, index, false) {
            return false;
        }
        c.memory_mut(|m| m.request_focus(Self::focus_id()));
        c.request_repaint();
        true
    }

    fn apply(
        &mut self,
        rows: &[ExplorerRow],
        key: Nav,
        expanded: &impl Fn(&Path) -> bool,
    ) -> Option<ExplorerAction> {
        let index = self.selected_index(rows);
        match key {
            Nav::Up | Nav::Down | Nav::Home | Nav::End => {
                let next = match (key, index) {
                    (Nav::Home, _) | (Nav::Up | Nav::Down, None) => {
                        rows.iter().position(|r| valid_row(&r.0))
                    }
                    (Nav::End, _) => rows.iter().rposition(|r| valid_row(&r.0)),
                    (Nav::Up, Some(i)) => i.checked_sub(1),
                    (Nav::Down, Some(i)) => i.checked_add(1).filter(|n| *n < rows.len()),
                    _ => None,
                };
                if let Some(next) = next {
                    self.select(rows, next, true);
                }
                return None;
            }
            _ => {}
        }
        let i = index?;
        let (path, dir, depth) = &rows[i];
        match key {
            Nav::Left => {
                if *dir && expanded(path) {
                    return Some(ExplorerAction::Collapse(path.clone()));
                }
                if *depth != 0 {
                    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                        // Nearest actual ancestor in the visible flattened
                        // rows, verified by both lexical parent and depth.
                        if let Some(parent_index) = rows[..i].iter().rposition(|r| {
                            r.1 && r.2.checked_add(1) == Some(*depth) && r.0 == parent
                        }) {
                            self.select(rows, parent_index, true);
                        }
                    }
                }
                None
            }
            Nav::Right if *dir => {
                if !expanded(path) {
                    return Some(ExplorerAction::Expand(path.clone()));
                }
                if let Some(child) = i.checked_add(1).filter(|n| {
                    rows.get(*n).is_some_and(|r| {
                        depth.checked_add(1) == Some(r.2) && r.0.parent() == Some(path.as_path())
                    })
                }) {
                    self.select(rows, child, true);
                }
                None
            }
            Nav::Enter if !*dir => Some(ExplorerAction::Open(path.clone())),
            _ => None,
        }
    }

    /// The workbench calls this only when the visible tree is eligible (no
    /// popup/modal, other input mode or stale root). Consume plain owned nav
    /// presses, never modified keybindings. At most 32 delivered moves and
    /// one expand/collapse/open are acted on per frame; Enter repeats are
    /// consumed but not executed. A mixed pointer/IME/Tab batch is ambiguous
    /// and does not change selection or request a filesystem action.
    pub fn route(
        &mut self,
        c: &egui::Context,
        rows: &[ExplorerRow],
        expanded: impl Fn(&Path) -> bool,
    ) -> Option<ExplorerAction> {
        if !self.focused(c) {
            return None;
        }
        // Native focus filter applies to subsequent frames. No global
        // keyboard interception: only this editor's actual tree focus.
        c.memory_mut(|m| {
            m.set_focus_lock_filter(
                Self::focus_id(),
                EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
        let (keys, count, ambiguous) = c.input_mut(|input| {
            let ambiguous = input.events.iter().any(|event| {
                matches!(
                    event,
                    Event::PointerButton { pressed: true, .. }
                        | Event::Ime(_)
                        | Event::Key {
                            key: Key::Tab | Key::Escape,
                            pressed: true,
                            ..
                        }
                )
            });
            let mut keys = [(Nav::Up, false); MAX_KEYS];
            let mut count = 0;
            input.events.retain(|event| {
                let Some(key) = navigation(event) else {
                    return true;
                };
                if count < MAX_KEYS {
                    keys[count] = key;
                    count += 1;
                }
                false
            });
            (keys, count, ambiguous)
        });
        if ambiguous {
            return None;
        }
        for (key, repeat) in keys.into_iter().take(count) {
            if key == Nav::Enter && repeat {
                continue;
            }
            if let Some(action) = self.apply(rows, key, &expanded) {
                c.request_repaint();
                return Some(action);
            }
        }
        if count != 0 {
            c.request_repaint();
        }
        None
    }

    /// Minimal reveal, using exactly the existing tree ScrollArea ID and
    /// show_rows spacing. Call during visible tree layout, before the scroll
    /// area's show_rows; no new full-row layout or repeated scrolling on idle.
    pub fn take_reveal_offset(&mut self, ui: &egui::Ui, rows: &[ExplorerRow]) -> Option<f32> {
        if !std::mem::take(&mut self.reveal) {
            return None;
        }
        let row = self.selected_index(rows)?;
        let id = ui.make_persistent_id(Id::new("tree"));
        let current = egui::containers::scroll_area::State::load(ui.ctx(), id)
            .map_or(0., |state| state.offset.y);
        let height = ui.available_height().min(ui.clip_rect().height()).max(1.);
        let spacing = ui.spacing().item_spacing.y;
        nearest_offset(row, rows.len(), spacing, height, current)
    }
}

pub(crate) fn nearest_offset(row: usize, rows: usize, spacing: f32, height: f32, current: f32) -> Option<f32> {
    if row >= rows || !height.is_finite() || !spacing.is_finite() || !current.is_finite() {
        return None;
    }
    let step = (ROW_HEIGHT + spacing).max(1.);
    let top = row as f32 * step;
    let bottom = top + ROW_HEIGHT;
    let max = (rows as f32 * step - spacing - height).max(0.);
    let target = if top < current {
        top
    } else if bottom > current + height {
        bottom - height
    } else {
        return None;
    };
    Some(target.clamp(0., max))
}

/// A file activation transfers focus out of the tree. Discard the old input
/// owner's remaining text/IME/clipboard/key batch before the existing
/// guarded open/focus call so it cannot become an edit in the newly shown
/// document. Pointer/scroll/window events remain available to the host.
pub fn fence_editor_handoff(c: &egui::Context) {
    c.input_mut(|input| {
        input.events.retain(|event| {
            !matches!(
                event,
                Event::Text(_)
                    | Event::Paste(_)
                    | Event::Cut
                    | Event::Copy
                    | Event::Ime(_)
                    | Event::Key { .. }
            )
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn scope() -> (tempfile::TempDir, Arc<Workspace>) {
        let dir = tempfile::tempdir().unwrap();
        let root = Arc::new(Workspace::open(dir.path()).unwrap());
        (dir, root)
    }

    fn row(path: &str, dir: bool, depth: usize) -> ExplorerRow {
        (path.into(), dir, depth)
    }

    fn key(key: Key, repeat: bool) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat,
            modifiers: Modifiers::NONE,
        }
    }

    fn focus_tree(
        ctx: &egui::Context,
        keys: &mut ExplorerKeys,
        root: &Arc<Workspace>,
        rows: &[ExplorerRow],
    ) {
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            keys.bind_root(ctx, Some(root));
            egui::CentralPanel::default().show(ctx, |ui| {
                keys.register(ui);
                keys.request_focus(ctx, rows, None);
            });
        });
        // Run the next native pass so the tree's Egui focus lock is bound.
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| keys.register(ui));
        });
        assert!(keys.focused(ctx));
    }

    #[test]
    fn source_navigation_only_visible_rows_exact_parent_and_file_open() {
        let (_tmp, root) = scope();
        let ctx = egui::Context::default();
        let mut keys = ExplorerKeys::default();
        keys.bind_root(&ctx, Some(&root));
        let mut rows = vec![row("src", true, 0), row("README", false, 0)];
        let mut expanded = BTreeSet::<PathBuf>::new();
        keys.apply(&rows, Nav::Home, &|p| expanded.contains(p));
        assert_eq!(keys.selected_path(&rows), Some(Path::new("src")));
        assert_eq!(
            keys.apply(&rows, Nav::Right, &|p| expanded.contains(p)),
            Some(ExplorerAction::Expand("src".into()))
        );
        assert_eq!(keys.selected_path(&rows), Some(Path::new("src")));
        // Only the host's actual changed visible rows reveal a child.
        expanded.insert("src".into());
        rows.insert(1, row("src/nested", true, 1));
        rows.insert(2, row("src/main.rs", false, 1));
        keys.reconcile(&rows);
        assert!(keys
            .apply(&rows, Nav::Right, &|p| expanded.contains(p))
            .is_none());
        assert_eq!(keys.selected_path(&rows), Some(Path::new("src/nested")));
        assert_eq!(
            keys.apply(&rows, Nav::Right, &|p| expanded.contains(p)),
            Some(ExplorerAction::Expand("src/nested".into()))
        );
        // Enter on a directory is not arbitrary file opening.
        assert!(keys
            .apply(&rows, Nav::Enter, &|p| expanded.contains(p))
            .is_none());
        keys.apply(&rows, Nav::Left, &|p| expanded.contains(p));
        assert_eq!(keys.selected_path(&rows), Some(Path::new("src")));
        assert_eq!(
            keys.apply(&rows, Nav::Left, &|p| expanded.contains(p)),
            Some(ExplorerAction::Collapse("src".into()))
        );
        rows.drain(1..3);
        expanded.clear();
        keys.reconcile(&rows);
        keys.apply(&rows, Nav::Down, &|p| expanded.contains(p));
        assert_eq!(keys.selected_path(&rows), Some(Path::new("README")));
        keys.apply(&rows, Nav::Down, &|p| expanded.contains(p));
        assert_eq!(keys.selected_index(&rows), Some(1)); // never wrap
        assert_eq!(
            keys.apply(&rows, Nav::Enter, &|p| expanded.contains(p)),
            Some(ExplorerAction::Open("README".into()))
        );
        keys.apply(&rows, Nav::Home, &|p| expanded.contains(p));
        keys.apply(&rows, Nav::Up, &|p| expanded.contains(p));
        assert_eq!(keys.selected_index(&rows), Some(0));
    }

    #[test]
    fn selection_identity_survives_splice_sort_and_collapsed_ancestor_but_not_root_switch() {
        let (_tmp, root) = scope();
        let (_tmp2, other) = scope();
        let c = egui::Context::default();
        let mut keys = ExplorerKeys::default();
        keys.bind_root(&c, Some(&root));
        let mut rows = vec![
            row("a", true, 0),
            row("a/dir", true, 1),
            row("a/dir/é.rs", false, 2),
            row("b", false, 0),
        ];
        assert!(keys.pointer_select(&c, &rows, 2));
        assert_eq!(keys.selected_path(&rows), Some(Path::new("a/dir/é.rs")));
        rows.insert(0, row("another", false, 0));
        assert!(keys.selected_index(&rows).is_none()); // old numeric row refuses
        keys.reconcile(&rows);
        assert_eq!(keys.selected_index(&rows), Some(3));
        rows.remove(3); // collapsed inner directory
        keys.reconcile(&rows);
        assert_eq!(keys.selected_path(&rows), Some(Path::new("a/dir")));
        rows.remove(2); // collapsed outer directory
        keys.reconcile(&rows);
        assert_eq!(keys.selected_path(&rows), Some(Path::new("a")));
        rows.remove(1); // deleted top-level resource, no arbitrary fallback
        keys.reconcile(&rows);
        assert!(keys.selected_index(&rows).is_none());
        assert!(keys.pointer_select(&c, &rows, 0));
        keys.bind_root(&c, Some(&other));
        assert!(keys.selected_path(&rows).is_none());
        assert!(!c.memory(|m| m.has_focus(ExplorerKeys::focus_id())));
    }

    #[test]
    fn actual_egui_focus_routes_owned_keys_only_and_file_handoff_drops_old_input() {
        let (_tmp, root) = scope();
        let ctx = egui::Context::default();
        let mut keys = ExplorerKeys::default();
        let rows = vec![row("src", true, 0), row("code.rs", false, 0)];
        focus_tree(&ctx, &mut keys, &root, &rows);
        let _ = ctx.run(
            egui::RawInput {
                events: vec![key(Key::ArrowDown, false)],
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    keys.register(ui);
                    assert!(keys.route(ctx, &rows, |_| false).is_none());
                    assert_eq!(keys.selected_index(&rows), Some(1));
                    assert!(ctx.input(|i| i.events.is_empty()));
                    let _ = ui.button("another focusable widget");
                });
            },
        );
        assert!(keys.focused(&ctx)); // real focus persists across arrow pass
        let mut text = "canonical new file".to_owned();
        let _ = ctx.run(
            egui::RawInput {
                events: vec![
                    key(Key::Enter, true),
                    key(Key::Enter, false),
                    Event::Text("old focus".into()),
                    Event::Paste("late paste".into()),
                ],
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    keys.register(ui);
                    assert_eq!(
                        keys.route(ctx, &rows, |_| false),
                        Some(ExplorerAction::Open("code.rs".into()))
                    );
                    assert_eq!(ctx.input(|i| i.events.len()), 2);
                    fence_editor_handoff(ctx);
                    assert!(ctx.input(|i| i.events.is_empty()));
                    keys.blur(ctx);
                    let id = Id::new("actual opened editor");
                    ctx.memory_mut(|m| m.request_focus(id));
                    egui::TextEdit::multiline(&mut text).id(id).show(ui);
                    assert!(!keys.focused(ctx));
                });
            },
        );
        assert_eq!(text, "canonical new file");
        // Different real focus: don't consume the editor's navigation keys.
        let _ = ctx.run(
            egui::RawInput {
                events: vec![key(Key::Home, false)],
                ..Default::default()
            },
            |ctx| {
                assert!(keys.route(ctx, &rows, |_| false).is_none());
                assert_eq!(ctx.input(|i| i.events.len()), 1);
            },
        );
    }

    #[test]
    fn bounded_repeat_batches_and_ambiguous_pointer_never_open_the_wrong_row() {
        let (_tmp, root) = scope();
        let c = egui::Context::default();
        let mut keys = ExplorerKeys::default();
        let rows = (0..80)
            .map(|i| row(&format!("file{i}.txt"), false, 0))
            .collect::<Vec<_>>();
        focus_tree(&c, &mut keys, &root, &rows);
        let _ = c.run(
            egui::RawInput {
                events: (0..80).map(|_| key(Key::ArrowDown, true)).collect(),
                ..Default::default()
            },
            |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    keys.register(ui);
                    assert!(keys.route(c, &rows, |_| false).is_none());
                    assert_eq!(keys.selected_index(&rows), Some(MAX_KEYS));
                    assert!(c.input(|i| i.events.is_empty()));
                });
            },
        );
        let _ = c.run(
            egui::RawInput {
                events: vec![
                    Event::PointerButton {
                        pos: egui::pos2(6., 6.),
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                    },
                    key(Key::Enter, false),
                ],
                ..Default::default()
            },
            |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    keys.register(ui);
                    assert!(keys.route(c, &rows, |_| false).is_none());
                    assert_eq!(keys.selected_index(&rows), Some(MAX_KEYS));
                    assert!(c.input(|i| i
                        .events
                        .iter()
                        .any(|e| matches!(e, Event::PointerButton { .. }))));
                });
            },
        );
    }

    #[test]
    fn minimal_reveal_uses_the_existing_windowed_scroll_area() {
        assert_eq!(nearest_offset(3, 100, 3., 100., 50.), None);
        assert_eq!(nearest_offset(0, 100, 3., 100., 50.), Some(0.));
        assert_eq!(nearest_offset(6, 100, 3., 100., 50.), Some(72.));
        let (_tmp, root) = scope();
        let c = egui::Context::default();
        let mut keys = ExplorerKeys::default();
        let rows = (0..10000)
            .map(|i| row(&format!("file{i}"), false, 0))
            .collect::<Vec<_>>();
        focus_tree(&c, &mut keys, &root, &rows);
        let _ = c.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(350., 220.),
                )),
                events: vec![key(Key::End, false)],
                ..Default::default()
            },
            |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    keys.register(ui);
                    assert!(keys.route(c, &rows, |_| false).is_none());
                    assert_eq!(keys.selected_index(&rows), Some(rows.len() - 1));
                    let offset = keys.take_reveal_offset(ui, &rows).expect("reveal last row");
                    let mut painted = 0;
                    egui::ScrollArea::vertical()
                        .id_salt("tree")
                        .vertical_scroll_offset(offset)
                        .show_rows(ui, ROW_HEIGHT, rows.len(), |ui, range| {
                            assert!(range.contains(&(rows.len() - 1)));
                            painted = range.len();
                            for _ in range {
                                ui.allocate_exact_size(
                                    egui::vec2(ui.available_width(), ROW_HEIGHT),
                                    egui::Sense::hover(),
                                );
                            }
                        });
                    assert!(painted < 20);
                });
            },
        );
    }
}
