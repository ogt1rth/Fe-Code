//! Shared Quick Access document-symbol provider. Adapted from pinned Code-OSS
//! editor/contrib/quickAccess/browser/gotoSymbolQuickAccess.ts and
//! workbench/contrib/codeEditor/browser/quickaccess/gotoSymbolQuickAccess.ts.
//! Copyright (c) Microsoft Corporation. MIT; docs/parity/CODE-OSS-LICENSE.txt.
//! Uses Outline's existing selected-document parse; no new worker, disk lookup,
//! project execution, LSP request, or second copy of source content.
use super::{
    group_workspace::{DocumentStamp, ViewToken},
    outline_ui::{self, OutlinePanel},
    quick_input,
};
use eframe::egui::{self, Id, Ui};
use fe_buffer::Document;
use fe_outline::{Outline, Status, Symbol, SymbolId};
use fe_syntax::Language;
use std::{
    cmp::Reverse,
    path::{Path, PathBuf},
};

const MAX_QUERY_SCALARS: usize = 128;
const MAX_QUERY_BYTES: usize = MAX_QUERY_SCALARS * 4 + 1;
const MAX_SCORE_CELLS: usize = 4 * 1024 * 1024;

/// The caller provides the actual selected canonical copy and view. For a
/// grouped editor this token must be obtained from GroupWorkspace, and the
/// caller verifies token_is_current(..., true) again before applying a pick.
#[derive(Clone, Copy)]
pub struct Current<'a> {
    pub copy: u64,
    pub widget: Id,
    pub group: Option<ViewToken>,
    pub path: &'a Path,
    pub doc: &'a Document,
}
impl Current<'_> {
    fn valid(self) -> bool {
        if self.path.as_os_str().is_empty() {
            return false;
        }
        match self.group {
            Some(token) => {
                token.document_id == self.copy
                    && token.stamp == DocumentStamp::capture(self.doc)
                    && self.widget == Id::new(("editor-group-view", token.view.get()))
            }
            None => self.widget == Id::new(("editor", self.copy)),
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
struct Origin {
    copy: u64,
    widget: Id,
    group: Option<ViewToken>,
    path: PathBuf,
    stamp: DocumentStamp,
}
impl Origin {
    fn capture(current: Current<'_>) -> Option<Self> {
        current.valid().then(|| Self {
            copy: current.copy,
            widget: current.widget,
            group: current.group,
            path: current.path.into(),
            stamp: DocumentStamp::capture(current.doc),
        })
    }
    fn matches(&self, current: Current<'_>) -> bool {
        current.valid()
            && self.copy == current.copy
            && self.widget == current.widget
            && self.group == current.group
            && self.path == current.path
            && self.stamp == DocumentStamp::capture(current.doc)
    }
}

/// A result is an intent, never a stored raw offset to apply after an editor
/// switch. Both the complete raw query and the exact parsed ticket must remain
/// current at acceptance.
#[derive(Clone, Debug)]
pub struct Pick {
    origin: Origin,
    raw_query: String,
    ticket: u64,
    id: SymbolId,
}
impl Pick {
    pub fn resolve(
        &self,
        current: Current<'_>,
        raw_query: &str,
        panel: &OutlinePanel,
    ) -> Option<(usize, usize)> {
        if raw_query != self.raw_query || !self.origin.matches(current) {
            return None;
        }
        let (ticket, outline) = panel.current_outline(current.path, current.doc)?;
        if ticket != self.ticket {
            return None;
        }
        let range = outline.navigation(
            self.id,
            current.path,
            Language::from_path(current.path),
            current.doc,
        )?;
        // Pinned gotoSymbolQuickAccess collapses selectionRange to its
        // start (the Outline sidebar separately selects the identifier).
        let at = current.doc.byte_to_char(range.start).ok()?;
        Some((at, at))
    }
}

#[derive(Clone, Copy, Debug)]
struct Row {
    id: SymbolId,
    score: u64,
    source_index: usize,
}

fn charge_score(
    target: &str,
    query: &str,
    remaining: &mut usize,
    limited: &mut bool,
) -> Option<u64> {
    // fe-quickopen bounds its own per-item DP. Also cap the aggregate work
    // across a real Outline result, including multiword container checks.
    let charge = target.chars().count().saturating_mul(query.chars().count());
    if charge > *remaining {
        *limited = true;
        return None;
    }
    *remaining -= charge;
    fe_quickopen::score_fuzzy(target, query, true).map(|m| m.score)
}
fn score_rows(outline: &Outline, needle: &str) -> (Vec<Row>, bool) {
    let mut rows = Vec::with_capacity(outline.symbols().len());
    let mut remaining = MAX_SCORE_CELLS;
    let mut limited = false;
    let first = needle.split_whitespace().next().unwrap_or_default();
    let rest = needle.strip_prefix(first).unwrap_or_default().trim();
    for (source_index, symbol) in outline.symbols().iter().enumerate() {
        let score = if needle.is_empty() {
            Some(0)
        } else {
            // First try the whole query against the actual name, as the
            // upstream provider does (names can themselves contain spaces).
            // Otherwise allow a first-piece symbol + nearest real container.
            let whole = charge_score(&symbol.name, needle, &mut remaining, &mut limited);
            if whole.is_none() && !rest.is_empty() && !limited {
                let parent = symbol.parent.and_then(|p| outline.symbol(p));
                charge_score(&symbol.name, first, &mut remaining, &mut limited).and_then(|score| {
                    parent.and_then(|p| {
                        charge_score(&p.name, rest, &mut remaining, &mut limited)
                            .map(|parent_score| score.saturating_add(parent_score))
                    })
                })
            } else {
                whole
            }
        };
        if let Some(score) = score {
            rows.push(Row {
                id: symbol.id,
                score,
                source_index,
            });
        }
        if limited {
            break;
        }
    }
    // Code-OSS compareByScore: score descending, source position ascending.
    // An empty query therefore remains in the real parse's document order.
    rows.sort_unstable_by_key(|r| (Reverse(r.score), r.source_index));
    (rows, limited)
}

#[derive(Default)]
pub struct SymbolQuick {
    origin: Option<Origin>,
    raw_query: String,
    ticket: Option<u64>,
    rows: Vec<Row>,
    score_limited: bool,
}
impl SymbolQuick {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Resolve only an intent from this picker state's current displayed
    /// catalog and raw query. The caller still owns the actual active-view
    /// token verification, focus and selection handoff.
    pub fn resolve(
        &self,
        pick: &Pick,
        current: Current<'_>,
        raw_query: &str,
        panel: &OutlinePanel,
    ) -> Option<(usize, usize)> {
        if self.origin.as_ref() != Some(&pick.origin)
            || self.raw_query != raw_query
            || self.ticket != Some(pick.ticket)
            || !self.rows.iter().any(|row| row.id == pick.id)
        {
            return None;
        }
        pick.resolve(current, raw_query, panel)
    }

    /// Paint only the provider results inside the existing Quick Access
    /// window. Its shared input, focus and provider routing stay in App.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        panel: &mut OutlinePanel,
        current: Option<Current<'_>>,
        query: &str,
        selection_row: &mut usize,
        enter: bool,
    ) -> Option<Pick> {
        let quick = super::chrome::paint_palette(ui.ctx()).quick;
        let Some(current) = current.filter(|source| source.valid()) else {
            self.clear();
            *selection_row = 0;
            quick_input::empty(ui, "Open a named text editor to find document symbols.", quick);
            return None;
        };
        let Some(stripped) = query.strip_prefix('@') else {
            self.clear();
            return None;
        };
        if query.len() > MAX_QUERY_BYTES || stripped.chars().count() > MAX_QUERY_SCALARS {
            self.clear();
            *selection_row = 0;
            quick_input::empty(ui, "Symbol query is limited to 128 characters; refine the query.", quick);
            return None;
        }
        let needle = stripped.trim();
        if needle.starts_with(':') {
            // Do not pretend to implement upstream @: kind grouping.
            self.clear();
            *selection_row = 0;
            ui.weak(
                "Grouped @: symbol categories are not supported yet. Use @ followed by a name.",
            );
            return None;
        }
        let changed_origin = self
            .origin
            .as_ref()
            .is_none_or(|origin| !origin.matches(current));
        if changed_origin {
            self.clear();
            self.origin = Origin::capture(current);
            *selection_row = 0;
        }
        panel.refresh(ui.ctx(), current.path, current.doc);
        let Some((ticket, outline)) = panel.current_outline(current.path, current.doc) else {
            self.rows.clear();
            self.ticket = None;
            *selection_row = 0;
            quick_input::empty(ui, panel.waiting_message(), quick);
            return None;
        };
        match outline.status() {
            Status::Unsupported => {
                self.rows.clear();
                self.ticket = None;
                quick_input::empty(ui, "Document symbols are not supported for this language.", quick);
                return None;
            }
            Status::Cancelled | Status::Unavailable => {
                self.rows.clear();
                self.ticket = None;
                quick_input::empty(ui, "Document symbols are unavailable.", quick);
                return None;
            }
            Status::Limited(limit) => {
                ui.weak(outline_ui::limit_label(limit));
            }
            Status::RecoveredSyntax => {
                ui.weak("Syntax recovery: some symbols may be missing.");
            }
            Status::Complete => {}
        }
        let rebuilt = changed_origin || self.ticket != Some(ticket) || self.raw_query != query;
        if rebuilt {
            self.raw_query = query.into();
            self.ticket = Some(ticket);
            (self.rows, self.score_limited) = score_rows(outline, needle);
            *selection_row = 0;
        }
        if self.score_limited {
            ui.weak(
                "Symbol search work limit reached. Refine the query to check remaining symbols.",
            );
        }
        if self.rows.is_empty() {
            ui.weak(if outline.symbols().is_empty() {
                "No editor symbols"
            } else {
                "No matching editor symbols"
            });
            return None;
        }
        let down = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown));
        let up = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp));
        if down {
            *selection_row = selection_row.saturating_add(1);
        }
        if up {
            *selection_row = selection_row.saturating_sub(1);
        }
        *selection_row = (*selection_row).min(self.rows.len() - 1);
        // Never accept a row from a frame whose origin, query or backing tree
        // changed. Wait until the new results actually had a chance to render.
        let can_accept = !rebuilt;
        let mut clicked = None;
        let paint = super::chrome::paint_palette(ui.ctx());
        let rows = &self.rows;
        quick_input::virtual_list(
            ui,
            "document-symbol-results",
            rows.len(),
            (down || up).then_some(*selection_row),
            |ui, range| {
                for i in range {
                    let Some(symbol) = outline.symbol(rows[i].id) else {
                        continue;
                    };
                    let parent = symbol.parent.and_then(|p| outline.symbol(p));
                    let response = row(ui, symbol, parent, needle, *selection_row == i, paint);
                    if response.clicked() && can_accept {
                        clicked = Some(rows[i].id);
                    }
                }
            },
        );
        let id =
            clicked.or_else(|| (enter && can_accept).then_some(self.rows[*selection_row].id))?;
        Some(Pick {
            origin: self.origin.as_ref()?.clone(),
            raw_query: self.raw_query.clone(),
            ticket,
            id,
        })
    }
}

fn row(
    ui: &mut Ui,
    symbol: &Symbol,
    parent: Option<&Symbol>,
    needle: &str,
    selected: bool,
    paint: super::theme_ui::PaintPalette,
) -> egui::Response {
    let detail = parent.map_or_else(
        || symbol.kind.name().to_owned(),
        |p| format!("{} · {}", symbol.kind.name(), p.name),
    );
    let matched = if needle.is_empty() {
        vec![]
    } else {
        fe_quickopen::score_fuzzy(&symbol.name, needle, true)
            .or_else(|| fe_quickopen::score_fuzzy(&symbol.name, needle.split_whitespace().next().unwrap_or_default(), true))
            .map_or_else(Vec::new, |m| m.ranges)
    };
    ui.push_id(symbol.id, |ui| {
        quick_input::row(ui, quick_input::Row {
            label: &symbol.name,
            detail: &detail,
            icon: Some(outline_ui::icon_name(symbol.kind)),
            icon_color: Some(outline_ui::icon_color(symbol.kind, ui.visuals().dark_mode, paint.fg)),
            file: None,
            shortcut: "",
            matches: &matched,
        }, paint.quick, selected).on_hover_text(format!("{} · {detail}", symbol.name))
    }).inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn current<'a>(copy: u64, path: &'a Path, doc: &'a Document) -> Current<'a> {
        Current {
            copy,
            widget: Id::new(("editor", copy)),
            group: None,
            path,
            doc,
        }
    }
    fn workbench_context() -> egui::Context {
        let ctx = egui::Context::default();
        crate::workbench_icons::install(&ctx, egui::FontDefinitions::default());
        ctx
    }
    fn wait(panel: &mut OutlinePanel, ctx: &egui::Context, doc: &Document, path: &Path) {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            panel.refresh(ctx, path, doc);
            if panel.current_outline(path, doc).is_some() {
                break;
            }
            assert!(
                Instant::now() < until,
                "actual outline worker didn't complete"
            );
            std::thread::sleep(Duration::from_millis(3));
        }
    }
    fn frame(
        ctx: &egui::Context,
        quick: &mut SymbolQuick,
        panel: &mut OutlinePanel,
        source: Option<Current<'_>>,
        query: &str,
        selected: &mut usize,
        enter: bool,
    ) -> Option<Pick> {
        let mut picked = None;
        let _ = ctx.run(egui::RawInput::default(), |c| {
            egui::CentralPanel::default().show(c, |ui| {
                picked = quick.show(ui, panel, source, query, selected, enter);
            });
        });
        picked
    }
    #[test]
    fn actual_shared_worker_source_order_scoring_duplicate_containers_and_unicode_acceptance() {
        let c = workbench_context();
        let mut panel = OutlinePanel::default();
        let mut quick = SymbolQuick::default();
        let doc = Document::from(
            "// 🦀\nmod left { fn target() {} } mod right { fn target() {} }\nfn café() {}",
        );
        let path = Path::new("main.rs");
        wait(&mut panel, &c, &doc, path);
        let (ticket, outline) = panel.current_outline(path, &doc).unwrap();
        let source = current(9, path, &doc);
        let expected = outline.symbols().iter().map(|s| s.id).collect::<Vec<_>>();
        let mut selected = 0;
        assert!(frame(
            &c,
            &mut quick,
            &mut panel,
            Some(source),
            "@",
            &mut selected,
            true
        )
        .is_none());
        assert_eq!(
            quick.rows.iter().map(|row| row.id).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(panel.current_outline(path, &doc).unwrap().0, ticket);
        assert!(frame(
            &c,
            &mut quick,
            &mut panel,
            Some(source),
            "@tar right",
            &mut selected,
            true
        )
        .is_none());
        let pick = frame(
            &c,
            &mut quick,
            &mut panel,
            Some(source),
            "@tar right",
            &mut selected,
            true,
        )
        .unwrap();
        let range = quick.resolve(&pick, source, "@tar right", &panel).unwrap();
        let text = doc.to_string();
        let target_b = text.rfind("target").unwrap();
        assert_eq!(
            range,
            (
                doc.byte_to_char(target_b).unwrap(),
                doc.byte_to_char(target_b).unwrap()
            )
        );
        assert_eq!(panel.current_outline(path, &doc).unwrap().0, ticket);
        assert!(frame(
            &c,
            &mut quick,
            &mut panel,
            Some(source),
            "@café",
            &mut selected,
            true
        )
        .is_none());
        let pick = frame(
            &c,
            &mut quick,
            &mut panel,
            Some(source),
            "@café",
            &mut selected,
            true,
        )
        .unwrap();
        let at = text.find("café").unwrap();
        assert_eq!(
            quick.resolve(&pick, source, "@café", &panel),
            Some((doc.byte_to_char(at).unwrap(), doc.byte_to_char(at).unwrap()))
        );
        assert!(quick.resolve(&pick, source, "@target", &panel).is_none());
        assert!(frame(
            &c,
            &mut quick,
            &mut panel,
            Some(source),
            "@:function",
            &mut selected,
            true
        )
        .is_none());
        assert!(quick.rows.is_empty());
        assert!(quick.resolve(&pick, source, "@café", &panel).is_none());
    }

    #[test]
    fn exact_copy_instance_path_epoch_query_and_group_view_guard() {
        use fe_editor_groups::{Direction, EditorGroups, OpenOptions, SplitMode};
        let c = workbench_context();
        let mut panel = OutlinePanel::default();
        let mut quick = SymbolQuick::default();
        let mut doc = Document::from("fn target() {}");
        let path = Path::new("/synthetic/same.rs");
        let mut groups = EditorGroups::new();
        let root = groups.active_group();
        let opened = groups
            .open_file(root, path, OpenOptions::default())
            .unwrap();
        let right = groups
            .split(root, Direction::Right, SplitMode::ActiveTab)
            .unwrap()
            .group;
        let view_b = groups.group(right).unwrap().active().unwrap();
        let stamp = DocumentStamp::capture(&doc);
        let a = ViewToken {
            view: opened.tab,
            working_copy: opened.working_copy,
            document_id: 42,
            stamp,
            generation: 1,
        };
        let b = ViewToken { view: view_b, ..a };
        wait(&mut panel, &c, &doc, path);
        let old = Current {
            copy: 42,
            widget: Id::new(("editor-group-view", a.view.get())),
            group: Some(a),
            path,
            doc: &doc,
        };
        let sibling = Current {
            widget: Id::new(("editor-group-view", b.view.get())),
            group: Some(b),
            ..old
        };
        let mut selected = 0;
        frame(
            &c,
            &mut quick,
            &mut panel,
            Some(old),
            "@target",
            &mut selected,
            false,
        );
        let pick = frame(
            &c,
            &mut quick,
            &mut panel,
            Some(old),
            "@target",
            &mut selected,
            true,
        )
        .unwrap();
        assert_eq!(quick.resolve(&pick, old, "@target", &panel), Some((3, 3)));
        assert!(pick.resolve(sibling, "@target", &panel).is_none());
        assert!(pick
            .resolve(
                Current {
                    group: Some(ViewToken { generation: 2, ..a }),
                    ..old
                },
                "@target",
                &panel
            )
            .is_none());
        assert!(pick
            .resolve(
                Current {
                    path: Path::new("/synthetic/moved.rs"),
                    ..old
                },
                "@target",
                &panel
            )
            .is_none());
        assert!(pick
            .resolve(current(99, path, &doc), "@target", &panel)
            .is_none());
        let replacement = Document::from("fn target() {}");
        let replacement_token = ViewToken {
            stamp: DocumentStamp::capture(&replacement),
            ..a
        };
        assert!(pick
            .resolve(
                Current {
                    doc: &replacement,
                    group: Some(replacement_token),
                    ..old
                },
                "@target",
                &panel
            )
            .is_none());
        assert!(pick.resolve(old, "@another", &panel).is_none());
        doc.replace_bytes(3..9, "edited").unwrap();
        let edited_token = ViewToken {
            stamp: DocumentStamp::capture(&doc),
            ..a
        };
        let fresh = Current {
            copy: 42,
            widget: Id::new(("editor-group-view", a.view.get())),
            group: Some(edited_token),
            path,
            doc: &doc,
        };
        assert!(pick.resolve(fresh, "@target", &panel).is_none());
    }

    #[test]
    fn unsupported_empty_and_query_limits_never_make_a_pick() {
        let c = workbench_context();
        let mut quick = SymbolQuick::default();
        let mut panel = OutlinePanel::default();
        let mut selected = 0;
        for (name, source) in [("x.txt", "fn pretend() {}"), ("empty.rs", "// nothing")] {
            let path = Path::new(name);
            let doc = Document::from(source);
            wait(&mut panel, &c, &doc, path);
            assert!(frame(
                &c,
                &mut quick,
                &mut panel,
                Some(current(1, path, &doc)),
                "@",
                &mut selected,
                true
            )
            .is_none());
            assert!(quick.rows.is_empty());
        }
        let doc = Document::from("fn valid() {}");
        let path = Path::new("valid.rs");
        let excessive = format!("@{}", "x".repeat(MAX_QUERY_SCALARS + 1));
        assert!(frame(
            &c,
            &mut quick,
            &mut panel,
            Some(current(1, path, &doc)),
            &excessive,
            &mut selected,
            true
        )
        .is_none());
        assert!(quick.rows.is_empty());
        let mut remaining = 3;
        let mut limited = false;
        assert!(charge_score("abc", "ab", &mut remaining, &mut limited).is_none());
        assert!(limited);
        assert_eq!(remaining, 3);
    }
}
