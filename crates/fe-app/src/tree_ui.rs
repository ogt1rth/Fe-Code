//! Bridge the ordinary Explorer's single row cache to the selected-root worker.
//! Input, render and watcher paths submit intents; none enumerates directories.
use super::*;
use fe_files::{ExplorerEntry, ExplorerSort, NameOrder, SortOrder};
use tree_loader::TreeUpdate;

fn sort_rows(sort: ExplorerSort, rows: &mut [Entry]) {
    rows.sort_by(|a, b| {
        sort.compare(
            ExplorerEntry::new(a.path.file_name().unwrap_or_default(), a.is_dir),
            ExplorerEntry::new(b.path.file_name().unwrap_or_default(), b.is_dir),
        )
    });
}

impl App {
    /// Check on explicit actions and background-result publication, never
    /// by merely painting a file. An open dirty copy can still be focused
    /// or saved elsewhere when its original selected folder disappears.
    pub(super) fn verify_resource_root(&self, ws: &Workspace) -> Result<(), String> {
        if self.multi_root.is_active() {
            return multiroot_guard::verify(&self.multi_root, ws.root());
        }
        if self.tree_scope_lost {
            return Err(
                "Workspace folder unavailable. Select it again or use Save As outside it.".into(),
            );
        }
        tree_loader::verify_held_root(ws).map(|_| ())
    }

    fn explorer_sort(&self) -> ExplorerSort {
        ExplorerSort {
            order: match self.prefs.values.explorer_order {
                fe_settings::ExplorerOrder::Default => SortOrder::Default,
                fe_settings::ExplorerOrder::Mixed => SortOrder::Mixed,
                fe_settings::ExplorerOrder::FilesFirst => SortOrder::FilesFirst,
                fe_settings::ExplorerOrder::Type => SortOrder::Type,
            },
            names: match self.prefs.values.explorer_names {
                fe_settings::ExplorerNames::Default => NameOrder::Default,
                fe_settings::ExplorerNames::Upper => NameOrder::Upper,
                fe_settings::ExplorerNames::Lower => NameOrder::Lower,
                fe_settings::ExplorerNames::Unicode => NameOrder::Unicode,
            },
            reverse: self.prefs.values.explorer_reverse,
        }
    }

    pub(super) fn apply_tree_sort(&mut self) {
        let sort = self.explorer_sort();
        if self.last_sort != Some(sort) {
            self.last_sort = Some(sort);
            // Only an actual preference transition reorders cached contents.
            for rows in self.tree.values_mut() {
                sort_rows(sort, rows);
            }
            self.tree_changed = true;
        }
    }

    fn remove_tree_prefix(&mut self, path: &Path) {
        if path.as_os_str().is_empty() {
            self.tree.clear();
        } else {
            self.tree.retain(|key, _| !key.starts_with(path));
        }
        self.watched_dirty = true;
        self.tree_changed = true;
    }

    pub(super) fn reset_tree(&mut self, ordinary: bool) {
        self.tree_scope_lost = false;
        self.remove_tree_prefix(Path::new(""));
        self.tree_rows.clear();
        let sort = self.explorer_sort();
        if let Err(err) =
            self.tree_loader
                .reset(&self.ui_ctx, self.root.as_ref().filter(|_| ordinary), sort)
        {
            self.tree_scope_lost = true;
            self.status = err;
        }
    }

    pub(super) fn expand(&mut self, path: PathBuf) {
        if self.multi_root.is_active() || self.tree_scope_lost {
            return;
        }
        let sort = self.explorer_sort();
        if let Some(ws) = &self.root {
            if let Err(err) = self.tree_loader.expand(&self.ui_ctx, ws, path, sort) {
                self.status = err;
            }
        }
    }

    pub(super) fn collapse_explorer_folders(&mut self) {
        if self.multi_root.is_active() {
            self.multi_root.collapse_folders();
            return;
        }
        self.tree_loader.collapse_children();
        self.tree.retain(|key,_| key.as_os_str().is_empty());
        self.tree_changed = true;
        self.watched_dirty = true;
    }

    pub(super) fn collapse_tree(&mut self, path: &Path) {
        self.tree_loader.collapse(path);
        self.remove_tree_prefix(path);
    }

    pub(super) fn refresh_tree_directory(
        &mut self,
        c: &egui::Context,
        ws: Arc<Workspace>,
        path: &Path,
    ) {
        if self.tree_scope_lost
            || self.multi_root.is_active()
            || !self
                .root
                .as_ref()
                .is_some_and(|root| Arc::ptr_eq(root, &ws))
        {
            return;
        }
        let sort = self.explorer_sort();
        if let Err(err) = self.tree_loader.refresh_path(c, &ws, path, sort) {
            self.status = err;
        }
    }

    pub(super) fn invalidate_tree_scope(&mut self, c: &egui::Context) {
        self.tree_scope_lost = true;
        self.remove_tree_prefix(Path::new(""));
        self.tree_rows.clear();
        self.explorer_keys.blur(c);
        let sort = self.explorer_sort();
        let _ = self.tree_loader.reset(c, None, sort);
        self.status = "Workspace folder unavailable. Open buffers are preserved.".into();
    }

    pub(super) fn poll_tree(&mut self, c: &egui::Context) {
        let ordinary = !self.multi_root.is_active() && !self.tree_scope_lost;
        let update = self
            .tree_loader
            .poll(c, self.root.as_ref().filter(|_| ordinary));
        match update {
            Some(TreeUpdate::Listed {
                path,
                mut rows,
                sort,
                discarded,
            }) => {
                for prefix in discarded {
                    self.remove_tree_prefix(&prefix);
                }
                let now = self.explorer_sort();
                // The worker normally returns the right order. Only a setting
                // changed during a flight requires sorting this one reply.
                if sort != now {
                    sort_rows(now, &mut rows);
                }
                self.tree.insert(path, rows);
                c.request_repaint(); // enroll/update the metadata watcher next pass
                self.tree_changed = true;
                self.watched_dirty = true;
            }
            Some(TreeUpdate::Failed {
                path,
                message,
                root_unavailable,
            }) => {
                if root_unavailable {
                    self.invalidate_tree_scope(c);
                } else {
                    self.remove_tree_prefix(&path);
                }
                self.status = message;
            }
            Some(TreeUpdate::ScopeChanged) => {
                self.remove_tree_prefix(Path::new(""));
                self.tree_rows.clear();
            }
            None => {}
        }
    }
}
