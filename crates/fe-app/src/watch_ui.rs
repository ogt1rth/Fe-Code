//! Owns the app's selected-workspace metadata watch. Only explicit scope
//! selection opens/verifies the approved root descriptor; all child metadata
//! polling runs on a bounded worker thread, never on a repaint. This module
//! only scopes observation and returns change hints; it never reloads tabs.
use eframe::egui;
use fe_watch::{ChangeBatch, RootIdentity, WatchTargets, Watcher, MAX_DIRECTORIES, MAX_DOCUMENTS};
use fe_workspace::Entry;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
    time::Duration,
};

use super::model::Tab;

const POLL_INTERVAL: Duration = Duration::from_secs(1);
#[derive(Default)]
pub struct WorkspaceWatch {
    root: Option<PathBuf>,
    expected: Option<RootIdentity>,
    watcher: Option<Watcher>,
    current: WatchTargets,
    limited: bool,
    notice: bool,
}
fn valid_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.as_os_str().len() <= 4096
        && path.components().all(|c| match c {
            Component::Normal(n) => !matches!(
                n.to_string_lossy().to_ascii_lowercase().as_str(),
                ".git" | ".hg" | ".svn"
            ),
            _ => false,
        })
}
impl WorkspaceWatch {
    /// Drop/cancel old scope and pending events. Passing a bare Some(path)
    /// cannot authorize observation of a new directory; use the held
    /// Workspace identity through select_workspace_expected instead.
    pub fn select_workspace(&mut self, root: Option<&Path>) {
        self.watcher = None;
        self.root = root.map(Path::to_owned);
        self.expected = None;
        self.current = WatchTargets::default();
        self.limited = false;
        self.notice = root.is_some();
    }

    /// Bind only the already selected held Workspace's actual device/inode.
    /// Never reopen a display path as a new approval. Failed startup
    /// publishes a one-time unavailable notice, not a watcher or child scan.
    pub fn select_workspace_expected(&mut self, root: &Path, identity: RootIdentity) {
        if self.root.as_deref() == Some(root) && self.expected == Some(identity) {
            return;
        }
        self.select_workspace(None);
        self.root = Some(root.to_owned());
        self.expected = Some(identity);
        match Watcher::start_expected(root, identity, self.current.clone(), POLL_INTERVAL) {
            Ok(w) => self.watcher = Some(w),
            Err(_) => self.notice = true,
        }
    }
    /// Call on expansion/tab-identity changes, not on every repaint. Only
    /// tree keys (explicit expansion), never child lists or text buffers,
    /// are inspected. Untitled and external-root tabs are ignored.
    pub fn set_targets(&mut self, expanded: &BTreeMap<PathBuf, Vec<Entry>>, tabs: &[Tab]) {
        let (Some(root), Some(watcher)) = (self.root.as_deref(), self.watcher.as_ref()) else {
            return;
        };
        let mut dirs = BTreeSet::new();
        let mut docs = BTreeSet::new();
        let mut limited = false;
        for path in expanded.keys() {
            if path.as_os_str().is_empty() {
                continue;
            }
            if !valid_relative(path) {
                limited = true;
                continue;
            }
            if dirs.len() >= MAX_DIRECTORIES {
                limited = true;
                break;
            }
            dirs.insert(path.clone());
        }
        for tab in tabs {
            let Some(path) = tab.path.as_deref().and_then(|p| p.strip_prefix(root).ok()) else {
                continue;
            };
            if !valid_relative(path) {
                limited = true;
                continue;
            }
            if docs.len() >= MAX_DOCUMENTS && !docs.contains(path) {
                limited = true;
                break;
            }
            docs.insert(path.to_owned());
        }
        let next = WatchTargets {
            directories: dirs.into_iter().collect(),
            documents: docs.into_iter().collect(),
        };
        if next != self.current {
            match watcher.set_targets(next.clone()) {
                Ok(()) => self.current = next,
                Err(_) => limited = true,
            }
        }
        if limited && !self.limited {
            self.notice = true;
        }
        self.limited = limited;
    }
    /// Returns hints to the app, or None. Only an active watcher schedules a
    /// small delayed frame; neither an empty workspace nor a failed watcher
    /// causes an idle repaint loop.
    pub fn poll(&mut self, c: &egui::Context) -> Option<ChangeBatch> {
        if let Some(w) = &self.watcher {
            let mut batch = w.take_changes();
            if !w.status().stopped {
                c.request_repaint_after(POLL_INTERVAL);
            }
            if std::mem::take(&mut self.notice) {
                let status = w.status();
                let b = batch.get_or_insert(ChangeBatch {
                    changes: Vec::new(),
                    overflow: false,
                    root_unavailable: status.root_unavailable,
                    generation: status.generation,
                });
                // The selected scope exceeds caps; don't present an
                // incomplete notification list as comprehensive.
                b.overflow = true;
                b.changes.clear();
            }
            batch
        } else if std::mem::take(&mut self.notice) {
            Some(ChangeBatch {
                changes: Vec::new(),
                overflow: true,
                root_unavailable: true,
                generation: 0,
            })
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fe_watch::ChangeKind;
    use std::{fs, thread, time::Instant};
    fn wait(mut p: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(6);
        loop {
            if p() {
                return;
            }
            assert!(Instant::now() < end, "timed out");
            thread::sleep(Duration::from_millis(15));
        }
    }
    fn put(root: &Path, relative: &str, text: &str) {
        let p = root.join(relative);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn select(watch: &mut WorkspaceWatch, path: &Path) {
        let held = fe_workspace::Workspace::open(path).unwrap();
        watch.select_workspace_expected(held.root(), held.root_identity().unwrap());
    }
    #[test]
    fn targets_include_only_explicit_expansion_and_selected_root_tabs() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("project");
        let outside = tmp.path().join("external.rs");
        put(&root, "src/deep/a.rs", "old");
        fs::write(&outside, "outside").unwrap();
        let root = root.canonicalize().unwrap();
        let tabs = vec![
            Tab::from_opened(1, root.join("src/deep/a.rs"), "old".into()).unwrap(),
            Tab::from_opened(2, outside, "outside".into()).unwrap(),
            Tab::new(3),
        ];
        let mut tree = BTreeMap::new();
        tree.insert(
            PathBuf::new(),
            vec![Entry {
                path: "not-expanded".into(),
                is_dir: true,
            }],
        );
        tree.insert("src".into(), Vec::new());
        let mut watch = WorkspaceWatch::default();
        let c = egui::Context::default();
        assert!(watch.poll(&c).is_none());
        select(&mut watch, &root);
        watch.set_targets(&tree, &tabs);
        assert_eq!(watch.current.directories, vec![PathBuf::from("src")]);
        assert_eq!(
            watch.current.documents,
            vec![PathBuf::from("src/deep/a.rs")]
        );
        wait(|| watch.watcher.as_ref().unwrap().status().ready);
        let generation = watch.watcher.as_ref().unwrap().status().generation;
        watch.set_targets(&tree, &tabs);
        assert_eq!(
            watch.watcher.as_ref().unwrap().status().generation,
            generation
        );
        put(&root, "src/deep/a.rs", "updated");
        wait(|| {
            watch.poll(&c).is_some_and(|b| {
                b.changes
                    .iter()
                    .any(|e| e.path == Path::new("src/deep/a.rs") && e.kind == ChangeKind::Modified)
            })
        });
        watch.select_workspace(None);
        assert!(watch.watcher.is_none());
        assert!(watch.poll(&c).is_none());
        assert!(watch.current.documents.is_empty());
    }
    #[test]
    fn switch_clears_old_pending_notifications_and_target_scope() {
        let tmp = tempfile::tempdir().unwrap();
        let first = tmp.path().join("one");
        let second = tmp.path().join("two");
        put(&first, "a", "one");
        put(&second, "b", "two");
        let root1 = first.canonicalize().unwrap();
        let root2 = second.canonicalize().unwrap();
        let c = egui::Context::default();
        let mut watch = WorkspaceWatch::default();
        select(&mut watch, &root1);
        wait(|| watch.watcher.as_ref().unwrap().status().ready);
        watch.set_targets(
            &BTreeMap::new(),
            &[Tab::from_opened(4, root1.join("a"), "one".into()).unwrap()],
        );
        put(&root1, "a", "changed");
        select(&mut watch, &root2);
        wait(|| watch.watcher.as_ref().unwrap().status().ready);
        assert!(watch.current.documents.is_empty());
        assert!(watch.poll(&c).is_none());
        put(&root2, "b", "changed");
        wait(|| {
            watch
                .poll(&c)
                .is_some_and(|b| b.changes.iter().any(|e| e.path == Path::new("b")))
        });
    }
    #[test]
    fn excess_expanded_scope_is_bounded_and_returns_one_notice() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let c = egui::Context::default();
        let mut tree = BTreeMap::new();
        for i in 0..MAX_DIRECTORIES + 2 {
            tree.insert(format!("d{i}").into(), vec![]);
        }
        let mut w = WorkspaceWatch::default();
        select(&mut w, &root);
        w.set_targets(&tree, &[]);
        assert_eq!(w.current.directories.len(), MAX_DIRECTORIES);
        assert!(w.poll(&c).unwrap().overflow);
        wait(|| w.watcher.as_ref().unwrap().status().ready);
        w.set_targets(&tree, &[]);
        assert!(w.poll(&c).is_none());
    }

    #[test]
    fn expected_scope_rejects_same_path_replacement_and_requires_new_approval() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("root");
        let moved = t.path().join("held");
        put(&root, "old.txt", "old");
        let selected = fe_workspace::Workspace::open(&root).unwrap();
        let old = selected.root_identity().unwrap();
        fs::rename(&root, &moved).unwrap();
        put(&root, "replacement.txt", "new directory");
        let replacement = fe_workspace::Workspace::open(&root).unwrap();
        let new_identity = replacement.root_identity().unwrap();
        assert_ne!(old, new_identity);
        let c = egui::Context::default();
        let mut watch = WorkspaceWatch::default();
        watch.select_workspace_expected(selected.root(), old);
        assert!(watch.watcher.is_none());
        watch.set_targets(
            &BTreeMap::new(),
            &[Tab::from_opened(
                1,
                replacement.root().join("replacement.txt"),
                "new directory".into(),
            )
            .unwrap()],
        );
        assert!(watch.current.documents.is_empty());
        let notice = watch.poll(&c).unwrap();
        assert!(notice.root_unavailable && notice.overflow && notice.changes.is_empty());
        assert!(watch.poll(&c).is_none());
        // A bare display pathname after a failure is not a new approval.
        watch.select_workspace(Some(replacement.root()));
        assert!(watch.watcher.is_none());
        assert!(watch.poll(&c).unwrap().root_unavailable);
        assert!(watch.poll(&c).is_none());
        // Only an actual new selected held Workspace identity can start.
        watch.select_workspace_expected(replacement.root(), new_identity);
        wait(|| watch.watcher.as_ref().unwrap().status().ready);
        assert!(watch.poll(&c).is_none());
        put(&root, "after-new-approval.txt", "ok");
        wait(|| {
            watch.poll(&c).is_some_and(|b| {
                b.changes.iter().any(|e| {
                    e.path == Path::new("after-new-approval.txt") && e.kind == ChangeKind::Added
                })
            })
        });
        watch.select_workspace(None);
        assert!(watch.watcher.is_none());
        assert!(watch.poll(&c).is_none());
    }

    #[test]
    #[cfg(unix)]
    fn expected_scope_refuses_unapproved_ancestor_alias_even_if_inode_matches() {
        use std::os::unix::fs::symlink;
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let parent = base.join("parent");
        let moved = base.join("held-parent");
        let root = parent.join("root");
        put(&root, "original.txt", "old");
        let held = fe_workspace::Workspace::open(&root).unwrap();
        let identity = held.root_identity().unwrap();
        fs::rename(&parent, &moved).unwrap();
        symlink(&moved, &parent).unwrap();
        let c = egui::Context::default();
        let mut watch = WorkspaceWatch::default();
        watch.select_workspace_expected(held.root(), identity);
        assert!(watch.watcher.is_none());
        let notice = watch.poll(&c).unwrap();
        assert!(notice.root_unavailable && notice.changes.is_empty());
        assert!(watch.poll(&c).is_none());
        fs::remove_file(&parent).unwrap();
        fs::rename(&moved, &parent).unwrap();
        // Explicit retry of the original no-follow path restores observation.
        watch.select_workspace(None);
        watch.select_workspace_expected(held.root(), identity);
        wait(|| watch.watcher.as_ref().unwrap().status().ready);
        assert!(watch.poll(&c).is_none());
    }
}
