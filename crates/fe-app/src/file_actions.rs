//! No filesystem mutation is attempted until the user submits an Explorer
//! dialog. Scoped backend refuses symlinks, protected paths and overwrites.
use super::multiroot_mutation::{ApprovedFolder, Mutation, MutationScope, OpenDocument};
use super::*;
#[derive(Clone, Copy)]
pub enum Operation {
    File,
    Folder,
    Rename,
}
pub struct FilePrompt {
    op: Operation,
    scope: MutationScope,
    from: PathBuf,
    field: String,
    err: String,
    focus: bool,
}
impl App {
    fn file_scopes(&self) -> std::io::Result<(ApprovedFolder, Vec<ApprovedFolder>)> {
        if self.multi_root.is_active() {
            return self.multi_root.mutation_folders().ok_or_else(|| {
                std::io::Error::other("Select a currently approved workspace folder.")
            });
        }
        let w = self
            .root
            .as_ref()
            .ok_or_else(|| std::io::Error::other("Open a folder first."))?;
        let active = ApprovedFolder {
            id: None,
            path: w.root().to_owned(),
            identity: w.root_identity()?,
        };
        Ok((active.clone(), vec![active]))
    }
    fn capture_file_scope(&self, op: Operation, from: &Path) -> std::io::Result<MutationScope> {
        let (root, all) = self.file_scopes()?;
        let mut scope = MutationScope::new(root, &all)?;
        if matches!(op, Operation::Rename) {
            scope.bind_rename_source(from)?;
        }
        Ok(scope)
    }
    pub fn file_prompt(&mut self, op: Operation, rel: &Path) {
        let scope = match self.capture_file_scope(op, rel) {
            Ok(s) => s,
            Err(e) => {
                self.status = e.to_string();
                return;
            }
        };
        self.fs_prompt = Some(FilePrompt {
            op,
            scope,
            from: rel.to_owned(),
            field: if matches!(op, Operation::Rename) {
                rel.to_string_lossy().into_owned()
            } else if !rel.as_os_str().is_empty() {
                format!("{}/", rel.display())
            } else {
                String::new()
            },
            err: String::new(),
            focus: true,
        });
    }
    #[cfg(test)]
    fn submit_file(&mut self, op: Operation, from: &Path, to: &Path) -> std::io::Result<()> {
        let scope = self.capture_file_scope(op, from)?;
        self.confirm_file(&scope, op, from, to)
    }
    fn confirm_file(
        &mut self,
        scope: &MutationScope,
        op: Operation,
        from: &Path,
        to: &Path,
    ) -> std::io::Result<()> {
        let (active, all) = self.file_scopes()?;
        let docs: Vec<_> = self
            .tabs
            .iter()
            .filter_map(|t| {
                Some(OpenDocument {
                    path: t.path.clone()?,
                    dirty: t.model.doc.is_dirty(),
                })
            })
            .collect();
        let action = match op {
            Operation::File => Mutation::CreateFile,
            Operation::Folder => Mutation::CreateFolder,
            Operation::Rename => Mutation::Rename {
                from: from.to_owned(),
            },
        };
        let rename_plan = if let (Some(groups), Operation::Rename) = (&mut self.groups, op) {
            Some(
                groups
                    .prepare_rename(&self.tabs, &scope.root().join(from), &scope.root().join(to))
                    .map_err(std::io::Error::other)?,
            )
        } else {
            None
        };
        let result = scope.execute(&active, &all, action, to, &docs, true)?;
        if result.change.unchanged {
            return Ok(());
        }
        if let (Some(groups), Some(plan)) = (&mut self.groups, rename_plan) {
            let actual = result
                .retarget
                .into_iter()
                .map(|r| (r.from, r.to))
                .collect::<Vec<_>>();
            groups
                .commit_rename(&mut self.tabs, plan, &actual)
                .map_err(std::io::Error::other)?;
            for (old, _) in actual {
                self.language.editor_closed(&old);
            }
        } else {
            for r in result.retarget {
                if let Some(t) = self
                    .tabs
                    .iter_mut()
                    .find(|t| t.path.as_deref() == Some(r.from.as_path()))
                {
                    self.language.editor_closed(&r.from);
                    t.path = Some(r.to);
                }
            }
        }
        self.watched_dirty = true;
        if self.multi_root.is_active() {
            let id = active.id.expect("approved path");
            for parent in result.change.affected_parents() {
                self.multi_root.refresh_changed_parent(id, &parent);
            }
        } else {
            self.refresh();
            let mut ancestors: Vec<_> = result
                .change
                .to
                .ancestors()
                .skip(1)
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_owned)
                .collect();
            ancestors.reverse();
            for p in ancestors {
                self.expand(p);
            }
        }
        if matches!(op, Operation::File) {
            self.open(active.path.join(&result.change.to));
        }
        self.status = format!(
            "{} {}",
            if matches!(op, Operation::Rename) {
                "Moved"
            } else {
                "Created"
            },
            result.change.to.display()
        );
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn confirm_current_file_dialog(&mut self, to: &Path) -> std::io::Result<()> {
        let prompt = self
            .fs_prompt
            .take()
            .ok_or_else(|| std::io::Error::other("No pending Explorer operation."))?;
        self.confirm_file(&prompt.scope, prompt.op, &prompt.from, to)
    }
    pub fn file_dialog(&mut self, c: &egui::Context) {
        let Some(mut p) = self.fs_prompt.take() else {
            return;
        };
        let mut submit = false;
        let mut cancel = false;
        egui::Window::new(match p.op {
            Operation::File => "New File",
            Operation::Folder => "New Folder",
            Operation::Rename => "Rename or Move",
        })
        .id(egui::Id::new("explorer-path-entry"))
        .anchor(egui::Align2::CENTER_TOP, [0., 50.])
        .collapsible(false)
        .resizable(false)
        .default_width(420.)
        .show(c, |ui| {
            ui.label("Path relative to the selected folder:");
            ui.monospace(p.scope.root().display().to_string());
            if matches!(p.op, Operation::Rename) {
                ui.label(format!("From: {}", p.from.display()));
            }
            let field =
                ui.add(egui::TextEdit::singleline(&mut p.field).desired_width(f32::INFINITY));
            if p.focus {
                field.request_focus();
                p.focus = false
            }
            if !p.err.is_empty() {
                ui.colored_label(C::from_rgb(245, 150, 135), &p.err);
            }
            ui.horizontal(|ui| {
                submit = ui
                    .button(if matches!(p.op, Operation::Rename) {
                        "Move / rename"
                    } else {
                        "Create"
                    })
                    .clicked()
                    || ui.input(|i| i.key_pressed(Key::Enter));
                cancel = ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape))
            });
        });
        if cancel {
            return;
        }
        if submit {
            match self.confirm_file(&p.scope, p.op, &p.from, Path::new(&p.field)) {
                Ok(()) => return,
                Err(e) => {
                    p.err = e.to_string();
                    p.focus = true;
                }
            }
        }
        self.fs_prompt = Some(p);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rename_and_save_as_keep_both_views_on_one_dirty_working_copy() {
        use egui::TextBuffer;
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(root.clone()));
        app.submit_file(Operation::Folder, Path::new(""), Path::new("old"))
            .unwrap();
        app.submit_file(Operation::File, Path::new(""), Path::new("old/a.rs"))
            .unwrap();
        app.tabs[0].model.insert_text("one shared edit", 0);
        let id = app.tabs[0].model.doc.instance_id();
        app.split_working_view(fe_editor_groups::Direction::Right)
            .unwrap();
        app.submit_file(Operation::Rename, Path::new("old"), Path::new("renamed"))
            .unwrap();
        let moved = root.join("renamed/a.rs");
        let duplicate = root.join("second.rs");
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].path.as_deref(), Some(moved.as_path()));
        assert_eq!(std::fs::read_to_string(&moved).unwrap(), "");
        assert!(app.tabs[0].model.doc.is_dirty());
        app.save_tab_to(0, &duplicate);
        assert_eq!(
            std::fs::read_to_string(&duplicate).unwrap(),
            "one shared edit"
        );
        assert_eq!(app.tabs[0].path.as_deref(), Some(duplicate.as_path()));
        app.open(duplicate);
        assert_eq!(app.tabs[0].model.doc.instance_id(), id);
        let groups = app.groups.as_ref().unwrap();
        assert!(groups.validate(&app.tabs));
        assert_eq!(groups.tab_count(), 2);
        for g in groups.layout().groups() {
            let v = groups.group(g).unwrap().active().unwrap();
            assert_eq!(groups.handle(&app.tabs, v).unwrap().index, 0);
        }
    }
    #[test]
    fn explorer_mutation_retargets_unsaved_editor_without_executing_any_project() {
        let d = tempfile::tempdir().unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(d.path().into()));
        app.submit_file(Operation::Folder, Path::new(""), Path::new("src"))
            .unwrap();
        app.submit_file(Operation::File, Path::new(""), Path::new("src/a.rs"))
            .unwrap();
        use egui::TextBuffer;
        app.tabs[0].model.insert_text("changed", 0);
        app.submit_file(Operation::Rename, Path::new("src"), Path::new("moved"))
            .unwrap();
        assert!(app.tabs[0].model.doc.is_dirty());
        assert!(app.tabs[0].path.as_ref().unwrap().ends_with("moved/a.rs"));
        assert!(app
            .submit_file(Operation::File, Path::new(""), Path::new("moved/a.rs"))
            .is_err());
        app.act(Action::Save);
        assert_eq!(
            std::fs::read_to_string(d.path().join("moved/a.rs")).unwrap(),
            "changed"
        );
    }
}
