#[path = "model/save_endings.rs"]
mod save_endings;
use eframe::egui::TextBuffer;
use fe_buffer::Document;
use std::{
    io,
    ops::Range,
    path::{Path, PathBuf},
};

/// egui currently requires contiguous UTF-8 for layout. The mirror is updated
/// only for the edited byte range; no per-frame clone of the document.
pub struct Model {
    pub doc: Document,
    virtualized: bool,
    pub text: String,
}
impl Model {
    pub fn new(s: String) -> Self {
        let large = s.len() >= VIRTUAL_THRESHOLD;
        Self {
            doc: Document::from(s.as_str()),
            virtualized: large,
            text: if large { String::new() } else { s },
        }
    }
    /// Rendering strategy only: never a separate canonical working copy.
    pub fn is_virtualized(&self) -> bool {
        self.virtualized
    }
    /// Mirror ownership belongs to the working copy, not to any particular
    /// pane. Detaching the virtual view from one split must never flatten a
    /// multi-megabyte document for an edit in another pane.
    pub fn sync_small_mirror(&mut self) {
        if !self.virtualized {
            self.text = self.doc.to_string();
        }
    }
    pub fn history(&mut self, redo: bool) {
        let changed = if redo {
            self.doc.redo()
        } else {
            self.doc.undo()
        };
        if changed {
            self.sync_small_mirror();
        }
    }
    pub fn all(&self) -> std::borrow::Cow<'_, str> {
        if self.virtualized {
            self.doc.to_string().into()
        } else {
            self.text.as_str().into()
        }
    }
    fn offset(&self, chars: usize) -> usize {
        self.doc.char_to_byte(chars).unwrap_or(self.text.len())
    }
}
impl TextBuffer for Model {
    fn is_mutable(&self) -> bool {
        true
    }
    fn byte_index_from_char_index(&self, i: usize) -> usize {
        self.offset(i)
    }
    fn as_str(&self) -> &str {
        &self.text
    }
    fn insert_text(&mut self, s: &str, pos: usize) -> usize {
        let i = self.offset(pos);
        if self.text.len().saturating_add(s.len()) <= MAX && self.doc.replace_bytes(i..i, s).is_ok()
        {
            self.text.insert_str(i, s);
            s.chars().count()
        } else {
            0
        }
    }
    fn delete_char_range(&mut self, r: Range<usize>) {
        let rr = self.offset(r.start)..self.offset(r.end);
        if self.doc.replace_bytes(rr.clone(), "").is_ok() {
            self.text.replace_range(rr, "")
        }
    }
}

pub const VIRTUAL_THRESHOLD: usize = 64 * 1024;
pub const MAX: usize = fe_workspace::MAX_EDIT_BYTES;
/// A working copy owns model, path and save baseline. View-only cursor and
/// viewport state are deliberately not kept inside the shareable text model.
pub struct Tab {
    pub viewport: Option<super::virtual_editor::State>,
    pub id: u64,
    pub path: Option<PathBuf>,
    pub file_identity: Option<(u64, u64)>,
    pub model: Model,
    pub saved: Option<std::sync::Arc<fe_buffer::Snapshot>>,
    pub disk_state: Option<super::disk_changes::DiskState>,
}
impl Tab {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            path: None,
            file_identity: None,
            model: Model::new(String::new()),
            viewport: None,
            saved: None,
            disk_state: None,
        }
    }
    pub fn open(id: u64, path: PathBuf) -> io::Result<Self> {
        let path = path.canonicalize()?;
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("File parent required"))?;
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::other("File name required"))?;
        let opened = fe_workspace::Workspace::open(parent)?.read_document(name)?;
        Self::from_stamped(id, path, opened)
    }
    /// Hand an already scoped/no-follow read into the editor without reopening.
    pub fn from_opened(id: u64, path: PathBuf, s: String) -> io::Result<Self> {
        if s.len() > MAX || s.as_bytes().contains(&0) {
            return Err(io::Error::other("Binary or oversized document"));
        }
        let model = Model::new(s);
        let baseline = std::sync::Arc::new(model.doc.snapshot());
        Ok(Self {
            id,
            path: Some(path),
            file_identity: None,
            viewport: model.is_virtualized().then(Default::default),
            model,
            saved: Some(baseline),
            disk_state: None,
        })
    }

    pub fn from_stamped(id: u64, path: PathBuf, o: fe_workspace::OpenedText) -> io::Result<Self> {
        let identity = o.stamp.file_identity();
        let mut tab = Self::from_opened(id, path, o.text)?;
        tab.file_identity = Some(identity);
        Ok(tab)
    }
    pub fn promote(&mut self, state: super::virtual_editor::State) {
        self.model.virtualized = true;
        self.model.text = String::new();
        self.viewport = Some(state);
    }
    pub fn name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|x| x.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("Untitled-{}", self.id))
    }
    /// Preserve the current workspace's anchored file-I/O capability on normal saves.
    /// An explicitly selected external Save As target gets a separately opened parent.
    pub fn save(
        &mut self,
        path: &Path,
        workspace: Option<&fe_workspace::Workspace>,
    ) -> io::Result<()> {
        self.save_with_endings(path, workspace, false, false)
    }
    /// Prepare the exact output first. The model, history, ownership, and saved
    /// baseline are unchanged if the identity-bound write or exclusive create fails.
    pub fn save_with_endings(
        &mut self,
        path: &Path,
        workspace: Option<&fe_workspace::Workspace>,
        insert: bool,
        trim: bool,
    ) -> io::Result<()> {
        if self.model.doc.len_bytes() > MAX {
            return Err(io::Error::other(
                "Document exceeds this build's 16 MiB limit",
            ));
        }
        let same = self.path.as_deref() == Some(path);
        let expected = if same { self.saved.as_deref() } else { None };
        let external;
        let (ws, name) = if let Some((ws, rel)) =
            workspace.and_then(|ws| path.strip_prefix(ws.root()).ok().map(|rel| (ws, rel)))
        {
            (ws, rel)
        } else {
            let parent = path.parent().unwrap_or(Path::new("."));
            external = fe_workspace::Workspace::open(parent)?;
            let name = path
                .file_name()
                .ok_or_else(|| io::Error::other("File name required"))?;
            (&external, Path::new(name))
        };
        let edited = self.model.all();
        let ending = save_endings::plan(&edited, insert, trim, || self.model.doc.preferred_eol());
        let rewritten = if let Some(change) = ending {
            if change.keep + change.append.len() > MAX {
                return Err(io::Error::other("A final newline would exceed the 16 MiB save limit."));
            }
            if self.model.doc.len_bytes() != edited.len() || self.model.doc.byte_to_char(change.keep).is_err() {
                return Err(io::Error::other("The working copy changed while preparing Save."));
            }
            Some(change.output(&edited))
        } else { None };
        let output = rewritten.as_deref().unwrap_or(&edited);
        match expected {
            Some(orig) => {
                match self.file_identity {
                    Some(identity) => ws.save_text_matching_identity_from_chunks(
                        name,
                        identity,
                        orig.chunks(),
                        output,
                    )?,
                    None => return Err(io::Error::other(
                        "The opened file identity is unavailable; use Save As to keep these edits.",
                    )),
                }
            }
            None => ws.create_text(name, output)?,
        }
        if let Some(change) = ending {
            // These bounds were validated before the write; the tab is held
            // exclusively through synchronous publication. One ordinary rope
            // edit preserves history and marks exactly these persisted bytes.
            self.model.doc.replace_bytes(change.keep..self.model.doc.len_bytes(), change.append)
                .expect("prevalidated final-newline edit under exclusive working-copy borrow");
            if !self.model.is_virtualized() {
                self.model.text.truncate(change.keep);
                self.model.text.push_str(change.append);
            }
        }
        self.file_identity = ws.file_stamp(name).ok().map(|s| s.file_identity());
        self.path = Some(path.to_owned());
        self.saved = Some(std::sync::Arc::new(self.model.doc.snapshot()));
        self.disk_state = None;
        self.model.doc.mark_saved();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn unicode_edit_history_keeps_mirror_and_rope_agreeing() {
        let mut m = Model::new("🇮🇳hello\r\nक".into());
        let x = m.insert_text("z", 2);
        assert_eq!(x, 1);
        m.delete_char_range(3..5);
        assert_eq!(m.text, m.doc.to_string());
        m.history(false);
        m.history(false);
        assert_eq!(m.text, "🇮🇳hello\r\nक");
        assert!(!m.doc.is_dirty());
        m.history(true);
        assert_eq!(m.text, "🇮🇳zhello\r\nक");
    }
    #[test]
    fn save_as_never_replaces_existing() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("file");
        fs::write(&path, "do not touch").unwrap();
        let mut tab = Tab::new(42);
        tab.model.insert_text("sample", 0);
        assert!(tab.save(&path, None).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "do not touch");
        assert!(tab.model.doc.is_dirty());
    }
    #[test]
    fn external_edit_keeps_unsaved_buffer() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("file");
        fs::write(&path, "first").unwrap();
        let mut tab = Tab::open(7, path.clone()).unwrap();
        tab.model.insert_text("!", 5);
        fs::write(&path, "external").unwrap();
        assert!(tab.save(&path, None).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "external");
        assert_eq!(tab.model.text, "first!");
        assert!(tab.model.doc.is_dirty());
    }
    #[test]
    fn byte_identical_replacement_is_not_the_opened_file_and_cannot_receive_unsaved_edits() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a");
        fs::write(&p, "old").unwrap();
        let mut tab = Tab::open(5, p.clone()).unwrap();
        let path = tab.path.clone().unwrap();
        fs::rename(&p, d.path().join("original")).unwrap();
        fs::write(&p, "old").unwrap();
        tab.model.insert_text(" changed", 3);
        assert!(tab.save(&path, None).is_err());
        assert_eq!(fs::read_to_string(p).unwrap(), "old");
        assert!(tab.model.doc.is_dirty());
        assert_eq!(tab.model.text, "old changed");
    }
    #[test]
    fn policy_rejects_binary_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("binary");
        fs::write(&p, [b'a', 0, b'b']).unwrap();
        assert!(Tab::open(4, p).is_err());
    }
}
