//! Native editor Find widget derived from Code OSS findWidget.ts/css,
//! connected to bounded fe-find operations and the current editor model only.

use super::{
    model::{Tab, MAX},
    workbench_icons,
};
use eframe::egui::{self, Color32, Id, RichText, Sense, Stroke, Ui};
use fe_find::{Edit, FindResults, Finder, Match, Options};
use std::ops::Range;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
    Arc,
};
use std::time::Duration;

const FG: Color32 = Color32::from_rgb(0xbf, 0xbf, 0xbf);
const DIM: Color32 = Color32::from_rgb(0x8c, 0x8c, 0x8c);
const WIDGET_BG: Color32 = Color32::from_rgb(0x20, 0x21, 0x22);
const BORDER: Color32 = Color32::from_rgb(0x2a, 0x2b, 0x2c);
const ACTIVE: Color32 = Color32::from_rgb(0x4a, 0x6b, 0x78);
const ERROR: Color32 = Color32::from_rgb(0xe7, 0x88, 0x82);
// fe-buffer currently retains 16 MiB of removed+inserted bytes.
// Refuse larger editor splices rather than silently resetting undo history.
const UNDO_BUDGET: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub struct FindPanel {
    pub query: String,
    pub replacement: String,
    pub options: Options,
    visible: bool,
    replacing: bool,
    focus_search: bool,
    cache: Option<Cached>,
    pending: Option<Pending>,
    notice: Option<(String, bool)>,
}

#[derive(Clone, PartialEq, Eq)]
struct Key {
    tab_id: u64,
    instance: u64,
    revision: u64,
    epoch: u64,
    query: String,
    options: Options,
}

struct Cached {
    key: Key,
    result: Result<FindResults, String>,
}

struct Pending {
    key: Key,
    result: Receiver<Result<FindResults, String>>,
    cancel: Arc<AtomicBool>,
}
impl Pending {
    fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone, Copy)]
enum Intent {
    Previous,
    Next,
    Replace,
    ReplaceAll,
}

impl FindPanel {
    pub fn open(&mut self, replace: bool) {
        self.visible = true;
        self.replacing = replace;
        self.focus_search = true;
        self.notice = None;
    }

    pub fn close(&mut self) {
        self.visible = false;
        self.focus_search = false;
        self.notice = None;
        // Retain query/options like the upstream widget, while asking the
        // existing worker to stop without launching another concurrently.
        if let Some(pending) = &self.pending {
            pending.stop();
        }
    }

    pub fn is_open(&self) -> bool {
        self.visible
    }

    fn key(&self, tab: &Tab) -> Key {
        Key {
            tab_id: tab.id,
            instance: tab.model.doc.instance_id(),
            revision: tab.model.doc.revision(),
            epoch: tab.model.doc.change_epoch(),
            query: self.query.clone(),
            options: self.options,
        }
    }

    /// At most one background count is live. Old results are discarded
    /// by tab/model identity, revision, epoch, query and options. Capture
    /// only an immutable rope root on the UI thread; flatten it on demand
    /// within the cancellable background worker.
    fn refresh_count(&mut self, ui: &Ui, tab: &Tab) {
        let key = self.key(tab);
        if let Some(pending) = self.pending.take() {
            if pending.key != key {
                pending.stop();
            }
            match pending.result.try_recv() {
                Ok(result) => {
                    if pending.key == key && !pending.cancelled() {
                        self.cache = Some(Cached {
                            key: pending.key.clone(),
                            result,
                        });
                    }
                }
                Err(TryRecvError::Empty) => self.pending = Some(pending),
                Err(TryRecvError::Disconnected) => {
                    if pending.key == key && !pending.cancelled() {
                        self.cache = Some(Cached {
                            key: pending.key.clone(),
                            result: Err("Find worker stopped.".into()),
                        });
                    }
                }
            }
        }
        if self.query.is_empty() {
            self.cache = None;
            return;
        }
        if self.cache.as_ref().is_some_and(|c| c.key == key) {
            return;
        }
        if self.pending.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(32));
            return;
        }
        if tab.model.doc.len_bytes() > fe_find::MAX_TEXT_BYTES {
            self.cache = Some(Cached {
                key,
                result: Err("Document exceeds the current Find size limit.".into()),
            });
            return;
        }
        let source = tab.model.doc.snapshot();
        let len = tab.model.doc.len_bytes();
        let worker_key = key.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let (send, receive) = mpsc::sync_channel(1);
        let spawn = std::thread::Builder::new()
            .name("fe-find".into())
            .spawn(move || {
                let result = count_snapshot(&source, len, &worker_key, &worker_cancel);
                let _ = send.send(result);
            });
        match spawn {
            Ok(_) => {
                self.pending = Some(Pending {
                    key,
                    result: receive,
                    cancel,
                });
                ui.ctx().request_repaint_after(Duration::from_millis(32));
            }
            Err(err) => {
                self.cache = Some(Cached {
                    key,
                    result: Err(format!("Find worker: {err}")),
                })
            }
        }
    }

    fn cached(&self, tab: &Tab) -> Option<&Result<FindResults, String>> {
        let key = self.key(tab);
        self.cache
            .as_ref()
            .filter(|c| c.key == key)
            .map(|c| &c.result)
    }

    fn count_text(&self, tab: &Tab, selection: (usize, usize)) -> String {
        if self.query.is_empty() {
            return String::new();
        }
        match self.cached(tab) {
            None => "Searching…".into(),
            Some(Err(_)) => "Invalid search".into(),
            Some(Ok(results)) if results.matches.is_empty() => "No results".into(),
            Some(Ok(results)) => {
                let (lo, hi) = (selection.0.min(selection.1), selection.0.max(selection.1));
                let i = results.matches.partition_point(|m| m.chars.start < lo);
                let current = results.matches.get(i).filter(|m| m.chars == (lo..hi)).map(|_| i);
                let suffix = if results.truncated { "+" } else { "" };
                match current {
                    Some(index) => format!("{} of {}{suffix}", index + 1, results.matches.len()),
                    None => format!("{}{suffix} matches", results.matches.len()),
                }
            }
        }
    }

    /// Render the native Find widget, returning a real scalar selection for
    /// the editor to reveal. Typing and toggling settings request a count;
    /// only explicit replace actions change the editor buffer.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        tab: &mut Tab,
        selection: (usize, usize),
    ) -> Option<(usize, usize)> {
        if !self.visible {
            return None;
        }
        self.refresh_count(ui, tab);
        let mut action = None;
        let old_query = self.query.clone();
        let old_options = self.options;
        let count = self.count_text(tab, selection);
        let input_width = (ui.available_width().min(530.0) - 300.0).max(80.0);
        let widget_width = ui.available_width().min(530.0);
        let inset = (ui.available_width() - widget_width).max(0.0);
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        let back = ui.input(|i| i.modifiers.shift);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(inset);
            egui::Frame::none()
                .fill(WIDGET_BG)
                .stroke(Stroke::new(1.0, BORDER))
                .rounding(5.0)
                .inner_margin(egui::Margin::symmetric(5.0, 4.0))
                .show(ui, |ui| {
                    ui.set_max_width((widget_width - 10.0).max(1.0));
                    ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
                    ui.horizontal_wrapped(|ui| {
                        let expand = if self.replacing {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        };
                        if button(ui, expand, "Toggle Replace", false, true) {
                            self.replacing = !self.replacing;
                        }
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut self.query)
                                .id(Id::new("fe-find-query"))
                                .font(egui::TextStyle::Body)
                                .hint_text("Find")
                                .char_limit(fe_find::MAX_PATTERN_BYTES)
                                .desired_width(input_width.min(ui.available_width().max(30.0))),
                        );
                        if self.focus_search {
                            r.request_focus();
                            self.focus_search = false;
                        }
                        if enter && (r.has_focus() || r.lost_focus()) && !self.query.is_empty() {
                            action = Some(if back { Intent::Previous } else { Intent::Next });
                            r.request_focus();
                        }
                        if button(
                            ui,
                            "case-sensitive",
                            "Match Case",
                            self.options.match_case,
                            true,
                        ) {
                            self.options.match_case = !self.options.match_case;
                        }
                        if button(
                            ui,
                            "whole-word",
                            "Match Whole Word",
                            self.options.whole_word,
                            true,
                        ) {
                            self.options.whole_word = !self.options.whole_word;
                        }
                        if button(
                            ui,
                            "regex",
                            "Use Regular Expression",
                            self.options.regex,
                            true,
                        ) {
                            self.options.regex = !self.options.regex;
                        }
                        if !count.is_empty() {
                            ui.label(RichText::new(&count).size(12.0).color(count_color(&count)));
                        }
                        let enabled = !self.query.is_empty();
                        if button(
                            ui,
                            "arrow-up",
                            "Previous Match (Shift+Enter)",
                            false,
                            enabled,
                        ) {
                            action = Some(Intent::Previous);
                        }
                        if button(ui, "arrow-down", "Next Match (Enter)", false, enabled) {
                            action = Some(Intent::Next);
                        }
                        if button(ui, "close", "Close Find", false, true) {
                            self.close();
                            action = None;
                        }
                    });
                    if self.visible && self.replacing {
                        ui.horizontal_wrapped(|ui| {
                            ui.add_space(25.0);
                            let r = ui.add(
                                egui::TextEdit::singleline(&mut self.replacement)
                                    .id(Id::new("fe-find-replacement"))
                                    .hint_text("Replace")
                                    .char_limit(fe_find::MAX_REPLACEMENT_BYTES)
                                    .desired_width(input_width.min(ui.available_width().max(30.0))),
                            );
                            let enabled = !self.query.is_empty();
                            if enter && r.has_focus() && enabled {
                                action = Some(Intent::Replace);
                            }
                            if button(ui, "replace", "Replace", false, enabled) {
                                action = Some(Intent::Replace);
                            }
                            if button(ui, "replace-all", "Replace All", false, enabled) {
                                action = Some(Intent::ReplaceAll);
                            }
                        });
                    }
                    if self.visible {
                        if let Some((message, error)) = &self.notice {
                            ui.label(RichText::new(message).size(12.0).color(if *error {
                                ERROR
                            } else {
                                DIM
                            }));
                        } else if let Some(Err(message)) = self.cached(tab) {
                            ui.label(RichText::new(message).size(12.0).color(ERROR));
                        }
                    }
                });
        });

        if self.query != old_query || self.options != old_options {
            self.notice = None;
            self.refresh_count(ui, tab);
        }
        let result = action
            .filter(|_| self.visible)
            .map(|act| self.perform(act, tab, selection));
        match result {
            Some(Ok(selection)) => {
                self.refresh_count(ui, tab);
                selection
            }
            Some(Err(message)) => {
                self.notice = Some((message, true));
                None
            }
            None => None,
        }
    }

    fn perform(
        &mut self,
        act: Intent,
        tab: &mut Tab,
        selection: (usize, usize),
    ) -> Result<Option<(usize, usize)>, String> {
        self.notice = None;
        let start = tab
            .model
            .doc
            .char_to_byte(selection.0.min(selection.1).min(tab.model.doc.len_chars()))
            .map_err(|e| e.to_string())?;
        let end = tab
            .model
            .doc
            .char_to_byte(selection.0.max(selection.1).min(tab.model.doc.len_chars()))
            .map_err(|e| e.to_string())?;
        let range = start..end;

        // Fully cached counts offer immediate navigation; a truncated count
        // falls back to the actual bounded matcher instead of pretending the
        // displayed prefix contains the document's complete search results.
        if matches!(act, Intent::Previous | Intent::Next) {
            if let Some(Ok(results)) = self
                .cached(tab)
                .filter(|r| r.as_ref().is_ok_and(|c| !c.truncated))
            {
                return Ok(navigate_cached(
                    &results.matches,
                    &range,
                    matches!(act, Intent::Previous),
                    self.options.wrap,
                )
                .map(|m| (m.chars.start, m.chars.end)));
            }
        }

        let finder = Finder::new(&self.query, self.options).map_err(|e| e.to_string())?;
        match act {
            Intent::Previous | Intent::Next => {
                let source = tab.model.all();
                let hit = if matches!(act, Intent::Previous) {
                    finder.find_previous(&source, start, Some(&range))
                } else {
                    finder.find_next(&source, end, Some(&range))
                }
                .map_err(|e| e.to_string())?;
                Ok(hit.map(|m| (m.chars.start, m.chars.end)))
            }
            Intent::Replace => {
                let source = tab.model.all();
                let Some(edit) = finder
                    .replace_one(&source, &range, &self.replacement)
                    .map_err(|e| e.to_string())?
                else {
                    let next = finder
                        .find_next(&source, start, None)
                        .map_err(|e| e.to_string())?;
                    return Ok(next.map(|m| (m.chars.start, m.chars.end)));
                };
                let after = edit.bytes.start + edit.replacement.len();
                let splice = build_splice(&source, std::slice::from_ref(&edit))?
                    .ok_or("No replace edit.")?;
                drop(source);
                let changed = apply_splice(tab, splice)?;
                self.notice = Some((
                    if changed {
                        "Replaced 1 match"
                    } else {
                        "Match already contains replacement"
                    }
                    .into(),
                    false,
                ));
                let source = tab.model.all();
                let skip = (!changed).then_some(&range);
                let next = finder.find_next(&source, after, skip);
                if let Ok(Some(hit)) = &next {
                    Ok(Some((hit.chars.start, hit.chars.end)))
                } else {
                    let pos = tab
                        .model
                        .doc
                        .byte_to_char(after)
                        .map_err(|e| e.to_string())?;
                    if let Err(err) = next {
                        self.notice = Some((
                            format!("Replacement handled; next match unavailable: {err}"),
                            true,
                        ));
                    }
                    Ok(Some((pos, pos)))
                }
            }
            Intent::ReplaceAll => {
                let source = tab.model.all();
                let plan = finder
                    .replace_all(&source, &self.replacement)
                    .map_err(|e| e.to_string())?;
                let Some(splice) = build_splice(&source, &plan.edits)? else {
                    self.notice = Some(("No matches".into(), false));
                    return Ok(None);
                };
                // Preserve a collapsed caret or the selection's orientation
                // while mapping original byte positions through sorted edits.
                let low = translate(start, &plan.edits, start == end);
                let high = translate(end, &plan.edits, true);
                drop(source);
                let changed = apply_splice(tab, splice)?;
                self.notice = Some((
                    if changed {
                        format!("Replaced {} matches", plan.match_count)
                    } else {
                        "Matches already contain replacement".into()
                    },
                    false,
                ));
                if !changed {
                    return Ok(Some(selection));
                }
                let a = tab.model.doc.byte_to_char(low).map_err(|e| e.to_string())?;
                let b = tab
                    .model
                    .doc
                    .byte_to_char(high)
                    .map_err(|e| e.to_string())?;
                Ok(Some(if selection.0 <= selection.1 {
                    (a, b)
                } else {
                    (b, a)
                }))
            }
        }
    }
}

fn count_snapshot(
    snapshot: &fe_buffer::Snapshot,
    bytes: usize,
    key: &Key,
    cancel: &AtomicBool,
) -> Result<FindResults, String> {
    let cancelled = || cancel.load(Ordering::Relaxed);
    let stopped = || fe_find::Error::Cancelled.to_string();
    if cancelled() {
        return Err(stopped());
    }
    // Compile first so an invalid query never materializes the document.
    let finder = Finder::new(&key.query, key.options).map_err(|err| err.to_string())?;
    if cancelled() {
        return Err(stopped());
    }
    let mut source = String::with_capacity(bytes);
    for chunk in snapshot.chunks() {
        if cancelled() {
            return Err(stopped());
        }
        source.push_str(chunk);
    }
    finder
        .find_all_cancellable(&source, cancelled)
        .map_err(|err| err.to_string())
}

fn count_color(count: &str) -> Color32 {
    if matches!(count, "No results" | "Invalid search") {
        ERROR
    } else {
        FG
    }
}

fn button(ui: &mut Ui, icon: &str, label: &str, active: bool, enabled: bool) -> bool {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(23.0, 23.0), Sense::hover());
    let response = ui
        .interact(
            rect,
            ui.make_persistent_id(("find-button", label)),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        )
        .on_hover_text(label);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    if active || enabled && response.hovered() {
        ui.painter()
            .rect_filled(rect, 4.0, if active { ACTIVE } else { BORDER });
    }
    if response.has_focus() {
        ui.painter()
            .rect_stroke(rect, 4.0, Stroke::new(1.0, ACTIVE));
    }
    workbench_icons::paint(
        ui,
        rect.center(),
        icon,
        16.0,
        if active {
            Color32::WHITE
        } else if enabled {
            FG
        } else {
            DIM
        },
    );
    enabled && response.clicked()
}

fn navigate_cached<'a>(
    matches: &'a [Match],
    current: &Range<usize>,
    previous: bool,
    wrap: bool,
) -> Option<&'a Match> {
    if previous {
        let n = matches.partition_point(|m| m.bytes.end <= current.start);
        let hit = n.checked_sub(1).and_then(|i| {
            if &matches[i].bytes == current {
                i.checked_sub(1).and_then(|j| matches.get(j))
            } else {
                matches.get(i)
            }
        });
        hit.or_else(|| wrap.then(|| matches.last()).flatten())
    } else {
        let i = matches.partition_point(|m| m.bytes.start < current.end);
        let index = i + usize::from(matches.get(i).is_some_and(|m| &m.bytes == current));
        matches.get(index).or_else(|| wrap.then(|| matches.first()).flatten())
    }
}

struct Splice {
    bytes: Range<usize>,
    text: String,
}

/// One enclosing edit preserves a single buffer undo step. Using only
/// the changed span avoids a second full replacement copy for small edits.
fn build_splice(source: &str, edits: &[Edit]) -> Result<Option<Splice>, String> {
    let Some(first) = edits.first() else {
        return Ok(None);
    };
    let last = edits.last().unwrap();
    if first.bytes.start > last.bytes.end || last.bytes.end > source.len() {
        return Err("Invalid replacement plan.".into());
    }
    let removed_span = first.bytes.start..last.bytes.end;
    let removed = removed_span.len();
    let mut inserted = removed;
    let mut prev = removed_span.start;
    for edit in edits {
        if edit.bytes.start < prev
            || edit.bytes.end < edit.bytes.start
            || !source.is_char_boundary(edit.bytes.start)
            || !source.is_char_boundary(edit.bytes.end)
        {
            return Err("Invalid replacement range.".into());
        }
        inserted = inserted
            .checked_sub(edit.bytes.len())
            .and_then(|n| n.checked_add(edit.replacement.len()))
            .ok_or("Replacement size overflow.")?;
        prev = edit.bytes.end;
    }
    if source
        .len()
        .saturating_sub(removed)
        .saturating_add(inserted)
        > MAX
    {
        return Err("Replacement result exceeds this editor's document limit.".into());
    }
    if removed.saturating_add(inserted) > UNDO_BUDGET {
        return Err("Replacement is too large for one undoable edit; narrow the search.".into());
    }
    let mut text = String::with_capacity(inserted);
    let mut cursor = removed_span.start;
    for edit in edits {
        text.push_str(&source[cursor..edit.bytes.start]);
        text.push_str(&edit.replacement);
        cursor = edit.bytes.end;
    }
    text.push_str(&source[cursor..removed_span.end]);
    Ok(Some(Splice {
        bytes: removed_span,
        text,
    }))
}

fn apply_splice(tab: &mut Tab, splice: Splice) -> Result<bool, String> {
    let changed = tab
        .model
        .doc
        .replace_bytes(splice.bytes, &splice.text)
        .map_err(|e| e.to_string())?;
    if changed {
        tab.model.sync_small_mirror();
    }
    Ok(changed)
}

/// Map an original byte point through ascending, nonoverlapping edits.
fn translate(position: usize, edits: &[Edit], right_affinity: bool) -> usize {
    let mut offset = 0isize;
    for edit in edits {
        if position < edit.bytes.start {
            break;
        }
        let new_start = edit.bytes.start.saturating_add_signed(offset);
        if position == edit.bytes.start && !right_affinity {
            return new_start;
        }
        if position < edit.bytes.end || (edit.bytes.is_empty() && position == edit.bytes.start) {
            return if right_affinity {
                new_start + edit.replacement.len()
            } else {
                new_start
            };
        }
        offset += edit.replacement.len() as isize - edit.bytes.len() as isize;
    }
    position.saturating_add_signed(offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fe_buffer::Document;

    fn tab(text: String) -> Tab {
        let mut tab = Tab::new(1);
        tab.model = super::super::model::Model::new(text);
        tab
    }

    #[test]
    fn find_count_workers_use_immutable_snapshots_and_reject_stale_epochs() {
        let original = format!("{}old old", "x\n".repeat(40_000));
        let mut tab = tab(original.clone());
        assert!(tab.model.is_virtualized());
        let mut panel = FindPanel {
            query: "old".into(),
            ..Default::default()
        };
        let key = panel.key(&tab);
        let snapshot = tab.model.doc.snapshot();
        let len = tab.model.doc.len_bytes();
        tab.model.doc.replace_bytes(len - 7..len, "new").unwrap();
        let cancel = AtomicBool::new(false);
        assert_eq!(count_snapshot(&snapshot, len, &key, &cancel).unwrap().matches.len(), 2);
        assert!(!snapshot.matches(&tab.model.doc.to_string()));
        cancel.store(true, Ordering::Relaxed);
        assert!(count_snapshot(&snapshot, len, &key, &cancel).is_err());
        assert!(tab.model.doc.undo());
        assert_eq!(tab.model.doc.revision(), key.revision);
        assert_ne!(tab.model.doc.change_epoch(), key.epoch);
        // Undo can restore the same revision; stale jobs must still be
        // rejected by the newer monotonic epoch and exact instance.
        let (send, receive) = mpsc::sync_channel(1);
        let flag = Arc::new(AtomicBool::new(false));
        panel.pending = Some(Pending { key, result: receive, cancel: flag.clone() });
        send.send(Err("stale result".into())).unwrap();
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| panel.refresh_count(ui, &tab));
        });
        assert!(flag.load(Ordering::Relaxed));
        if let Some(result) = panel.cached(&tab) {
            assert_eq!(result.as_ref().unwrap().matches.len(), 2);
        } else {
            assert_eq!(panel.pending.as_ref().unwrap().key.epoch, tab.model.doc.change_epoch());
        }
        panel.close();
        if let Some(pending) = &panel.pending {
            assert!(pending.cancelled());
        }
    }

    #[test]
    fn cancelled_same_key_result_is_not_cached_after_query_revisit() {
        let tab = tab("abc abc".into());
        let mut panel = FindPanel { query: "abc".into(), ..Default::default() };
        let key = panel.key(&tab);
        let (send, receive) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(true));
        panel.pending = Some(Pending { key, result: receive, cancel });
        send.send(Err("obsolete even though key recurred".into())).unwrap();
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| panel.refresh_count(ui, &tab));
        });
        if let Some(result) = panel.cached(&tab) {
            assert_eq!(result.as_ref().unwrap().matches.len(), 2);
        } else {
            assert!(!panel.pending.as_ref().unwrap().cancelled());
        }
    }

    #[test]
    fn cached_binary_navigation_matches_finder_for_zero_width_and_unicode_hits() {
        let text = "aé a\r\n🦀a\n";
        for pattern in ["a", "^|$", r"\b", "🦀"] {
            for wrap in [true, false] {
                let finder = Finder::new(pattern, Options { regex: true, wrap, ..Options::default() }).unwrap();
                let all = finder.find_all(text).unwrap().matches;
                let selections = (0..=text.len())
                    .filter(|&at| text.is_char_boundary(at))
                    .map(|at| at..at)
                    .chain(all.iter().map(|m| m.bytes.clone()));
                for range in selections {
                    let next = finder.find_next(text, range.end, Some(&range)).unwrap();
                    let prev = finder.find_previous(text, range.start, Some(&range)).unwrap();
                    assert_eq!(navigate_cached(&all, &range, false, wrap), next.as_ref(),
                               "next {pattern} at {range:?}, wrap {wrap}");
                    assert_eq!(navigate_cached(&all, &range, true, wrap), prev.as_ref(),
                               "previous {pattern} at {range:?}, wrap {wrap}");
                }
            }
        }
    }

    #[test]
    fn all_replacements_are_one_undoable_splice_and_crlf_preserved() {
        let original = "éxx\r\n😀 x";
        let finder = Finder::new("x", Options::default()).unwrap();
        let plan = finder.replace_all(original, "ab").unwrap();
        let op = build_splice(original, &plan.edits).unwrap().unwrap();
        let mut doc = Document::from(original);
        assert!(doc.replace_bytes(op.bytes, &op.text).unwrap());
        assert_eq!(doc.to_string(), "éabab\r\n😀 ab");
        assert!(doc.undo());
        assert_eq!(doc.to_string(), original);
        assert!(!doc.undo());
    }

    #[test]
    fn selection_offsets_follow_insertions_and_preserve_boundaries() {
        let edits = vec![
            Edit {
                bytes: 2..3,
                replacement: "abc".into(),
            },
            Edit {
                bytes: 5..5,
                replacement: "😀".into(),
            },
        ];
        assert_eq!(translate(0, &edits, false), 0);
        assert_eq!(translate(2, &edits, false), 2);
        assert_eq!(translate(2, &edits, true), 5);
        assert_eq!(translate(3, &edits, true), 5);
        assert_eq!(translate(5, &edits, false), 7);
        assert_eq!(translate(5, &edits, true), 11);
        assert_eq!(translate(6, &edits, true), 12);
    }
}
