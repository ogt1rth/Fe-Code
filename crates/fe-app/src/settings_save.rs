//! Explicit Save is scoped to the source working copy's approved root, never
//! the last active editor or the destination's unrelated settings file.
use crate::{editor_ops, App};
use fe_workspace::Workspace;
use std::{io, path::Path};

impl App {
    pub(in crate) fn save_tab_with_preferences(&mut self, i: usize, path: &Path, destination: Option<&Workspace>) -> io::Result<()> {
        let tab = &self.tabs[i];
        let source = tab.path.as_deref();
        let owner = source.and_then(|source| {
            if self.multi_root.is_active() { self.multi_root.lexical_owner(source) }
            else { self.root.clone().filter(|root| source.starts_with(root.root())) }
        });
        let detected = source.and_then(|source| self.textmate.for_revision(
            tab.id, tab.model.doc.instance_id(), tab.model.doc.change_epoch(), source, self.theme.theme_key()
        )).map(|result| result.language.as_str());
        let (insert, trim) = self.prefs.save_endings(owner.as_ref(), source, tab.file_identity, detected);
        if !insert && !trim { return self.tabs[i].save(path, destination); }
        let before_rev = tab.model.doc.revision();
        let before = if self.current == Some(i) {
            self.select.unwrap_or_else(|| editor_ops::selection(&self.ui_ctx, tab))
        } else { editor_ops::selection(&self.ui_ctx, tab) };
        let tab = &mut self.tabs[i];
        tab.save_with_endings(path, destination, insert, trim)?;
        let after_rev = tab.model.doc.revision();
        if after_rev != before_rev {
            let end = tab.model.doc.len_chars();
            let after = (before.0.min(end), before.1.min(end));
            self.edits.note_external(tab.id, before_rev, after_rev, before, after);
            if self.current == Some(i) { self.select = Some(after); }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Action;
    use eframe::egui;
    use std::fs;

    fn app(root: &Path, source: &Path) -> (App, egui::Context) {
        let c = egui::Context::default();
        let mut a = App::new(&c, Some(root.to_owned()));
        a.open(source.to_owned());
        for _ in 0..3 {
            let _ = c.run(egui::RawInput {
                focused: true, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1080.,710.))),
                ..Default::default()
            }, |c| a.draw(c));
        }
        (a,c)
    }
    fn append(a: &mut App, s: &str) {
        let t = &mut a.tabs[0];
        let end = t.model.doc.len_bytes();
        t.model.doc.replace_bytes(end..end,s).unwrap();
        t.model.sync_small_mirror();
    }
    fn config(root: &Path, raw: &str) {
        fs::create_dir_all(root.join(".vscode")).unwrap();
        fs::write(root.join(".vscode/settings.json"),raw).unwrap();
    }

    #[test]
    fn actual_save_applies_source_language_newline_as_one_undo_redo_and_conflict_does_not_edit() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let raw = r#"{"files.insertFinalNewline":false,"[rust]":{"files.insertFinalNewline":true,"files.trimFinalNewlines":true}}"#;
        config(&root,raw);
        let path = root.join("source.rs");
        fs::write(&path,"/*λ*/\r\nlast").unwrap();
        let (mut a,_c) = app(&root,&path);
        append(&mut a,"!");
        let rev = a.tabs[0].model.doc.revision();
        a.act(Action::Save);
        assert_eq!(fs::read(&path).unwrap(), "/*λ*/\r\nlast!\r\n".as_bytes(), "{}", a.status);
        assert!(!a.tabs[0].model.doc.is_dirty());
        assert_ne!(a.tabs[0].model.doc.revision(), rev);
        a.act(Action::Undo);
        assert_eq!(a.tabs[0].model.all(), "/*λ*/\r\nlast!");
        assert_eq!(a.tabs[0].model.doc.revision(), rev);
        assert!(a.tabs[0].model.doc.is_dirty());
        a.act(Action::Redo);
        assert!(!a.tabs[0].model.doc.is_dirty());
        append(&mut a,"\n\r\n");
        let dirty = a.tabs[0].model.all().into_owned();
        let dirty_rev = a.tabs[0].model.doc.revision();
        fs::write(&path,"another writer\n").unwrap();
        a.act(Action::Save);
        assert_eq!(fs::read(&path).unwrap(), b"another writer\n");
        assert_eq!(a.tabs[0].model.all(), dirty);
        assert_eq!(a.tabs[0].model.doc.revision(), dirty_rev);
        assert!(a.tabs[0].model.doc.is_dirty());
        assert_eq!(fs::read_to_string(root.join(".vscode/settings.json")).unwrap(),raw);
    }

    #[test]
    fn explicit_save_as_uses_source_settings_preserves_destination_and_keeps_virtual_mirror_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let source = base.join("one"); let dest = base.join("two");
        config(&source, r#"{"files.trimFinalNewlines":true}"#);
        config(&dest, r#"{"files.trimFinalNewlines":false,"files.insertFinalNewline":true}"#);
        let original = "let λ = 1;\r\n".repeat(9000);
        let input = source.join("large.rs");
        fs::write(&input,&original).unwrap();
        let (mut a,_c) = app(&source,&input);
        assert!(a.tabs[0].model.is_virtualized());
        append(&mut a,"\n\r\n");
        let working = a.tabs[0].model.all().into_owned();
        let rev = a.tabs[0].model.doc.revision();
        let occupied = dest.join("taken.rs");
        fs::write(&occupied,"unrelated").unwrap();
        a.save_tab_to(0,&occupied);
        assert_eq!(fs::read_to_string(&occupied).unwrap(),"unrelated");
        assert_eq!(a.tabs[0].model.doc.revision(),rev);
        assert_eq!(a.tabs[0].path.as_deref(), Some(input.as_path()));
        let out = dest.join("new.rs");
        a.save_tab_to(0,&out);
        assert_eq!(fs::read_to_string(&out).unwrap(), original, "{}", a.status);
        assert_eq!(fs::read_to_string(&input).unwrap(), original);
        assert_eq!(a.tabs[0].path.as_deref(), Some(out.as_path()));
        assert!(a.tabs[0].model.text.is_empty());
        a.act(Action::Undo);
        assert_eq!(a.tabs[0].model.all(),working);
        assert!(a.tabs[0].model.text.is_empty());
        assert!(a.tabs[0].model.doc.is_dirty());
    }
}
