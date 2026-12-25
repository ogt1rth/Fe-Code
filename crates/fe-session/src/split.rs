//! Data-only split-session metadata inspired by Code-OSS editorPart.ts
//! createState/saveState and editorGroupModel.ts serialize/deserialize.
//! Copyright (c) Microsoft Corporation. All rights reserved.
//! MIT: see LICENSE-CODE-OSS.txt. The application, not this crate, verifies
//! selected directory/file identities, exact source contents and consent.
//! No buffers, process-local IDs, task state, or credentials are persisted.

use super::{validate_absolute, validate_relative, Selection, SessionError, MAX_SELECTION_INDEX};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, path::PathBuf};

pub const MAX_SPLIT_GROUPS: usize = 16;
pub const MAX_SPLIT_VIEWS: usize = 256;
pub const MAX_SPLIT_COPIES: usize = super::MAX_TABS;
pub const MAX_SPLIT_COPY_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_SPLIT_BYTES: u64 = 32 * 1024 * 1024;

fn invalid(msg: &'static str) -> SessionError {
    SessionError::Invalid(msg)
}

/// Descriptor metadata, not an authority to resolve/open a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileIdentity {
    pub device: u64,
    pub inode: u64,
}
impl From<(u64, u64)> for FileIdentity {
    fn from((device, inode): (u64, u64)) -> Self {
        Self { device, inode }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedCopy {
    pub path: PathBuf,
    pub identity: FileIdentity,
    pub bytes: u64,
    /// Preserve native renderer and horizontal-coordinate units even if a
    /// previously promoted file shrank below the ordinary threshold.
    pub virtualized: bool,
    /// SHA-256 of the exact previously reviewed clean disk text. Not a text
    /// cache: restore has to read the current file and verify this digest.
    pub sha256: [u8; 32],
}

/// Bounded, ordinary integrity fingerprint. Caller supplies only the
/// explicitly scoped file already obtained from its checked descriptor.
pub fn fingerprint(bytes: &[u8]) -> Result<[u8; 32], SessionError> {
    if bytes.len() as u128 > MAX_SPLIT_COPY_BYTES as u128 {
        return Err(invalid("Source exceeds split-session fingerprint limit."));
    }
    Ok(Sha256::digest(bytes).into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitAxis {
    Horizontal,
    Vertical,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SavedLayout {
    Group {
        group: usize,
    },
    Split {
        axis: SplitAxis,
        first_per_mille: u16,
        first: Box<SavedLayout>,
        second: Box<SavedLayout>,
    },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedScroll {
    /// Logical source row, not a layout-specific wrapped row.
    pub first_row: usize,
    pub within_row: f32,
    /// UI points for a small native view; integer scalar-column origin for
    /// a virtual view (as declared on its canonical SavedCopy).
    pub horizontal: f32,
}
impl SavedScroll {
    fn validate(self) -> Result<(), SessionError> {
        if self.first_row > MAX_SELECTION_INDEX
            || !self.within_row.is_finite()
            || !(0.0..=1e6).contains(&self.within_row)
            || !self.horizontal.is_finite()
            || !(0.0..=MAX_SELECTION_INDEX as f32).contains(&self.horizontal)
        {
            return Err(invalid("Saved view scroll is out of bounds."));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedView {
    /// Index into the single canonical copy table.
    pub copy: usize,
    pub selection: Selection,
    pub scroll: SavedScroll,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedGroup {
    /// Ordered visual tabs; no copy appears twice in the same group.
    pub views: Vec<SavedView>,
    pub active_view: Option<usize>,
    /// Most-recent tab indices, first entry is the active view.
    pub mru: Vec<usize>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditorSession {
    pub layout: SavedLayout,
    pub groups: Vec<SavedGroup>,
    pub active_group: usize,
    pub mru: Vec<usize>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SplitWorkspaceSession {
    pub root: PathBuf,
    pub root_identity: FileIdentity,
    pub copies: Vec<SavedCopy>,
    pub editors: EditorSession,
}

fn permutation(mru: &[usize], count: usize, active: Option<usize>) -> bool {
    mru.len() == count
        && active == mru.first().copied()
        && mru.iter().all(|i| *i < count)
        && mru.iter().copied().collect::<BTreeSet<_>>().len() == count
}
fn walk_layout(
    node: &SavedLayout,
    depth: usize,
    count: usize,
    leaves: &mut BTreeSet<usize>,
) -> Result<(), SessionError> {
    if depth > MAX_SPLIT_GROUPS {
        return Err(invalid("Saved editor layout is too deep."));
    }
    match node {
        SavedLayout::Group { group } => {
            if *group >= count || !leaves.insert(*group) {
                return Err(invalid("Unknown or repeated saved layout group."));
            }
        }
        SavedLayout::Split {
            first_per_mille,
            first,
            second,
            ..
        } => {
            if !(100..=900).contains(first_per_mille) {
                return Err(invalid("Saved split size is out of bounds."));
            }
            walk_layout(first, depth + 1, count, leaves)?;
            walk_layout(second, depth + 1, count, leaves)?;
        }
    }
    Ok(())
}

impl EditorSession {
    /// Validate full layout/ref integrity before allocating actual working
    /// copies or constructing native view IDs.
    pub fn validate(&self, copies: usize) -> Result<(), SessionError> {
        let count = self.groups.len();
        if count == 0
            || count > MAX_SPLIT_GROUPS
            || copies > MAX_SPLIT_COPIES
            || !permutation(&self.mru, count, Some(self.active_group))
        {
            return Err(invalid("Invalid saved editor groups or active group."));
        }
        let mut leaves = BTreeSet::new();
        walk_layout(&self.layout, 1, count, &mut leaves)?;
        if leaves.len() != count {
            return Err(invalid(
                "Saved layout does not contain every group exactly once.",
            ));
        }
        let mut total = 0usize;
        let mut referenced = BTreeSet::new();
        for group in &self.groups {
            total = total.saturating_add(group.views.len());
            if total > MAX_SPLIT_VIEWS
                || !permutation(&group.mru, group.views.len(), group.active_view)
            {
                return Err(invalid("Too many or invalid saved editor views."));
            }
            let mut seen = BTreeSet::new();
            for view in &group.views {
                if view.copy >= copies || !seen.insert(view.copy) {
                    return Err(invalid("Unknown or repeated working copy in one group."));
                }
                referenced.insert(view.copy);
                if view.selection.anchor > MAX_SELECTION_INDEX
                    || view.selection.head > MAX_SELECTION_INDEX
                {
                    return Err(invalid("Saved editor selection is out of bounds."));
                }
                view.scroll.validate()?;
            }
        }
        if referenced.len() != copies {
            return Err(invalid("Saved working copy has no editor view."));
        }
        Ok(())
    }
}

impl SplitWorkspaceSession {
    pub fn validate(&self) -> Result<(), SessionError> {
        validate_absolute(&self.root)?;
        self.editors.validate(self.copies.len())?;
        let mut paths = BTreeSet::new();
        let mut identities = BTreeSet::new();
        let mut total = 0u64;
        for view in self.editors.groups.iter().flat_map(|g| &g.views) {
            let copy = &self.copies[view.copy];
            if (copy.virtualized && view.scroll.horizontal.fract() != 0.0)
                || (!copy.virtualized && view.scroll.horizontal > 1e6)
            {
                return Err(invalid(
                    "Saved horizontal scroll units do not match the renderer.",
                ));
            }
        }
        for copy in &self.copies {
            validate_relative(&copy.path)?;
            if !paths.insert(&copy.path) || !identities.insert(copy.identity) {
                return Err(invalid("Repeated path or physical working-copy identity."));
            }
            total = total
                .checked_add(copy.bytes)
                .ok_or(invalid("Saved copy budget overflow."))?;
            if copy.bytes > MAX_SPLIT_COPY_BYTES || total > MAX_SPLIT_BYTES {
                return Err(invalid("Saved copy byte budget exceeded."));
            }
        }
        Ok(())
    }
}
