//! Native Problems presentation. It consumes only the explicitly shared
//! language-session diagnostics; no filesystem access or automatic tab loads.
mod tree;
use eframe::egui;
use fe_buffer::Document;
use fe_lsp::Diagnostic;
use fe_problems::{
    Counts, DocumentScope, FileGroup, Problems, ProblemsFilter, Severity, SeverityMask, SortOrder,
};
use std::path::{Path, PathBuf};

struct VisibleCache {
    revision: u64,
    filter: String,
    severities: SeverityMask,
    sort: SortOrder,
    groups: Vec<FileGroup>,
    totals: Counts,
    error: Option<String>,
}
#[derive(Default)]
pub struct ProblemsPanel {
    root: Option<PathBuf>,
    model: Option<Problems>,
    scope: Option<DocumentScope>,
    filter: String,
    severities: SeverityMask,
    sort: SortOrder,
    cache: Option<VisibleCache>,
    tree: tree::State,
    status: String,
}
impl ProblemsPanel {
    /// Root is the caller's already verified workspace capability root.
    /// No canonicalization or disk read here.
    pub fn set_workspace(&mut self, root: Option<&Path>) {
        if self.root.as_deref() == root {
            return;
        }
        self.tree=tree::State::default();
        self.root = root.map(Path::to_owned);
        self.scope = None;
        self.cache = None;
        self.status.clear();
        self.model = root.and_then(|p| match Problems::new(p.to_owned()) {
            Ok(m) => Some(m),
            Err(e) => {
                self.status = e.to_string();
                None
            }
        });
    }
    /// Reset the version namespace when a local LSP session ends/restarts.
    pub fn clear_session(&mut self) {
        self.tree=tree::State::default();
        self.scope = None;
        self.cache = None;
        self.status.clear();
        if let Some(model) = self.model.as_mut() {
            if let Err(e) = model.reset() {
                self.status = e.to_string();
                self.model = None;
            }
        }
    }
    pub fn close_shared(&mut self) {
        self.tree=tree::State::default();
        if let Some(scope) = self.scope.take() {
            if let Some(model) = self.model.as_mut() {
                let _ = model.close(&scope);
            }
        }
        self.cache = None;
    }
    /// Called solely after a confirmed didOpen/didChange accepted by LSP.
    pub fn track_shared(&mut self, path: &Path, uri: &str, version: i32, doc: &Document) {
        let Some(model) = self.model.as_mut() else {
            return;
        };
        let Ok(relative) = path.strip_prefix(model.root()) else {
            self.close_shared();
            self.status =
                "Shared file is outside the selected workspace; no Problems entry.".into();
            return;
        };
        if self
            .scope
            .as_ref()
            .is_some_and(|s| s.relative() != relative)
        {
            if let Some(old) = self.scope.take() {
                let _ = model.close(&old);
            }
        }
        match model.track(relative, uri, version, doc) {
            Ok(scope) => {
                self.scope = Some(scope);
                self.status.clear();
            }
            Err(e) => {
                self.status = format!("Problems scope not registered: {e}");
                if let Some(old) = self.scope.take() {
                    let _ = model.close(&old);
                }
            }
        }
        self.cache = None;
    }
    /// Called only with rows read back from LocalSession after applied,
    /// version-matched, range-checked diagnostic notification.
    pub fn accepted_diagnostics(
        &mut self,
        path: &Path,
        uri: &str,
        version: Option<i32>,
        rows: &[Diagnostic],
        doc: &Document,
    ) {
        let Some(model) = self.model.as_mut() else {
            return;
        };
        let Some(scope) = self.scope.as_ref() else {
            return;
        };
        if path.strip_prefix(model.root()).ok() != Some(scope.relative())
            || uri != scope.uri()
            || version != Some(scope.version())
        {
            return;
        }
        match model.publish(scope, "local-lsp", rows, doc) {
            Ok(()) => self.status.clear(),
            Err(e) => self.status = format!("Problems update discarded: {e}"),
        }
    }
    /// A local edit which has not been explicitly synchronized makes earlier
    /// rows stale. Different active tab alone is not a new sharing request.
    pub fn invalidate_if_edited(&mut self, current: Option<(&Path, &Document)>) {
        let Some((path, doc)) = current else {
            return;
        };
        let Some(model) = self.model.as_mut() else {
            return;
        };
        let Some(scope) = self.scope.as_ref() else {
            return;
        };
        if path.strip_prefix(model.root()).ok() == Some(scope.relative()) {
            match model.invalidate_if_changed(scope, doc) {
                Ok(true) => {
                    self.status =
                        "Shared document changed; send its latest revision to refresh Problems."
                            .into();
                }
                Ok(false) => {}
                Err(e) => self.status = e.to_string(),
            }
        }
    }
    pub fn counts(&self) -> Counts {
        self.model
            .as_ref()
            .map_or_else(Counts::default, Problems::counts)
    }
    fn visible(&mut self) {
        let Some(model) = self.model.as_ref() else {
            self.cache = None;
            return;
        };
        if self.cache.as_ref().is_some_and(|c| {
            c.revision == model.revision()
                && c.filter == self.filter
                && c.severities == self.severities
                && c.sort == self.sort
        }) {
            return;
        }
        let (groups, error) = match ProblemsFilter::parse(&self.filter, self.severities) {
            Ok(filter) => (model.groups(&filter, self.sort), None),
            Err(e) => (vec![], Some(e.to_string())),
        };
        self.cache = Some(VisibleCache {
            revision: model.revision(),
            filter: self.filter.clone(),
            severities: self.severities,
            sort: self.sort,
            groups,
            totals: model.counts(),
            error,
        });
    }
    /// Only an explicitly clicked, still verified marker in the selected
    /// document yields a byte range. Existing editor code takes care of the
    /// normal caret/selection update; this presentation opens nothing.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        current: Option<(&Path, &Document)>,
    ) -> Option<std::ops::Range<usize>> {
        self.invalidate_if_edited(current);
        let p=crate::chrome::paint_palette(ui.ctx());
        self.tree.controls(ui,p,&mut self.filter,&mut self.severities,&mut self.sort);
        self.visible();
        let Some(cache)=self.cache.as_ref() else {
            ui.weak("Open a workspace and share a file with Language Services to see its diagnostics.");
            if !self.status.is_empty(){ui.weak(&self.status);}
            return None;
        };
        if let Some(error)=&cache.error{ui.colored_label(p.error,error);}
        if !self.status.is_empty(){ui.weak(&self.status);}
        if cache.groups.is_empty(){
            ui.weak(if cache.totals.total()>0{"No problems match the filter."}else{"No current diagnostics have been reported for this workspace."});
            return None;
        }
        let model=self.model.as_ref()?;
        let (group_i,row_i)=self.tree.show(ui,p,&cache.groups)?;
        let group=cache.groups.get(group_i)?;let row=group.problems.get(row_i)?;
        // Painting, selecting or expanding a group never grants a file scope.
        // Activation still requires the exact editor and verified revision.
        let Some((path,doc))=current else {self.status="Select the same shared editor to navigate.".into();return None;};
        let relative=path.strip_prefix(model.root()).ok()?;
        if relative!=group.relative || !model.scope_is_current(&group.scope,doc) {
            self.status="Select the same current shared revision to navigate.".into();return None;
        }
        model.navigation(&row.scope,row.id,relative,group.scope.uri(),doc).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fe_lsp::{Position, Range};
    #[test]
    #[cfg(unix)]
    fn selected_root_share_edit_close_and_switch() {
        let mut panel = ProblemsPanel::default();
        let d = Document::from("a😀b");
        let path = Path::new("/workspace/src/file.rs");
        let uri = "file:///workspace/src/file.rs";
        let row = Diagnostic {
            range: Range {
                start: Position {
                    line: 0,
                    character: 1,
                },
                end: Position {
                    line: 0,
                    character: 3,
                },
            },
            severity: Some(1),
            code: None,
            source: Some("test".into()),
            message: "example".into(),
        };
        panel.set_workspace(Some(Path::new("/workspace")));
        panel.track_shared(path, uri, 1, &d);
        panel.accepted_diagnostics(path, uri, Some(1), std::slice::from_ref(&row), &d);
        assert_eq!(panel.counts().errors, 1);
        panel.visible();
        assert_eq!(panel.cache.as_ref().unwrap().groups.len(), 1);
        panel.accepted_diagnostics(path, "file:///external", Some(1), &[], &d);
        assert_eq!(panel.counts().errors, 1);
        let changed = Document::from("b😀b");
        panel.invalidate_if_edited(Some((path, &changed)));
        assert_eq!(panel.counts().total(), 0);
        panel.accepted_diagnostics(path, uri, Some(1), std::slice::from_ref(&row), &d);
        assert_eq!(panel.counts().total(), 0);
        panel.track_shared(path, uri, 2, &changed);
        panel.accepted_diagnostics(path, uri, Some(2), std::slice::from_ref(&row), &changed);
        assert_eq!(panel.counts().errors, 1);
        panel.close_shared();
        assert_eq!(panel.counts().total(), 0);
        panel.set_workspace(Some(Path::new("/other")));
        panel.track_shared(path, uri, 3, &d);
        panel.accepted_diagnostics(path, uri, Some(3), &[row], &d);
        assert_eq!(panel.counts().total(), 0);
        panel.clear_session();
        assert_eq!(panel.counts().total(), 0);
    }
}
