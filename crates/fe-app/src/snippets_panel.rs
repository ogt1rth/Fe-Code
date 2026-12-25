//! Native explicit Insert Snippet picker. Data and expansion are supplied by
//! fe-snippets (pinned MIT Code OSS snippet definitions and parser behavior).
//! This module only applies a selected insertion to the open editor buffer.

use super::{
    model::{Tab, MAX, VIRTUAL_THRESHOLD},
    small_input,
};
use eframe::egui;
use fe_buffer::{Document, Snapshot};
use fe_snippets::{Catalog, Expansion, InsertPlan, Snippet, Suggestion, Tabstop};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

type CatalogImport = Result<(PathBuf, Catalog), String>;

const UNDO_BYTES: usize = 16 * 1024 * 1024;
const LANGUAGES: &[&str] = &[
    "plaintext",
    "rust",
    "typescript",
    "typescriptreact",
    "javascript",
    "javascriptreact",
    "python",
    "json",
    "jsonc",
    "markdown",
    "swift",
    "html",
    "c",
    "cpp",
];

#[derive(Default)]
pub struct SnippetsPanel {
    pending_catalog: Option<Receiver<CatalogImport>>,
    catalog_status: Option<String>,
    visible: bool,
    target: Option<Target>,
    query: String,
    focus: bool,
    language: String,
    templates: bool,
    builtin: Option<Catalog>,
    imported: Option<(PathBuf, Catalog)>,
    active: Option<Active>,
    notice: Option<String>,
    error: Option<String>,
}

#[derive(Clone)]
struct Target {
    tab_id: u64,
    widget: egui::Id,
    instance: u64,
    path: Option<PathBuf>,
    revision: u64,
    epoch: u64,
    range: Range<usize>,
    before: (usize, usize),
}
impl Target {
    fn capture(tab: &Tab, widget: egui::Id, selection: (usize, usize)) -> Option<Self> {
        let doc = &tab.model.doc;
        if selection.0 > doc.len_chars() || selection.1 > doc.len_chars() {
            return None;
        }
        let before = small_input::snap_selection(doc, selection);
        let start = doc.char_to_byte(before.0.min(before.1)).ok()?;
        let end = doc.char_to_byte(before.0.max(before.1)).ok()?;
        doc.byte_to_position(start).ok()?;
        doc.byte_to_position(end).ok()?;
        Some(Self {
            tab_id: tab.id,
            widget,
            instance: doc.instance_id(),
            path: tab.path.clone(),
            revision: doc.revision(),
            epoch: doc.change_epoch(),
            range: start..end,
            before,
        })
    }
    fn matches(&self, tab: &Tab, widget: egui::Id) -> bool {
        self.tab_id == tab.id
            && self.widget == widget
            && self.instance == tab.model.doc.instance_id()
            && self.path == tab.path
            && self.revision == tab.model.doc.revision()
            && self.epoch == tab.model.doc.change_epoch()
    }
}

pub(crate) struct SnippetEdit {
    pub before: (usize, usize),
    pub after: (usize, usize),
    pub before_revision: u64,
    pub after_revision: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Builtin,
    Imported,
}
#[derive(Clone)]
struct Candidate {
    source: Source,
    suggestion: Suggestion,
}

struct Active {
    tab_id: u64,
    widget: egui::Id,
    instance: u64,
    path: Option<PathBuf>,
    revision: u64,
    epoch: u64,
    doc_len: usize,
    baseline: Snapshot,
    stops: Vec<TrackedStop>,
    current: usize,
}
#[derive(Clone)]
struct TrackedStop {
    index: u32,
    ranges: Vec<Range<usize>>,
}

impl SnippetsPanel {
    pub(super) fn import_is_pending(&self) -> bool {
        self.pending_catalog.is_some()
    }
    pub(super) fn catalog_import_status(&self) -> Option<&str> {
        self.catalog_status.as_deref()
    }
    pub(super) fn import_catalog(&mut self, source: fe_extensions::SnippetSource, ctx: egui::Context) {
        if self.import_is_pending() {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        match std::thread::Builder::new().name("fe-snippet-import".into()).spawn(move || {
            let result = source.read_text().map_err(|e| e.to_string()).and_then(|text| {
                let scope = source.language().map(|language| [language]);
                let catalog = Catalog::parse_jsonc(&text, scope.as_ref().map(|s| s.as_slice()))
                    .map_err(|e| e.to_string())?;
                if catalog.snippets.is_empty() {
                    return Err(format!("No supported snippets ({} excluded)", catalog.issues.len()));
                }
                Ok((source.display_path(), catalog))
            });
            let _ = tx.send(result);
            ctx.request_repaint();
        }) {
            Ok(_) => {
                self.pending_catalog = Some(rx);
                self.catalog_status = Some("Reading selected snippet catalog…".into());
            }
            Err(e) => self.catalog_status = Some(format!("Could not start snippet import: {e}")),
        }
    }
    pub(super) fn poll_catalog_import(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.pending_catalog else { return; };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Snippet import worker stopped".into()),
        };
        self.pending_catalog = None;
        self.catalog_status = Some(match result {
            Ok((path, catalog)) => {
                let msg = format!("{} snippets ready in Insert Snippet ({} excluded).", catalog.snippets.len(), catalog.issues.len());
                self.imported = Some((path, catalog));
                msg
            }
            Err(e) => format!("Snippet catalog not imported: {e}"),
        });
        ctx.request_repaint();
    }
    /// Bind the explicit picker to the document and scalar selection at open.
    /// Reopening after an external change is required rather than applying to
    /// a silently changed buffer or another tab.
    pub(crate) fn open_for_view(&mut self, tab: &Tab, widget: egui::Id, selection: (usize, usize)) {
        self.cancel_session();
        self.error = None;
        self.notice = None;
        self.query.clear();
        self.templates = false;
        self.language = language_id(tab.path.as_deref()).into();
        self.focus = true;
        self.visible = true;
        self.target = Target::capture(tab, widget, selection);
        if self.target.is_none() {
            self.error = Some("The current editor selection is invalid.".into());
        }
        if self.builtin.is_none() {
            match Catalog::bundled() {
                Ok(catalog) => self.builtin = Some(catalog),
                Err(err) => self.error = Some(err.to_string()),
            }
        }
    }
    pub fn close(&mut self) {
        self.visible = false;
        self.target = None;
        self.focus = false;
    }
    pub fn is_open(&self) -> bool {
        self.visible
    }
    pub fn cancel_session(&mut self) {
        self.active = None;
    }
    pub fn take_notice(&mut self) -> Option<String> {
        self.notice.take()
    }

    fn candidates(&self) -> Vec<Candidate> {
        let mut out = Vec::new();
        for (source, catalog) in [
            (Source::Builtin, self.builtin.as_ref()),
            (Source::Imported, self.imported.as_ref().map(|x| &x.1)),
        ] {
            if let Some(catalog) = catalog {
                let entries = if self.templates {
                    catalog.suggest_file_templates(&self.language, &self.query)
                } else {
                    catalog.suggest(&self.language, &self.query)
                };
                out.extend(
                    entries
                        .into_iter()
                        .map(|suggestion| Candidate { source, suggestion }),
                );
            }
        }
        // Exact hits first across both sources; keep each catalog's remaining
        // priority. The picker never auto-inserts a matching prefix.
        out.sort_by_key(|candidate| !candidate.suggestion.exact_prefix);
        out.truncate(fe_snippets::MAX_SUGGESTIONS);
        out
    }
    fn candidate(&self, candidate: &Candidate) -> Option<&Snippet> {
        let catalog = match candidate.source {
            Source::Builtin => self.builtin.as_ref(),
            Source::Imported => self.imported.as_ref().map(|v| &v.1),
        }?;
        catalog.snippets.get(candidate.suggestion.snippet_index)
    }

    /// This window exposes actual embedded snippets or one explicitly selected
    /// local catalog. Clicking an entry applies exactly its displayed source.
    /// No code execution, profile scan, or file writes are performed.
    pub(crate) fn show_for_view(
        &mut self,
        ctx: &egui::Context,
        tab: &mut Tab,
        widget: egui::Id,
    ) -> Option<SnippetEdit> {
        if !self.visible {
            return None;
        }
        self.poll_catalog_import(ctx);
        let target_valid = self.target.as_ref().is_some_and(|t| t.matches(tab, widget));
        let whole_file = target_valid
            && self
                .target
                .as_ref()
                .is_some_and(|t| t.range == (0..tab.model.doc.len_bytes()));
        if !whole_file {
            self.templates = false;
        }
        let mut visible = self.visible;
        let mut import = false;
        let mut unload = false;
        let mut chosen = None;
        let mut dismiss = false;
        egui::Window::new("Insert Snippet")
            .id(egui::Id::new("fe-insert-snippet-picker"))
            .open(&mut visible)
            .anchor(egui::Align2::CENTER_TOP,egui::vec2(0.,56.))
            .default_width(520.)
            .resizable(true)
            .collapsible(false)
            .show(ctx,|ui|{
                if !target_valid{ui.colored_label(ui.visuals().error_fg_color,"Editor changed; reopen Insert Snippet on the desired selection.");}
                else if let Some(target)=&self.target{
                    ui.weak(format!("{} • {} selected bytes",tab.name(),target.range.len()));
                }
                ui.horizontal_wrapped(|ui|{
                    egui::ComboBox::from_id_salt("snippet-language").selected_text(&self.language).show_ui(ui,|ui|{
                        for &lang in LANGUAGES{ui.selectable_value(&mut self.language,lang.into(),lang);}
                    });
                    if ui.add_enabled(!self.import_is_pending(),egui::Button::new("Load Snippet File…")).clicked(){import=true;}
                    if let Some((path,_))=&self.imported{
                        ui.weak(path.file_name().unwrap_or_default().to_string_lossy());
                        if ui.add_enabled(!self.import_is_pending(),egui::Button::new("Unload").small()).clicked(){unload=true;}
                    }
                });
                if let Some(message)=self.catalog_import_status(){ui.weak(message);}
                if whole_file{
                    ui.checkbox(&mut self.templates,"Whole-file templates (replace selected whole document)");
                }
                let response=ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("Search snippet prefix…").desired_width(f32::INFINITY).char_limit(256));
                if self.focus{response.request_focus();self.focus=false;}
                let candidates=self.candidates();
                if ctx.input(|i|i.key_pressed(egui::Key::Escape)){dismiss=true;}
                if target_valid&&candidates.len()==1&&ctx.input(|i|i.key_pressed(egui::Key::Enter)){chosen=candidates.first().cloned();}
                egui::ScrollArea::vertical().max_height(350.).show(ui,|ui|{
                    if candidates.is_empty(){ui.weak("No supported snippets for this language and prefix. Load a local catalog or change the language filter.");}
                    for candidate in &candidates {
                        let Some(snippet)=self.candidate(candidate) else {continue};
                        let source=if candidate.source==Source::Builtin{"Code OSS"}else{"Imported"};
                        let label=if candidate.suggestion.prefix.is_empty(){format!("{}  ·  {source}",snippet.name)}
                        else{format!("{}  ·  {}  ·  {source}",snippet.name,candidate.suggestion.prefix)};
                        let mut tooltip=snippet.description.clone().unwrap_or_default();
                        if !tooltip.is_empty(){tooltip.push_str("\n\n");}
                        tooltip.push_str(&snippet.body.chars().take(500).collect::<String>());
                        if ui.add_enabled(target_valid,egui::Button::new(label)).on_hover_text(tooltip).clicked(){
                            chosen=Some(candidate.clone());
                        }
                    }
                });
                let issue_count=self.builtin.as_ref().map_or(0,|c|c.issues.len())+self.imported.as_ref().map_or(0,|x|x.1.issues.len());
                if issue_count>0{
                    egui::CollapsingHeader::new(format!("{issue_count} unsupported or invalid definitions excluded")).show(ui,|ui|{
                        ui.weak("Named variables, external transforms and path filters aren't executed or read.");
                        for catalog in [self.builtin.as_ref(),self.imported.as_ref().map(|v|&v.1)].into_iter().flatten(){
                            for issue in catalog.issues.iter().take(24){ui.label(format!("{}: {}",issue.name,issue.reason));}
                            if catalog.issues.len()>24 {ui.weak(format!("{} more excluded definitions",catalog.issues.len()-24));}
                        }
                    });
                }
                if let Some(error)=&self.error{ui.colored_label(ui.visuals().error_fg_color,error);}
                ui.weak("Insert creates one undoable edit; Tab/Shift+Tab navigates placeholders. Repeated defaults expand together, but live mirrored edits and choice menus are not yet supported.");
            });

        self.visible = visible && !dismiss;
        if !self.visible {
            self.close();
            return None;
        }
        if unload {
            self.catalog_status = None;
            self.imported = None;
            self.error = None;
        }
        if import {
            // Native picker is invoked only in response to the user's click.
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Snippet JSON", &["json", "jsonc", "code-snippets"])
                .pick_file()
            {
                match Catalog::load_file(&path, None) {
                    Ok(catalog) => {
                        self.catalog_status = None;
                        self.imported = Some((path, catalog));
                        self.error = None;
                    }
                    Err(err) => self.error = Some(err.to_string()),
                }
            }
            return None;
        }
        if let Some(chosen) = chosen.filter(|_| target_valid) {
            let snippet = self.candidate(&chosen).cloned()?;
            let target = self.target.clone()?;
            match insert_selected(tab, widget, &target, &snippet) {
                Ok(plan) => {
                    let active = Active::new(tab, widget, &plan.tabstops);
                    let end = tab
                        .model
                        .doc
                        .byte_to_char(plan.range.start + plan.text.len())
                        .unwrap_or(tab.model.doc.len_chars());
                    let after = active
                        .selection(tab)
                        .unwrap_or_else(|| small_input::snap_selection(&tab.model.doc, (end, end)));
                    self.active = if active.is_final() {
                        None
                    } else {
                        Some(active)
                    };
                    self.notice = Some(format!("Inserted {}", snippet.name));
                    self.close();
                    return Some(SnippetEdit {
                        before: target.before,
                        after,
                        before_revision: target.revision,
                        after_revision: tab.model.doc.revision(),
                    });
                }
                Err(err) => self.error = Some(err),
            }
        }
        None
    }

    /// Handle Tab/Shift+Tab before normal editor indentation. If text was
    /// edited, preserve navigation only when the complete net change was
    /// confined to the selected primary placeholder. An unrelated edit,
    /// undo/redo, stale tab or invalid range ends the session.
    pub(crate) fn navigate_for_view(
        &mut self,
        tab: &Tab,
        widget: egui::Id,
        backwards: bool,
    ) -> Option<(usize, usize)> {
        let mut active = self.active.take()?;
        if !active.reconcile(tab, widget) {
            self.notice=Some("Snippet navigation ended because the document changed outside its active placeholder.".into());
            return None;
        }
        let next = if backwards {
            active.current.saturating_sub(1)
        } else {
            active.current + 1
        };
        if next >= active.stops.len() {
            return None;
        }
        active.current = next;
        let selected = active.selection(tab);
        if !active.is_final() {
            self.active = Some(active);
        }
        selected
    }
}

fn language_id(path: Option<&Path>) -> &'static str {
    match path
        .and_then(Path::extension)
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "rs" => "rust",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "typescriptreact",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "javascriptreact",
        "py" | "pyi" => "python",
        "json" => "json",
        "jsonc" => "jsonc",
        "md" | "markdown" => "markdown",
        "swift" => "swift",
        "html" | "htm" => "html",
        "c" => "c",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" | "h" => "cpp",
        _ => "plaintext",
    }
}

/// Adapt the existing parser/expansion to a rope without flattening a large
/// working copy. A tiny witness captures exactly the parser's uniform-EOL
/// policy; absolute byte/scalar/UTF16 coordinates are then translated by the
/// checked original prefix. Mixed CR/LF remains mixed. No snippet behavior
/// is inferred from the widget's display projection.
fn plan_for_document(
    expansion: &Expansion,
    doc: &Document,
    range: Range<usize>,
) -> Result<InsertPlan, String> {
    if range.start > range.end
        || doc.len_bytes() > MAX
        || doc.byte_to_position(range.start).is_err()
        || doc.byte_to_position(range.end).is_err()
    {
        return Err("Invalid snippet selection".into());
    }
    let mut crlf = false;
    let mut cr = false;
    let mut lf = false;
    let mut bytes = doc.chunks().flat_map(str::bytes).peekable();
    while let Some(b) = bytes.next() {
        match b {
            b'\r' if bytes.peek() == Some(&b'\n') => {
                bytes.next();
                crlf = true;
            }
            b'\r' => cr = true,
            b'\n' => lf = true,
            _ => {}
        }
        if (crlf && (cr || lf)) || (cr && lf) {
            break;
        }
    }
    let sample = match (crlf, cr, lf) {
        (true, false, false) => "\r\n",
        (false, true, false) => "\r",
        (false, false, _) => "",
        _ => "\r\nx\n",
    };
    let mut plan = expansion
        .plan_insert(sample, 0..0)
        .map_err(|e| e.to_string())?;
    if doc
        .len_bytes()
        .checked_sub(range.len())
        .and_then(|n| n.checked_add(plan.text.len()))
        .is_none_or(|n| n > MAX)
    {
        return Err("Snippet expansion exceeds the editor's document limit.".into());
    }
    let char_base = doc.byte_to_char(range.start).map_err(|e| e.to_string())?;
    let mut utf16_base = 0usize;
    let mut remaining = range.start;
    for chunk in doc.chunks() {
        let n = remaining.min(chunk.len());
        let prefix = chunk.get(..n).ok_or("Invalid snippet prefix boundary")?;
        utf16_base += prefix.encode_utf16().count();
        remaining -= n;
        if remaining == 0 {
            break;
        }
    }
    plan.range = range.clone();
    for stop in &mut plan.tabstops {
        for span in &mut stop.ranges {
            span.bytes = range.start + span.bytes.start..range.start + span.bytes.end;
            span.chars = char_base + span.chars.start..char_base + span.chars.end;
            span.utf16 = utf16_base + span.utf16.start..utf16_base + span.utf16.end;
        }
    }
    Ok(plan)
}

fn insert_selected(
    tab: &mut Tab,
    widget: egui::Id,
    target: &Target,
    snippet: &Snippet,
) -> Result<InsertPlan, String> {
    if !target.matches(tab, widget) {
        return Err("Editor changed since the snippet picker opened.".into());
    }
    if snippet.is_file_template && target.range != (0..tab.model.doc.len_bytes()) {
        return Err("Select the whole document to insert this file template.".into());
    }
    let expansion = snippet.expand().map_err(|e| e.to_string())?;
    let plan = plan_for_document(&expansion, &tab.model.doc, target.range.clone())?;
    if plan.range.len().saturating_add(plan.text.len()) > UNDO_BYTES {
        return Err("Selected range is too large for one undoable insertion.".into());
    }
    let changed = tab
        .model
        .doc
        .replace_bytes(plan.range.clone(), &plan.text)
        .map_err(|e| e.to_string())?;
    if changed && !tab.model.is_virtualized() && tab.model.doc.len_bytes() < VIRTUAL_THRESHOLD {
        tab.model.sync_small_mirror();
    }
    // The App's exact focused-view coordinator promotes the canonical copy
    // (and every referencing view) immediately after this insertion. Never
    // attach a legacy viewport or flatten the now-large mirror here.
    Ok(plan)
}

impl Active {
    fn new(tab: &Tab, widget: egui::Id, tabstops: &[Tabstop]) -> Self {
        Self {
            tab_id: tab.id,
            widget,
            instance: tab.model.doc.instance_id(),
            path: tab.path.clone(),
            revision: tab.model.doc.revision(),
            epoch: tab.model.doc.change_epoch(),
            doc_len: tab.model.doc.len_bytes(),
            baseline: tab.model.doc.snapshot(),
            stops: tabstops
                .iter()
                .map(|stop| TrackedStop {
                    index: stop.index,
                    ranges: stop.ranges.iter().map(|span| span.bytes.clone()).collect(),
                })
                .filter(|s| !s.ranges.is_empty())
                .collect(),
            current: 0,
        }
    }
    fn is_final(&self) -> bool {
        self.stops.get(self.current).is_none_or(|s| s.index == 0)
    }
    fn selection(&self, tab: &Tab) -> Option<(usize, usize)> {
        let span = self.stops.get(self.current)?.ranges.first()?;
        let doc = &tab.model.doc;
        Some(small_input::snap_selection(
            doc,
            (
                doc.byte_to_char(span.start).ok()?,
                doc.byte_to_char(span.end).ok()?,
            ),
        ))
    }
    fn reconcile(&mut self, tab: &Tab, widget: egui::Id) -> bool {
        if self.tab_id != tab.id
            || self.widget != widget
            || self.instance != tab.model.doc.instance_id()
            || self.path != tab.path
        {
            return false;
        }
        let doc = &tab.model.doc;
        if doc.change_epoch() == self.epoch {
            return doc.revision() == self.revision;
        }
        // An undo/redo or unrecorded editor change is not a valid tracked
        // snippet edit, even if a coincidental text comparison succeeds.
        if doc.last_edit().is_none() {
            return false;
        }
        let Some(primary) = self
            .stops
            .get(self.current)
            .and_then(|s| s.ranges.first())
            .cloned()
        else {
            return false;
        };
        let current_index = self.stops[self.current].index;
        let old_len = self.doc_len;
        let new_len = doc.len_bytes();
        let Some(replacement_len) = new_len.checked_sub(old_len.saturating_sub(primary.len()))
        else {
            return false;
        };
        let new_end = primary.start.saturating_add(replacement_len);
        if new_end > new_len || primary.end > old_len || doc.byte_to_char(new_end).is_err() {
            return false;
        }
        // Only accept net edits within the primary placeholder. Check the
        // persistent rope snapshot's outside prefix/suffix without flattening
        // the entire document; this also accepts the delete+insert sequence
        // of a native text control within one selection.
        if !self
            .baseline
            .chunks()
            .flat_map(str::bytes)
            .take(primary.start)
            .eq(doc.chunks().flat_map(str::bytes).take(primary.start))
        {
            return false;
        }
        if !self
            .baseline
            .chunks()
            .flat_map(str::bytes)
            .skip(primary.end)
            .eq(doc.chunks().flat_map(str::bytes).skip(new_end))
        {
            return false;
        }
        let mut next = Vec::new();
        for (group_index, group) in self.stops.iter().enumerate() {
            let mut ranges = Vec::new();
            for (range_index, range) in group.ranges.iter().enumerate() {
                if group_index == self.current && range_index == 0 {
                    ranges.push(primary.start..new_end);
                } else if let Some(updated) = track_span(range, &primary, new_end, group.index == 0)
                {
                    ranges.push(updated);
                }
            }
            if !ranges.is_empty() {
                next.push(TrackedStop {
                    index: group.index,
                    ranges,
                });
            }
        }
        let Some(current) = next.iter().position(|s| s.index == current_index) else {
            return false;
        };
        self.stops = next;
        self.current = current;
        self.baseline = doc.snapshot();
        self.revision = doc.revision();
        self.epoch = doc.change_epoch();
        self.doc_len = new_len;
        true
    }
}

/// Conservative range translation: retain disjoint or enclosing placeholders,
/// remove ambiguous nested ranges whose content was replaced. Final zero
/// stop is collapsed to the new end rather than lost.
fn track_span(
    span: &Range<usize>,
    edit: &Range<usize>,
    new_end: usize,
    is_final: bool,
) -> Option<Range<usize>> {
    let delta = new_end as isize - edit.end as isize;
    let shift = |byte: usize| byte.saturating_add_signed(delta);
    if span.start >= edit.end {
        return Some(shift(span.start)..shift(span.end));
    }
    if span.end <= edit.start {
        return Some(span.clone());
    }
    if span.start <= edit.start && span.end >= edit.end && span != edit {
        return Some(span.start..shift(span.end));
    }
    if is_final {
        Some(new_end..new_end)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fe_snippets::Snippet;
    fn snippet() -> Snippet {
        Snippet {
            name: "Synthetic".into(),
            group: None,
            prefixes: vec!["x".into()],
            scopes: vec![],
            body: "${1:one} ${2:two} $0".into(),
            description: None,
            is_file_template: false,
        }
    }
    #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
    #[test]
    fn explicit_extension_catalog_reaches_picker_and_inserts_as_one_edit() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::write(root.join("package.json"), r#"{"name":"test","publisher":"fixture","version":"1.0.0","engines":{"vscode":"*"},"main":"missing.js","contributes":{"snippets":[{"language":"rust","path":"rust.json"},{"language":"rust","path":"bad.json"}]}}"#).unwrap();
        std::fs::write(root.join("rust.json"), r#"{"Synthetic":{"prefix":"rtest","scope":"python","body":"fn ${1:example}() {$0}"}}"#).unwrap();
        std::fs::write(root.join("bad.json"), "not a catalog").unwrap();
        let registry = fe_extensions::Registry::load(&[root.join("package.json")]).unwrap();
        let ctx = egui::Context::default();
        let mut picker = SnippetsPanel::default();
        let import = |p: &mut SnippetsPanel, index| {
            p.import_catalog(registry.snippet_source("fixture.test", index).unwrap(), ctx.clone());
            for _ in 0..100 {
                p.poll_catalog_import(&ctx);
                if !p.import_is_pending() { return; }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("catalog import did not finish");
        };
        import(&mut picker, 0);
        assert_eq!(picker.imported.as_ref().unwrap().0, root.join("rust.json"));
        import(&mut picker, 1);
        assert!(picker.catalog_import_status().unwrap().contains("not imported"));
        assert_eq!(picker.imported.as_ref().unwrap().0, root.join("rust.json"));
        picker.query = "rtest".into();
        picker.language = "python".into();
        assert!(picker.candidates().is_empty()); // manifest language wins over snippet scope
        picker.language = "rust".into();
        let results = picker.candidates();
        assert_eq!(results.len(), 1);
        let selected = picker.candidate(&results[0]).unwrap();
        let mut tab = Tab::new(37);
        let widget = egui::Id::new("fixture-editor");
        assert_eq!(tab.model.doc.len_bytes(), 0);
        let target = Target::capture(&tab, widget, (0,0)).unwrap();
        insert_selected(&mut tab, widget, &target, selected).unwrap();
        assert_eq!(tab.model.doc.to_string(), "fn example() {}");
        assert!(tab.model.doc.undo());
        assert_eq!(tab.model.doc.len_bytes(), 0);
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
    #[test]
    fn pinned_javascript_extension_declaration_populates_the_real_picker() {
        // These exact MIT Code-OSS package and snippet files are already test
        // resources of this workspace; don't scan other extensions or profiles.
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fe-snippets/upstream/javascript/package.json")
            .canonicalize().unwrap();
        let registry = fe_extensions::Registry::load(&[path]).unwrap();
        let source = registry.snippet_source("vscode.javascript", 0).unwrap();
        assert_eq!(source.language(), Some("javascript"));
        let ctx = egui::Context::default();
        let mut picker = SnippetsPanel::default();
        picker.import_catalog(source, ctx.clone());
        for _ in 0..200 {
            picker.poll_catalog_import(&ctx);
            if !picker.import_is_pending() { break; }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(picker.imported.is_some(), "{:?}", picker.catalog_import_status());
        picker.language = "javascript".into();
        picker.query = "ctor".into();
        let entry = picker.candidates().into_iter().find(|c| c.suggestion.exact_prefix).unwrap();
        let snippet = picker.candidate(&entry).unwrap();
        assert_eq!(snippet.name, "Constructor");
        assert!(snippet.expand().unwrap().text.contains("constructor()"));
        picker.language = "javascriptreact".into();
        assert!(picker.candidates().is_empty()); // only first declaration was imported
    }

    #[test]
    fn selected_insert_is_one_edit_and_stops_follow_primary_typing() {
        let mut tab = Tab::new(7);
        tab.model = super::super::model::Model::new("a X b".into());
        let widget = egui::Id::new(("editor", tab.id));
        let target = Target::capture(&tab, widget, (2, 3)).unwrap();
        let plan = insert_selected(&mut tab, widget, &target, &snippet()).unwrap();
        assert_eq!(tab.model.doc.to_string(), "a one two  b");
        assert_eq!(tab.model.text, "a one two  b");
        assert!(tab.model.doc.undo());
        assert_eq!(tab.model.doc.to_string(), "a X b");
        assert!(tab.model.doc.redo());
        let mut panel = SnippetsPanel {
            active: Some(Active::new(&tab, widget, &plan.tabstops)),
            ..Default::default()
        };
        assert_eq!(panel.active.as_ref().unwrap().selection(&tab), Some((2, 5)));
        tab.model.doc.replace_bytes(2..5, "fresh").unwrap();
        assert_eq!(panel.navigate_for_view(&tab, widget, false), Some((8, 11)));
        assert_eq!(panel.navigate_for_view(&tab, widget, false), Some((12, 12)));
        assert!(panel.active.is_none());
    }
    #[test]
    fn tracked_session_ends_on_unrelated_edit_or_stale_target() {
        let mut tab = Tab::new(1);
        let widget = egui::Id::new(("editor", tab.id));
        let target = Target::capture(&tab, widget, (0, 0)).unwrap();
        let plan = insert_selected(&mut tab, widget, &target, &snippet()).unwrap();
        let mut panel = SnippetsPanel {
            active: Some(Active::new(&tab, widget, &plan.tabstops)),
            ..Default::default()
        };
        tab.model.doc.replace_bytes(4..7, "bad").unwrap();
        assert!(panel.navigate_for_view(&tab, widget, false).is_none());
        assert!(panel.active.is_none());
        assert!(insert_selected(&mut tab, widget, &target, &snippet()).is_err());
    }
    #[test]
    fn streaming_snippet_plan_matches_full_reference_utf16_and_mixed_eol() {
        let mut fixture = snippet();
        fixture.body = "🦀${1:α}
${2:β} $0"
            .into();
        let expansion = fixture.expand().unwrap();
        for source in [
            "λ🙂x\r\ny\r\n",
            "λ🙂x\ry\r",
            "λ🙂x\ny\n",
            "λ🙂x\r\ny\nz\r",
            "λ🙂x",
        ] {
            let doc = Document::from(source);
            let range = doc.char_to_byte(2).unwrap()..doc.char_to_byte(3).unwrap();
            assert_eq!(
                plan_for_document(&expansion, &doc, range.clone()).unwrap(),
                expansion.plan_insert(source, range).unwrap()
            );
        }
        // Verify bounded plan with no contiguous mirror for a large rope.
        let source = format!("{}\r\nend", "λ🙂".repeat(45_000));
        let doc = Document::from(source.as_str());
        let byte = doc.line_start_byte(1).unwrap();
        assert_eq!(
            plan_for_document(&expansion, &doc, byte..byte).unwrap(),
            expansion.plan_insert(&source, byte..byte).unwrap()
        );
    }
    #[test]
    fn same_copy_different_view_or_replacement_cannot_reuse_snippet_target() {
        let mut t = Tab::new(21);
        t.model = super::super::model::Model::new("a🦀b".into());
        let first = egui::Id::new(("group-editor", 1_u64));
        let second = egui::Id::new(("group-editor", 2_u64));
        let target = Target::capture(&t, first, (2, 1)).unwrap();
        assert!(insert_selected(&mut t, second, &target, &snippet()).is_err());
        assert!(!t.model.doc.is_dirty());
        t.model = super::super::model::Model::new("a🦀b".into());
        assert!(insert_selected(&mut t, first, &target, &snippet()).is_err());
        let fresh = Target::capture(&t, first, (2, 1)).unwrap();
        let plan = insert_selected(&mut t, first, &fresh, &snippet()).unwrap();
        let mut panel = SnippetsPanel {
            active: Some(Active::new(&t, first, &plan.tabstops)),
            ..Default::default()
        };
        assert!(panel.navigate_for_view(&t, second, false).is_none());
        assert!(panel.active.is_none());
    }
    #[test]
    fn crossing_threshold_never_creates_legacy_view_or_flattens_new_rope() {
        let mut t = Tab::new(33);
        let source = "a".repeat(VIRTUAL_THRESHOLD - 1);
        t.model = super::super::model::Model::new(source.clone());
        let widget = egui::Id::new(("group-editor", 8_u64));
        let end = t.model.doc.len_chars();
        let target = Target::capture(&t, widget, (end, end)).unwrap();
        insert_selected(&mut t, widget, &target, &snippet()).unwrap();
        assert!(t.model.doc.len_bytes() >= VIRTUAL_THRESHOLD);
        assert!(!t.model.is_virtualized());
        assert!(t.viewport.is_none());
        assert_eq!(t.model.text, source);
        assert!(t.model.doc.undo());
        assert_eq!(t.model.doc.to_string(), source);
    }
}
