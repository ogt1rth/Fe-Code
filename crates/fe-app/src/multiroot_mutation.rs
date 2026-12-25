//! Explicit active-root Explorer mutation capability. The dialog holds this
//! scope from initial selection until confirmation; it never recaptures a
//! substituted root. Only selected source/destination parents are inspected.
//! The existing native FileOps backend performs the actual no-overwrite IO.
use fe_files::{
    conservative_path_key, Change, DirectoryIdentity, EntryIdentity, EntryKind, FileOps,
    RenameIdentity,
};
use std::{
    io,
    path::{Component, Path, PathBuf},
};

const MAX_APPROVED: usize = 64;
const MAX_OPEN: usize = 512;
const MAX_PATH_BYTES: usize = 4096;
const MAX_COMPONENTS: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedFolder {
    pub id: Option<fe_multiroot::RootId>,
    pub path: PathBuf,
    /// Identity obtained from the actual already-approved directory handle,
    /// never a newly captured path after opening the dialog.
    pub identity: DirectoryIdentity,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mutation {
    CreateFile,
    CreateFolder,
    Rename { from: PathBuf },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenDocument {
    pub path: PathBuf,
    pub dirty: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retarget {
    pub from: PathBuf,
    pub to: PathBuf,
}
#[derive(Debug)]
pub struct Receipt {
    pub change: Change,
    /// The owning editor must update these working-copy paths only after
    /// successful IO, without replacing/reopening their dirty buffer.
    pub retarget: Vec<Retarget>,
}
#[derive(Debug)]
struct FolderKey {
    folder: ApprovedFolder,
    folded: Vec<String>,
}
#[derive(Debug)]
struct RenameSource {
    from: PathBuf,
    source: EntryIdentity,
    parent: DirectoryIdentity,
}
#[derive(Debug)]
pub struct MutationScope {
    active: ApprovedFolder,
    approved: Vec<FolderKey>,
    ops: FileOps,
    rename: Option<RenameSource>,
}
fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}
fn conflict(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::AlreadyExists, message.into())
}
fn permitted_text(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_PATH_BYTES
        && !s.contains('\\')
        && !s.chars().any(|c| {
            c.is_control()
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200e}'|'\u{200f}')
        })
}
fn absolute_key(path: &Path) -> io::Result<Vec<String>> {
    let s = path
        .to_str()
        .ok_or_else(|| invalid("Path spelling is ambiguous."))?;
    if !permitted_text(s)
        || !path.is_absolute()
        || s.contains("//")
        || s.ends_with('/')
        || s.split('/').skip(1).any(|c| matches!(c, "." | ".."))
        || path.components().count() > MAX_COMPONENTS
    {
        return Err(invalid(
            "Use the exact absolute selected folder or working-copy path.",
        ));
    }
    conservative_path_key(path).ok_or_else(|| invalid("Path spelling is ambiguous."))
}
fn relative(path: &Path) -> io::Result<()> {
    let s = path
        .to_str()
        .ok_or_else(|| invalid("Path spelling is ambiguous."))?;
    if !permitted_text(s)
        || path.is_absolute()
        || s.split('/').any(|c| matches!(c, "" | "." | ".."))
        || path.components().count() > MAX_COMPONENTS
        || !path.components().all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(invalid(
            "Enter a nonempty exact relative path inside the active folder.",
        ));
    }
    if s.split('/').any(|part| {
        let lower = part.to_ascii_lowercase();
        matches!(lower.as_str(), ".git" | ".hg" | ".svn") || lower.starts_with(".fe-files-create-")
    }) {
        return Err(invalid(
            "Version-control metadata is not an Explorer mutation target.",
        ));
    }
    Ok(())
}
fn overlap(a: &[String], b: &[String]) -> bool {
    a.starts_with(b) || b.starts_with(a)
}
fn open_conflict(doc: &OpenDocument, detail: &str) -> io::Error {
    conflict(format!(
        "{} working copy {}: {detail}. No file was changed.",
        if doc.dirty { "Unsaved" } else { "Open" },
        doc.path.display()
    ))
}

impl MutationScope {
    /// Called when an explicitly requested Create/Rename dialog opens.
    /// Validates the immutable approval set without opening any other root.
    /// Holds the original selected directory capability through confirmation.
    pub fn new(active: ApprovedFolder, approved: &[ApprovedFolder]) -> io::Result<Self> {
        if approved.is_empty() || approved.len() > MAX_APPROVED || !approved.contains(&active) {
            return Err(invalid(
                "Active folder is no longer approved; select it again.",
            ));
        }
        if (active.id.is_none() && approved.len() != 1)
            || approved
                .iter()
                .any(|folder| folder.id.is_none() != active.id.is_none())
        {
            return Err(invalid("Workspace approval set is inconsistent."));
        }
        let mut keys = Vec::<FolderKey>::with_capacity(approved.len());
        for folder in approved {
            let folded = absolute_key(&folder.path)?;
            if keys.iter().any(|other| {
                other.folder.id == folder.id
                    || other.folder.identity == folder.identity
                    || other.folder.path == folder.path
                    || other.folded == folded
            }) {
                return Err(invalid("Approved folder aliases are ambiguous for file mutation; open one folder directly."));
            }
            keys.push(FolderKey {
                folder: folder.clone(),
                folded,
            });
        }
        let ops = FileOps::open_expected(&active.path, active.identity)?;
        Ok(Self {
            active,
            approved: keys,
            ops,
            rename: None,
        })
    }
    pub fn root(&self) -> &Path {
        &self.active.path
    }
    fn same_approval(&self, current: &ApprovedFolder, approved: &[ApprovedFolder]) -> bool {
        current == &self.active
            && approved.len() == self.approved.len()
            && self
                .approved
                .iter()
                .all(|root| approved.contains(&root.folder))
    }
    /// Require both lexical exact and conservative folded deepest owner to
    /// be the approved active root; never follow a path to discover another
    /// workspace. Existing component spelling is rechecked by FileOps.
    fn require_owner(&self, path: &Path) -> io::Result<Vec<String>> {
        let folded = absolute_key(path)?;
        let exact = self
            .approved
            .iter()
            .filter(|root| path.starts_with(&root.folder.path))
            .max_by_key(|root| root.folder.path.components().count());
        let approximate = self
            .approved
            .iter()
            .filter(|root| folded.starts_with(&root.folded))
            .max_by_key(|root| root.folded.len());
        if exact.is_none_or(|r| r.folder != self.active)
            || approximate.is_none_or(|r| r.folder != self.active)
        {
            return Err(invalid("This path belongs to another or ambiguous approved folder. Select that folder explicitly; cross-root mutations are not supported."));
        }
        Ok(folded)
    }
    fn target_path(&self, relative_path: &Path) -> io::Result<(PathBuf, Vec<String>)> {
        relative(relative_path)?;
        let absolute = self.active.path.join(relative_path);
        let key = self.require_owner(&absolute)?;
        let parent = absolute
            .parent()
            .ok_or_else(|| invalid("Missing operation parent."))?;
        self.require_owner(parent)?;
        // Do not move, recreate, or rename any approved nested root or an
        // ancestor of one, including ambiguous case/Unicode path spellings.
        // This works even if that nested root has disappeared or been swapped:
        // approval metadata itself blocks the mutation without probing it.
        if self.approved.iter().any(|root| {
            root.folder != self.active
                && (root.folder.path.starts_with(&absolute) || root.folded.starts_with(&key))
        }) {
            return Err(invalid("The operation overlaps an approved nested workspace folder. Remove/reselect that folder explicitly first."));
        }
        Ok((absolute, key))
    }
    /// For Rename, called as the user opens the dialog, before final submit.
    /// The actual source and its parent cannot be substituted behind the
    /// dialog. No file contents are read or changed.
    pub fn bind_rename_source(&mut self, from: &Path) -> io::Result<()> {
        if self.rename.is_some() {
            return Err(invalid(
                "Rename source is already selected; reopen the dialog.",
            ));
        }
        self.target_path(from)?;
        self.ops.verify()?;
        let parent = self.ops.parent_identity(from)?;
        let source = self.ops.inspect_existing(from)?;
        if self.ops.parent_identity(from)? != parent {
            return Err(io::Error::other(
                "Source directory changed; reopen the dialog.",
            ));
        }
        self.rename = Some(RenameSource {
            from: from.to_owned(),
            source,
            parent,
        });
        Ok(())
    }
    fn check_open_documents(
        &self,
        target: &Path,
        target_key: &[String],
        source: Option<(&Path, &[String], EntryKind)>,
        open: &[OpenDocument],
    ) -> io::Result<Vec<Retarget>> {
        if open.len() > MAX_OPEN {
            return Err(invalid(
                "Too many open working copies for a safely validated file mutation.",
            ));
        }
        let mut retarget = Vec::<Retarget>::new();
        let mut moved_keys = Vec::<Vec<String>>::new();
        for doc in open {
            let doc_key = absolute_key(&doc.path)
                .map_err(|_| open_conflict(doc, "ambiguous path spelling"))?;
            if let Some((from, from_key, kind)) = source {
                let lexical = doc.path == from
                    || (kind == EntryKind::Directory && doc.path.starts_with(from));
                let folded = doc_key == from_key
                    || (kind == EntryKind::Directory && doc_key.starts_with(from_key));
                if folded && !lexical {
                    return Err(open_conflict(
                        doc,
                        "source path alias; close/reconcile the alias before renaming",
                    ));
                }
                if lexical {
                    if kind == EntryKind::Directory && doc.path == from {
                        return Err(open_conflict(
                            doc,
                            "an open file occupies the source directory path",
                        ));
                    }
                    let tail = doc
                        .path
                        .strip_prefix(from)
                        .map_err(|_| invalid("Working copy path changed."))?;
                    let to = if tail.as_os_str().is_empty() {
                        target.to_owned()
                    } else {
                        target.join(tail)
                    };
                    let key = self.require_owner(&to)?;
                    if moved_keys.iter().any(|old| overlap(old, &key)) {
                        return Err(open_conflict(
                            doc,
                            "moved working-copy identity would collide with another copy",
                        ));
                    }
                    moved_keys.push(key);
                    retarget.push(Retarget {
                        from: doc.path.clone(),
                        to,
                    });
                    continue;
                }
                if overlap(&doc_key, from_key) {
                    return Err(open_conflict(
                        doc,
                        "source overlaps another working-copy path",
                    ));
                }
            }
            // Covers a dirty/clean destination whose disk file was deleted,
            // and real/case-only aliases or ancestors/descendants.
            if overlap(&doc_key, target_key) {
                return Err(open_conflict(
                    doc,
                    "destination overlaps an existing working copy",
                ));
            }
        }
        Ok(retarget)
    }
    /// Execute only after explicit dialog confirmation of displayed active root
    /// and paths. Pass the current approved root set and live working-copy
    /// paths on the owner thread; apply returned retargets in the same app
    /// transaction without replacing buffers. No ancestor other-root walk,
    /// cross-root move, overwrite or permanent delete.
    pub fn execute(
        &self,
        current: &ApprovedFolder,
        approved: &[ApprovedFolder],
        op: Mutation,
        to: &Path,
        open: &[OpenDocument],
        confirmed: bool,
    ) -> io::Result<Receipt> {
        if !confirmed {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Explorer file action was not confirmed.",
            ));
        }
        if !self.same_approval(current, approved) {
            return Err(invalid(
                "Workspace approval changed while the dialog was open; reopen the dialog.",
            ));
        }
        self.ops.verify()?;
        let (absolute_to, to_key) = self.target_path(to)?;
        // Preflight open/dirty collisions before any destination creation.
        // Native no-overwrite publication handles current disk conflicts.
        match op {
            Mutation::CreateFile | Mutation::CreateFolder => {
                if self.rename.is_some() {
                    return Err(invalid(
                        "The confirmed operation differs from the selected rename.",
                    ));
                }
                self.check_open_documents(&absolute_to, &to_key, None, open)?;
                let parent = self.ops.parent_identity(to)?;
                let change = match op {
                    Mutation::CreateFile => self.ops.create_file_expected(to, "", parent)?,
                    Mutation::CreateFolder => self.ops.create_dir_expected(to, parent)?,
                    Mutation::Rename { .. } => unreachable!(),
                };
                Ok(Receipt {
                    change,
                    retarget: Vec::new(),
                })
            }
            Mutation::Rename { from } => {
                let selected = self
                    .rename
                    .as_ref()
                    .filter(|selected| selected.from == from)
                    .ok_or_else(|| invalid("Select the exact rename source before confirming."))?;
                let (absolute_from, from_key) = self.target_path(&from)?;
                if self.ops.parent_identity(&from)? != selected.parent
                    || self.ops.inspect_existing(&from)? != selected.source
                {
                    return Err(io::Error::other(
                        "Rename source changed while the dialog was open; select it again.",
                    ));
                }
                let mut retarget = self.check_open_documents(
                    &absolute_to,
                    &to_key,
                    Some((&absolute_from, &from_key, selected.source.kind)),
                    open,
                )?;
                let to_parent = self.ops.parent_identity(to)?;
                let change = self.ops.rename_expected(
                    from,
                    to,
                    RenameIdentity {
                        source: selected.source,
                        from_parent: selected.parent,
                        to_parent,
                    },
                )?;
                if change.unchanged {
                    retarget.clear();
                }
                Ok(Receipt { change, retarget })
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::MetadataExt};
    struct Fixture {
        _temp: tempfile::TempDir,
        root: PathBuf,
        folders: Vec<ApprovedFolder>,
        _approved: fe_multiroot::Workspace,
    }
    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            for p in ["a", "a/container/Nested", "b"] {
                fs::create_dir_all(root.join(p)).unwrap();
            }
            let draft = fe_multiroot::WorkspaceDraft::parse(
                &root.join("test.code-workspace"),
                r#"{"folders":[{"path":"a"},{"path":"a/container/Nested"},{"path":"b"}]}"#,
            )
            .unwrap();
            let ids: Vec<_> = draft.candidates().iter().map(|c| c.id()).collect();
            let approved = draft.activate(&ids).unwrap();
            let folders = approved
                .roots()
                .iter()
                .map(|r| ApprovedFolder {
                    id: Some(r.id()),
                    path: r.canonical_path().to_owned(),
                    identity: (r.identity().device, r.identity().inode),
                })
                .collect();
            Self {
                _temp: temp,
                root,
                folders,
                _approved: approved,
            }
        }
        fn scope(&self, index: usize) -> MutationScope {
            MutationScope::new(self.folders[index].clone(), &self.folders).unwrap()
        }
        fn put(&self, path: &str, bytes: &[u8]) -> PathBuf {
            let p = self.root.join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, bytes).unwrap();
            p
        }
        fn exec(
            &self,
            scope: &MutationScope,
            index: usize,
            op: Mutation,
            to: &str,
            open: &[OpenDocument],
        ) -> io::Result<Receipt> {
            scope.execute(
                &self.folders[index],
                &self.folders,
                op,
                Path::new(to),
                open,
                true,
            )
        }
    }
    fn doc(path: PathBuf, dirty: bool) -> OpenDocument {
        OpenDocument { path, dirty }
    }
    #[test]
    fn actual_create_uses_only_active_approved_folder_and_explicit_confirmation() {
        let f = Fixture::new();
        let scope = f.scope(0);
        assert_eq!(scope.root(), f.root.join("a"));
        assert!(scope
            .execute(
                &f.folders[0],
                &f.folders,
                Mutation::CreateFile,
                Path::new("cancelled"),
                &[],
                false
            )
            .is_err());
        assert!(!f.root.join("a/cancelled").exists());
        let result = f
            .exec(&scope, 0, Mutation::CreateFolder, "created", &[])
            .unwrap();
        assert_eq!(result.change.kind, EntryKind::Directory);
        let receipt = f
            .exec(&scope, 0, Mutation::CreateFile, "created/file.txt", &[])
            .unwrap();
        assert_eq!(receipt.change.kind, EntryKind::File);
        assert_eq!(fs::read(f.root.join("a/created/file.txt")).unwrap(), b"");
        assert!(receipt.retarget.is_empty());
        assert!(!f.root.join("b/created").exists());
        for p in [
            "../b/escape",
            "container/Nested/blocked",
            "container/nested/alias",
            "created//bad",
            "/outside",
            "./bad",
        ] {
            assert!(
                f.exec(&scope, 0, Mutation::CreateFile, p, &[]).is_err(),
                "{p}"
            );
        }
        assert!(!f.root.join("b/escape").exists());
        assert!(!f.root.join("a/container/Nested/blocked").exists());
        assert!(!f.root.join("a/container/Nested/alias").exists());
        // Active approved nested folder can create within itself.
        let nested = f.scope(1);
        f.exec(&nested, 1, Mutation::CreateFile, "within", &[])
            .unwrap();
        assert!(f.root.join("a/container/Nested/within").exists());
    }
    #[test]
    fn rename_cannot_move_approved_nested_root_or_ancestor() {
        let f = Fixture::new();
        let mut scope = f.scope(0);
        assert!(scope.bind_rename_source(Path::new("container")).is_err());
        assert!(scope
            .bind_rename_source(Path::new("container/Nested"))
            .is_err());
        assert!(scope
            .bind_rename_source(Path::new("container/nested"))
            .is_err());
        let path = f.put("a/source.txt", b"data");
        scope.bind_rename_source(Path::new("source.txt")).unwrap();
        for to in [
            "container/Nested/target",
            "container/nested/target",
            "container",
            "../b/target",
        ] {
            assert!(
                f.exec(
                    &scope,
                    0,
                    Mutation::Rename {
                        from: "source.txt".into()
                    },
                    to,
                    &[]
                )
                .is_err(),
                "{to}"
            );
        }
        assert_eq!(fs::read(path).unwrap(), b"data");
        assert!(f.root.join("a/container/Nested").is_dir());
    }
    #[test]
    fn rename_retarget_preserves_dirty_open_source_and_real_disk_bytes() {
        let f = Fixture::new();
        let source = f.put("a/old/source.rs", b"saved bytes");
        let other = f.put("b/other.rs", b"other");
        fs::create_dir(f.root.join("a/new")).unwrap();
        let mut scope = f.scope(0);
        scope
            .bind_rename_source(Path::new("old/source.rs"))
            .unwrap();
        let receipt = f
            .exec(
                &scope,
                0,
                Mutation::Rename {
                    from: "old/source.rs".into(),
                },
                "new/source.rs",
                &[doc(source.clone(), true), doc(other.clone(), true)],
            )
            .unwrap();
        let dest = f.root.join("a/new/source.rs");
        assert_eq!(
            receipt.retarget,
            vec![Retarget {
                from: source.clone(),
                to: dest.clone()
            }]
        );
        assert_eq!(fs::read(&dest).unwrap(), b"saved bytes");
        assert!(!source.exists());
        assert_eq!(fs::read(other).unwrap(), b"other");
    }
    #[test]
    fn directory_rename_retargets_each_open_descendant_once() {
        let f = Fixture::new();
        let a = f.put("a/source/a.rs", b"a");
        let b = f.put("a/source/sub/b.rs", b"b");
        let mut scope = f.scope(0);
        scope.bind_rename_source(Path::new("source")).unwrap();
        let receipt = f
            .exec(
                &scope,
                0,
                Mutation::Rename {
                    from: "source".into(),
                },
                "destination",
                &[doc(a.clone(), true), doc(b.clone(), false)],
            )
            .unwrap();
        assert_eq!(
            receipt.retarget,
            vec![
                Retarget {
                    from: a,
                    to: f.root.join("a/destination/a.rs")
                },
                Retarget {
                    from: b,
                    to: f.root.join("a/destination/sub/b.rs")
                },
            ]
        );
        assert_eq!(
            fs::read(f.root.join("a/destination/sub/b.rs")).unwrap(),
            b"b"
        );
        assert!(!f.root.join("a/source").exists());
    }
    #[test]
    fn dirty_deleted_destination_and_open_alias_collisions_refused() {
        let f = Fixture::new();
        let source = f.put("a/source.rs", b"original");
        let dirty_target = doc(f.root.join("a/Target.rs"), true);
        let dirty_descendant = doc(f.root.join("a/new-folder/deleted.rs"), true);
        let mut scope = f.scope(0);
        assert!(f
            .exec(
                &scope,
                0,
                Mutation::CreateFile,
                "target.rs",
                std::slice::from_ref(&dirty_target)
            )
            .is_err());
        assert!(f
            .exec(
                &scope,
                0,
                Mutation::CreateFolder,
                "new-folder",
                &[dirty_descendant]
            )
            .is_err());
        scope.bind_rename_source(Path::new("source.rs")).unwrap();
        let e = f
            .exec(
                &scope,
                0,
                Mutation::Rename {
                    from: "source.rs".into(),
                },
                "target.rs",
                &[dirty_target],
            )
            .unwrap_err();
        assert!(e.to_string().contains("Unsaved working copy"));
        let alias = doc(f.root.join("a/SOURCE.rs"), true);
        assert!(f
            .exec(
                &scope,
                0,
                Mutation::Rename {
                    from: "source.rs".into()
                },
                "moved.rs",
                &[alias]
            )
            .is_err());
        assert_eq!(fs::read(source).unwrap(), b"original");
        assert!(!f.root.join("a/target.rs").exists());
        assert!(!f.root.join("a/moved.rs").exists());
    }
    #[test]
    fn unicode_normalized_open_copy_alias_is_conservatively_refused() {
        let f = Fixture::new();
        let scope = f.scope(0);
        let opened = doc(f.root.join("a/e\u{301}.rs"), true);
        assert!(f
            .exec(&scope, 0, Mutation::CreateFile, "é.rs", &[opened])
            .is_err());
        assert_eq!(fs::read_dir(f.root.join("a")).unwrap().count(), 1);
    }
    #[test]
    fn scope_or_root_replacement_after_prompt_refuses_actual_mutation() {
        let f = Fixture::new();
        let scope = f.scope(0);
        assert!(f
            .exec(&scope, 2, Mutation::CreateFile, "wrong", &[])
            .is_err());
        let root = f.root.join("a");
        let old = f.root.join("parked");
        fs::rename(&root, &old).unwrap();
        fs::create_dir(&root).unwrap();
        assert!(f
            .exec(&scope, 0, Mutation::CreateFile, "wrong", &[])
            .is_err());
        assert!(!root.join("wrong").exists());
        assert!(!old.join("wrong").exists());
        assert!(!f.root.join("b/wrong").exists());
    }
    #[test]
    fn newly_approved_generation_with_same_paths_cannot_reuse_old_prompt() {
        let f = Fixture::new();
        let scope = f.scope(0);
        let d = fe_multiroot::WorkspaceDraft::parse(
            &f.root.join("other.code-workspace"),
            r#"{"folders":[{"path":"a"},{"path":"a/container/Nested"},{"path":"b"}]}"#,
        )
        .unwrap();
        let ids: Vec<_> = d.candidates().iter().map(|c| c.id()).collect();
        let new = d.activate(&ids).unwrap();
        let roots: Vec<_> = new
            .roots()
            .iter()
            .map(|r| ApprovedFolder {
                id: Some(r.id()),
                path: r.canonical_path().to_owned(),
                identity: (r.identity().device, r.identity().inode),
            })
            .collect();
        assert!(scope
            .execute(
                &roots[0],
                &roots,
                Mutation::CreateFile,
                Path::new("wrong"),
                &[],
                true
            )
            .is_err());
        assert!(!f.root.join("a/wrong").exists());
    }
    #[test]
    fn selected_rename_source_replacement_while_prompt_open_refused() {
        let f = Fixture::new();
        let path = f.put("a/source", b"old");
        let mut scope = f.scope(0);
        scope.bind_rename_source(Path::new("source")).unwrap();
        fs::rename(&path, f.root.join("prior")).unwrap();
        fs::write(&path, b"replacement").unwrap();
        assert!(f
            .exec(
                &scope,
                0,
                Mutation::Rename {
                    from: "source".into()
                },
                "target",
                &[]
            )
            .is_err());
        assert_eq!(fs::read(path).unwrap(), b"replacement");
        assert_eq!(fs::read(f.root.join("prior")).unwrap(), b"old");
        assert!(!f.root.join("a/target").exists());
    }
    #[test]
    fn rename_never_overwrites_existing_disk_target_or_follows_link() {
        let f = Fixture::new();
        let source = f.put("a/source", b"original");
        let target = f.put("a/target", b"existing");
        std::os::unix::fs::symlink(f.root.join("b"), f.root.join("a/linked")).unwrap();
        let mut scope = f.scope(0);
        scope.bind_rename_source(Path::new("source")).unwrap();
        assert!(f
            .exec(
                &scope,
                0,
                Mutation::Rename {
                    from: "source".into()
                },
                "target",
                &[]
            )
            .is_err());
        assert!(f
            .exec(
                &scope,
                0,
                Mutation::Rename {
                    from: "source".into()
                },
                "linked/moved",
                &[]
            )
            .is_err());
        assert_eq!(fs::read(source).unwrap(), b"original");
        assert_eq!(fs::read(target).unwrap(), b"existing");
        assert!(!f.root.join("b/moved").exists());
    }
    #[test]
    fn singleton_ordinary_root_uses_same_held_expected_identity() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let m = fs::metadata(&root).unwrap();
        let selected = ApprovedFolder {
            id: None,
            path: root.clone(),
            identity: (m.dev(), m.ino()),
        };
        let scope = MutationScope::new(selected.clone(), std::slice::from_ref(&selected)).unwrap();
        scope
            .execute(
                &selected,
                std::slice::from_ref(&selected),
                Mutation::CreateFile,
                Path::new("ordinary.txt"),
                &[],
                true,
            )
            .unwrap();
        assert_eq!(fs::read(root.join("ordinary.txt")).unwrap(), b"");
    }
}
