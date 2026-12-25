//! Native editor-group coordinator over the existing single-owner App
//! Vec<Tab> working-copy store. Each group tab references one actual Model;
//! per-view cursor/scroll/virtual-renderer state has its own identity. No
//! filesystem reads, saved-baseline copies, independent dirty buffers or
//! automatic navigation. Only adopt after the native renderer and command
//! paths use these views instead of Tab.viewport / old editor widget IDs.
use super::{
    model::{Tab, VIRTUAL_THRESHOLD},
    resource_id::same_or_ambiguous_path,
    virtual_editor::{Pos, State},
};
use fe_buffer::{AppliedEdit, Document};
use fe_editor_groups::{
    Axis, CloseResult, Direction, DiscardApproval, EditorGroups, Error as CoreError, Group,
    GroupId, Layout, MoveResult, OpenOptions, OpenResult, SplitMode, SplitResult, TabId,
    WorkingCopyId, WorkingCopyState,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::{Component, Path, PathBuf},
};

#[derive(Debug)]
pub enum Error {
    Core(CoreError),
    InvalidStore(&'static str),
    UnknownDocument(u64),
    UnknownView(TabId),
    DuplicateCopy(u64),
    StaleView,
    CounterExhausted,
    NotApproved,
    StaleMutation,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Core(e) => e.fmt(f),
            Self::InvalidStore(s) => write!(f, "Editor working-copy consistency: {s}"),
            Self::UnknownDocument(id) => write!(f, "Unknown working-copy record {id}"),
            Self::UnknownView(id) => write!(f, "Unknown editor view {}", id.get()),
            Self::DuplicateCopy(id) => write!(
                f,
                "Working copy already open ({id}); existing model retained"
            ),
            Self::StaleView => f.write_str("Editor view or document revision is stale"),
            Self::CounterExhausted => f.write_str("Working-copy epoch exhausted"),
            Self::NotApproved => f.write_str("The exact editor action was not explicitly approved"),
            Self::StaleMutation => {
                f.write_str("The working copy changed after the operation was prepared")
            }
        }
    }
}
impl std::error::Error for Error {}
impl From<CoreError> for Error {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}
type Result<T> = std::result::Result<T, Error>;

/// Authoritative exact in-memory document identity and mutation revision.
/// Document instance identity is non-reused even when a model is replaced
/// with different text having the same revision/mutation epoch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DocumentStamp {
    pub instance: u64,
    pub revision: u64,
    pub change_epoch: u64,
    pub bytes: usize,
}
impl DocumentStamp {
    pub fn capture(doc: &Document) -> Self {
        Self {
            instance: doc.instance_id(),
            revision: doc.revision(),
            change_epoch: doc.change_epoch(),
            bytes: doc.len_bytes(),
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollAnchor {
    /// First visible logical row, not a wrapped/rendered row index.
    pub first_row: usize,
    /// Small-editor fractional row/pixel offset and horizontal pixel offset.
    /// Existing actual virtual State retains its own fractional scroll.
    pub within_row: f32,
    pub horizontal: f32,
}
impl ScrollAnchor {
    fn clamped(mut self, doc: &Document) -> Self {
        self.first_row = self.first_row.min(doc.line_count().saturating_sub(1));
        let clamp = |v: f32| if v.is_finite() { v.clamp(0., 1e6) } else { 0. };
        self.within_row = clamp(self.within_row);
        self.horizontal = clamp(self.horizontal);
        self
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewInput {
    /// Directed Unicode scalar endpoints, anchor then head.
    pub anchor: usize,
    pub head: usize,
    pub scroll: ScrollAnchor,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewToken {
    pub view: TabId,
    pub working_copy: WorkingCopyId,
    pub document_id: u64,
    pub stamp: DocumentStamp,
    pub generation: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewHandle {
    pub group: GroupId,
    pub view: TabId,
    pub working_copy: WorkingCopyId,
    /// Stable App Tab.id of the one canonical Model.
    pub document_id: u64,
    /// Current position in App's working-copy Vec; never persist this index.
    pub index: usize,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OpenView {
    pub handle: ViewHandle,
    pub created_view: bool,
    pub created_copy: bool,
}
struct CopyRecord {
    stable_id: u64,
    path: Option<PathBuf>,
    file_identity: Option<(u64, u64)>,
    stamp: DocumentStamp,
    /// Monotonic per-record generation across *all* edits and replacements;
    /// core dirty-close tokens use this, not just Document.revision().
    generation: u64,
    virtualized: bool,
}
impl CopyRecord {
    fn new(tab: &Tab) -> Self {
        Self {
            stable_id: tab.id,
            path: tab.path.clone(),
            file_identity: tab.file_identity,
            stamp: DocumentStamp::capture(&tab.model.doc),
            generation: 1,
            virtualized: tab.model.is_virtualized(),
        }
    }
    fn identity_matches(&self, tab: &Tab) -> bool {
        self.stable_id == tab.id && self.path == tab.path && self.file_identity == tab.file_identity
    }
}
#[derive(Clone, Copy)]
struct Anchors {
    anchor: usize,
    head: usize,
    top: usize,
}
impl Anchors {
    fn from_input(input: ViewInput, doc: &Document) -> Self {
        let scroll = input.scroll.clamped(doc);
        Self {
            anchor: scalar_byte(doc, input.anchor),
            head: scalar_byte(doc, input.head),
            top: doc.line_start_byte(scroll.first_row).unwrap_or(0),
        }
    }
    fn input(self, scroll: ScrollAnchor, doc: &Document) -> ViewInput {
        ViewInput {
            anchor: to_scalar(doc, self.anchor),
            head: to_scalar(doc, self.head),
            scroll: ScrollAnchor {
                first_row: doc
                    .byte_to_position(caret_byte(doc, self.top))
                    .map_or(0, |p| p.line),
                ..scroll
            }
            .clamped(doc),
        }
    }
    fn remap(self, edit: Option<&AppliedEdit>, doc: &Document) -> Self {
        if let Some(edit) = edit {
            let low = self.anchor.min(self.head);
            let high = self.anchor.max(self.head);
            let old = &edit.old_range;
            // Do not keep an ambiguous selection spanning another view's
            // replacement/insertion; collapse instead of later overwriting
            // text the user never selected in this view.
            let overlap = low != high && old.start < high && old.end > low;
            let (anchor, head) = if low == high || overlap {
                let caret = map_point(self.head, edit);
                (caret, caret)
            } else if old.end <= low {
                (map_point(self.anchor, edit), map_point(self.head, edit))
            } else {
                // Edit starts at/after the selection's upper boundary.
                (self.anchor, self.head)
            };
            Self {
                anchor: caret_byte(doc, anchor),
                head: caret_byte(doc, head),
                top: caret_byte(doc, map_point(self.top, edit)),
            }
        } else {
            // Undo/redo, multiple edits, oversized discarded history, or a
            // replaced document cannot safely retain old selected ranges.
            let head = caret_byte(doc, self.head);
            Self {
                anchor: head,
                head,
                top: caret_byte(doc, self.top),
            }
        }
    }
}
fn map_point(point: usize, edit: &AppliedEdit) -> usize {
    let r = &edit.old_range;
    if point < r.start {
        point
    } else if point >= r.end {
        r.start
            .saturating_add(edit.inserted_bytes)
            .saturating_add(point - r.end)
    } else {
        r.start.saturating_add(edit.inserted_bytes)
    }
}
fn caret_byte(doc: &Document, requested: usize) -> usize {
    let mut byte = requested.min(doc.len_bytes());
    // Round down a split Unicode scalar or CRLF midpoint, without walking
    // the document or materializing text.
    for _ in 0..=4 {
        if doc.byte_to_position(byte).is_ok() {
            return byte;
        }
        if byte == 0 {
            break;
        }
        byte -= 1;
    }
    0
}
fn scalar_byte(doc: &Document, scalar: usize) -> usize {
    caret_byte(
        doc,
        doc.char_to_byte(scalar.min(doc.len_chars())).unwrap_or(0),
    )
}
fn to_scalar(doc: &Document, byte: usize) -> usize {
    doc.byte_to_char(caret_byte(doc, byte)).unwrap_or(0)
}
fn position(doc: &Document, byte: usize) -> Pos {
    let byte = caret_byte(doc, byte);
    let row = doc.byte_to_position(byte).map_or(0, |p| p.line);
    Pos {
        row,
        col: to_scalar(doc, byte).saturating_sub(doc.line_start_char(row).unwrap_or(0)),
    }
}
fn immediate_edit(old: DocumentStamp, new: DocumentStamp, doc: &Document) -> Option<AppliedEdit> {
    if old.instance != new.instance || old.change_epoch.checked_add(1) != Some(new.change_epoch) {
        return None;
    }
    let edit = doc.last_edit()?;
    if edit.before_revision != old.revision
        || edit.after_revision != new.revision
        || edit.old_range.end > old.bytes
        || old
            .bytes
            .checked_sub(edit.old_range.len())?
            .checked_add(edit.inserted_bytes)?
            != new.bytes
    {
        return None;
    }
    Some(edit)
}

pub struct EditorView {
    id: TabId,
    copy: WorkingCopyId,
    generation: u64,
    anchors: Anchors,
    scroll: ScrollAnchor,
    // The actual native virtual-editor per-view state, moved once from legacy
    // Tab.viewport or freshly allocated for a new group view. Never cloned.
    virtual_state: Option<State>,
    restore_pending: bool,
}
impl EditorView {
    fn new(
        id: TabId,
        copy: WorkingCopyId,
        generation: u64,
        input: ViewInput,
        doc: &Document,
        virtual_state: Option<State>,
    ) -> Self {
        let mut this = Self {
            id,
            copy,
            generation,
            anchors: Anchors::from_input(input, doc),
            scroll: input.scroll.clamped(doc),
            virtual_state,
            restore_pending: true,
        };
        this.restore_virtual(doc);
        this
    }
    pub fn id(&self) -> TabId {
        self.id
    }
    pub fn working_copy(&self) -> WorkingCopyId {
        self.copy
    }
    pub fn virtual_state(&self) -> Option<&State> {
        self.virtual_state.as_ref()
    }
    pub fn virtual_state_mut(&mut self) -> Option<&mut State> {
        self.virtual_state.as_mut()
    }
    pub fn is_virtual(&self) -> bool {
        self.virtual_state.is_some()
    }
    pub fn positions(&self, doc: &Document) -> ViewInput {
        self.anchors.input(self.scroll, doc)
    }
    /// Small renderer restores egui cursor + scroll from returned logical
    /// coordinates, using per-view widget IDs; virtual State retains its
    /// own viewport directly and already has remapped endpoints/top.
    pub fn take_restore(&mut self, doc: &Document) -> Option<ViewInput> {
        std::mem::take(&mut self.restore_pending).then(|| self.positions(doc))
    }
    fn restore_virtual(&mut self, doc: &Document) {
        if let Some(state) = self.virtual_state.as_mut() {
            // Assign endpoints with no forced caret reveal, keeping independent
            // viewport scroll. Existing State retains its fractional position.
            state.anchor = position(doc, self.anchors.anchor);
            state.head = position(doc, self.anchors.head);
            state.restore_first_row(self.scroll.first_row);
        }
    }
    fn refresh(
        &mut self,
        doc: &Document,
        edit: Option<&AppliedEdit>,
        generation: u64,
        virtualized: bool,
    ) {
        self.anchors = self.anchors.remap(edit, doc);
        self.scroll = self.anchors.input(self.scroll, doc).scroll;
        self.generation = generation;
        if virtualized && self.virtual_state.is_none() {
            self.virtual_state = Some(State::default());
        } else if !virtualized {
            self.virtual_state = None;
        }
        self.restore_virtual(doc);
        self.restore_pending = true;
    }
    fn record(&mut self, input: ViewInput, doc: &Document, generation: u64) {
        self.anchors = Anchors::from_input(input, doc);
        self.scroll = input.scroll.clamped(doc);
        self.generation = generation;
        self.restore_pending = false;
    }
}
pub struct ResolvedView<'copy, 'view> {
    pub handle: ViewHandle,
    pub token: ViewToken,
    pub focused: bool,
    /// The canonical actual working copy, unique across all groups.
    pub copy: &'copy mut Tab,
    pub view: &'view mut EditorView,
}
pub struct AddRejected {
    pub error: Error,
    /// Preserve staged data on any rejection, even if it unexpectedly dirty.
    pub copy: Box<Tab>,
}
impl fmt::Debug for AddRejected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AddRejected")
            .field("error", &self.error)
            .field("document_id", &self.copy.id)
            .finish()
    }
}
#[derive(Debug, Eq, PartialEq)]
pub struct ReleasedCopy {
    pub document_id: u64,
    pub path: Option<PathBuf>,
}
#[derive(Debug, Default, Eq, PartialEq)]
pub struct CloseReceipt {
    pub closed_views: Vec<TabId>,
    pub released: Vec<ReleasedCopy>,
    pub removed_group: Option<GroupId>,
}
/// One explicit clean reload decision. The token captures the exact stable
/// copy and its current model generation; caller reads a scoped replacement
/// only after preparing this token, then commits on the owning UI thread.
#[derive(Debug)]
pub struct ReloadToken {
    copy: WorkingCopyId,
    document_id: u64,
    path: PathBuf,
    identity: Option<(u64, u64)>,
    stamp: DocumentStamp,
    generation: u64,
}
impl ReloadToken {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn document_id(&self) -> u64 {
        self.document_id
    }
}
#[derive(Debug, Eq, PartialEq)]
pub struct ReloadReceipt {
    pub document_id: u64,
    pub working_copy: WorkingCopyId,
    pub path: PathBuf,
    pub previous_instance: u64,
    pub replacement: DocumentStamp,
    pub views: Vec<TabId>,
}
#[derive(Debug)]
struct RenameEntry {
    copy: WorkingCopyId,
    document_id: u64,
    from: PathBuf,
    to: PathBuf,
    identity: Option<(u64, u64)>,
    stamp: DocumentStamp,
    generation: u64,
}
/// Prepared metadata-only retarget transaction for one scoped path-prefix
/// rename. Does not authorize or perform any filesystem operation.
#[derive(Debug)]
pub struct RenamePlan {
    entries: Vec<RenameEntry>,
}
impl RenamePlan {
    pub fn expected(&self) -> impl Iterator<Item = (&Path, &Path)> {
        self.entries
            .iter()
            .map(|e| (e.from.as_path(), e.to.as_path()))
    }
}
#[derive(Debug, Eq, PartialEq)]
pub struct RenameReceipt {
    pub document_id: u64,
    pub working_copy: WorkingCopyId,
    pub from: PathBuf,
    pub to: PathBuf,
}
#[derive(Debug)]
pub enum CloseDecision {
    Closed(CloseReceipt),
    NeedsDiscard(ViewCloseToken),
}
#[derive(Debug, Eq, PartialEq)]
pub struct DirtyClose {
    pub document_id: u64,
    pub path: Option<PathBuf>,
}
#[derive(Debug, Eq, PartialEq)]
struct CloseViewKey {
    view: TabId,
    group: GroupId,
    copy: WorkingCopyId,
}
#[derive(Debug, Eq, PartialEq)]
struct CloseCopyKey {
    copy: WorkingCopyId,
    document_id: u64,
    stamp: DocumentStamp,
    state: WorkingCopyState,
    refs: Vec<(GroupId, TabId)>,
}
#[derive(Debug, Eq, PartialEq)]
struct CloseCapture {
    views: Vec<CloseViewKey>,
    copies: Vec<CloseCopyKey>,
}
#[derive(Debug)]
enum CloseTarget {
    Views(Vec<TabId>),
    Group(GroupId),
}
/// A discard decision is tied to all requested views and affected copy
/// reference membership, not merely the dirty working-copy ID. Moving,
/// splitting, closing or editing after the prompt makes confirmation stale.
#[derive(Debug)]
pub struct ViewCloseToken {
    target: CloseTarget,
    capture: CloseCapture,
    required: Vec<DiscardApproval>,
    dirty: Vec<DirtyClose>,
}
impl ViewCloseToken {
    pub fn dirty_documents(&self) -> &[DirtyClose] {
        &self.dirty
    }
    pub fn views(&self) -> impl Iterator<Item = TabId> + '_ {
        self.capture.views.iter().map(|v| v.view)
    }
}

pub struct GroupWorkspace {
    groups: EditorGroups,
    records: BTreeMap<WorkingCopyId, CopyRecord>,
    by_stable: BTreeMap<u64, WorkingCopyId>,
    views: BTreeMap<TabId, EditorView>,
}
impl Default for GroupWorkspace {
    fn default() -> Self {
        Self {
            groups: EditorGroups::new(),
            records: BTreeMap::new(),
            by_stable: BTreeMap::new(),
            views: BTreeMap::new(),
        }
    }
}
/// Portable editor metadata plus an in-memory-only identity guard. Live
/// IDs are never serialized; they ensure a queued session action cannot
/// silently target a newly replaced view with equivalent-looking metadata.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SessionShape {
    pub editors: fe_session::EditorSession,
    layout_identity: Layout,
    views_identity: Vec<Vec<(TabId, WorkingCopyId, u64)>>,
}

fn portable_layout(
    layout: &Layout,
    indices: &BTreeMap<GroupId, usize>,
) -> Result<fe_session::SavedLayout> {
    use fe_session::{SavedLayout, SplitAxis};
    Ok(match layout {
        Layout::Group(id) => SavedLayout::Group {
            group: *indices
                .get(id)
                .ok_or(Error::InvalidStore("layout group missing"))?,
        },
        Layout::Split {
            axis,
            first_per_mille,
            first,
            second,
            ..
        } => SavedLayout::Split {
            axis: match axis {
                Axis::Horizontal => SplitAxis::Horizontal,
                Axis::Vertical => SplitAxis::Vertical,
            },
            first_per_mille: *first_per_mille,
            first: Box::new(portable_layout(first, indices)?),
            second: Box::new(portable_layout(second, indices)?),
        },
    })
}

fn materialize_layout(
    groups: &mut EditorGroups,
    layout: &fe_session::SavedLayout,
    current: GroupId,
    indices: &mut [Option<GroupId>],
) -> Result<()> {
    use fe_session::{SavedLayout, SplitAxis};
    match layout {
        SavedLayout::Group { group } => {
            let slot = indices
                .get_mut(*group)
                .ok_or(Error::InvalidStore("unknown staged group"))?;
            if slot.replace(current).is_some() {
                return Err(Error::InvalidStore("duplicate staged group"));
            }
        }
        SavedLayout::Split {
            axis,
            first_per_mille,
            first,
            second,
        } => {
            let split = groups.split(
                current,
                match axis {
                    SplitAxis::Horizontal => Direction::Right,
                    SplitAxis::Vertical => Direction::Down,
                },
                SplitMode::Empty,
            )?;
            groups.resize_split(split.split, *first_per_mille)?;
            materialize_layout(groups, first, current, indices)?;
            materialize_layout(groups, second, split.group, indices)?;
        }
    }
    Ok(())
}

fn checked_saved_view(view: &fe_session::SavedView, tab: &Tab) -> bool {
    let doc = &tab.model.doc;
    [view.selection.anchor, view.selection.head]
        .into_iter()
        .all(|scalar| {
            scalar <= doc.len_chars()
                && doc
                    .char_to_byte(scalar)
                    .ok()
                    .and_then(|byte| doc.byte_to_position(byte).ok())
                    .is_some()
        })
        && view.scroll.first_row < doc.line_count()
        && (!tab.model.is_virtualized() || {
            view.scroll.horizontal.fract() == 0.0
                && (view.scroll.horizontal as usize) <= doc.len_chars()
        })
}

impl GroupWorkspace {
    /// Capture the exact per-view coordinates and actual group MRU, using one
    /// index per unique canonical copy; the caller alone reviews disk text.
    pub(crate) fn capture_session_shape(&self, copies: &[Tab]) -> Result<SessionShape> {
        use fe_session::{EditorSession, SavedGroup, SavedScroll, SavedView, Selection};
        self.validate_store(copies)?;
        let groups = self.groups.layout().groups();
        let indices = groups
            .iter()
            .enumerate()
            .map(|(i, id)| (*id, i))
            .collect::<BTreeMap<_, _>>();
        let mut saved_groups = Vec::with_capacity(groups.len());
        let mut views_identity = Vec::with_capacity(groups.len());
        for group in groups {
            let model = self
                .groups
                .group(group)
                .ok_or(CoreError::UnknownGroup(group))?;
            let mut saved = Vec::with_capacity(model.tabs().len());
            let mut ids = Vec::with_capacity(model.tabs().len());
            for tab in model.tabs() {
                let h = self.handle(copies, tab.id)?;
                let canonical = &copies[h.index];
                let record = &self.records[&tab.working_copy];
                let view = self.views.get(&tab.id).ok_or(Error::UnknownView(tab.id))?;
                if record.stamp != DocumentStamp::capture(&canonical.model.doc)
                    || view.generation != record.generation
                {
                    return Err(Error::StaleView);
                }
                let input = view.positions(&canonical.model.doc);
                let scroll = if let Some(state) = view.virtual_state() {
                    // Use actual virtual renderer geometry, not stale small
                    // widget pixel offsets from before a promotion.
                    if state.endpoints(&canonical.model.doc) != (input.anchor, input.head) {
                        return Err(Error::StaleView);
                    }
                    let (first_row, within_row, left) = state.session_scroll();
                    SavedScroll {
                        first_row,
                        within_row,
                        horizontal: left as f32,
                    }
                } else {
                    SavedScroll {
                        first_row: input.scroll.first_row,
                        within_row: input.scroll.within_row,
                        horizontal: input.scroll.horizontal,
                    }
                };
                let current = SavedView {
                    copy: h.index,
                    selection: Selection {
                        anchor: input.anchor,
                        head: input.head,
                    },
                    scroll,
                };
                if !checked_saved_view(&current, canonical) {
                    return Err(Error::StaleView);
                }
                saved.push(current);
                ids.push((tab.id, tab.working_copy, record.generation));
            }
            let index = |id| {
                model
                    .tabs()
                    .iter()
                    .position(|r| r.id == id)
                    .ok_or(Error::InvalidStore("unknown group MRU view"))
            };
            saved_groups.push(SavedGroup {
                views: saved,
                active_view: model.active().map(index).transpose()?,
                mru: model
                    .mru()
                    .iter()
                    .copied()
                    .map(index)
                    .collect::<Result<Vec<_>>>()?,
            });
            views_identity.push(ids);
        }
        let group_index = |id: &GroupId| {
            indices
                .get(id)
                .copied()
                .ok_or(Error::InvalidStore("unknown group MRU entry"))
        };
        let editors = EditorSession {
            layout: portable_layout(self.groups.layout(), &indices)?,
            groups: saved_groups,
            active_group: group_index(&self.groups.active_group())?,
            mru: self
                .groups
                .mru_groups()
                .iter()
                .map(group_index)
                .collect::<Result<Vec<_>>>()?,
        };
        editors
            .validate(copies.len())
            .map_err(|_| Error::InvalidStore("editor session bounds or references invalid"))?;
        Ok(SessionShape {
            editors,
            layout_identity: self.groups.layout().clone(),
            views_identity,
        })
    }

    /// Restore a validated data-only layout over freshly staged clean copies.
    /// All topology/references/layout sizes/active-MRU are built privately.
    /// Only after all fallible steps finish are legacy staging viewports
    /// retired. Every persisted view points to exactly one canonical Model.
    pub(crate) fn restore_session_shape(
        copies: &mut [Tab],
        editors: &fe_session::EditorSession,
    ) -> Result<Self> {
        editors
            .validate(copies.len())
            .map_err(|_| Error::InvalidStore("invalid staged editor session"))?;
        validate_identities(copies)?;
        if copies.iter().any(|copy| {
            copy.model.doc.is_dirty()
                || copy.path.is_none()
                || copy.viewport.is_some() != copy.model.is_virtualized()
        }) {
            return Err(Error::InvalidStore(
                "session requires clean staged file copies",
            ));
        }
        for view in editors.groups.iter().flat_map(|g| &g.views) {
            if !checked_saved_view(view, &copies[view.copy]) {
                return Err(Error::InvalidStore(
                    "saved view no longer matches its source",
                ));
            }
        }
        let mut this = Self::default();
        let mut indices = vec![None; editors.groups.len()];
        let root = this.groups.active_group();
        materialize_layout(&mut this.groups, &editors.layout, root, &mut indices)?;
        let group_ids = indices
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or(Error::InvalidStore("incomplete staged layout"))?;
        for (group, saved) in group_ids.iter().copied().zip(&editors.groups) {
            let mut tab_ids = Vec::with_capacity(saved.views.len());
            for (index, item) in saved.views.iter().enumerate() {
                let tab = &copies[item.copy];
                let opts = OpenOptions {
                    index: Some(index),
                    activate: false,
                };
                let opened = if let Some(copy) = this.by_stable.get(&tab.id).copied() {
                    this.groups.open_copy(group, copy, opts)?
                } else {
                    this.open_new_record(group, tab, opts)?
                };
                if !opened.created_tab {
                    return Err(Error::InvalidStore("duplicate staged view"));
                }
                let input = ViewInput {
                    anchor: item.selection.anchor,
                    head: item.selection.head,
                    scroll: ScrollAnchor {
                        first_row: item.scroll.first_row,
                        within_row: item.scroll.within_row,
                        horizontal: item.scroll.horizontal,
                    },
                };
                let mut view = EditorView::new(
                    opened.tab,
                    opened.working_copy,
                    1,
                    input,
                    &tab.model.doc,
                    tab.model.is_virtualized().then(State::default),
                );
                if let Some(state) = view.virtual_state_mut() {
                    state.restore_session_scroll(
                        item.scroll.first_row,
                        item.scroll.within_row,
                        item.scroll.horizontal as usize,
                    );
                }
                this.views.insert(opened.tab, view);
                tab_ids.push(opened.tab);
            }
            // Reverse promotion reconstructs the serialized MRU and active
            // member exactly without mutating visual tab order.
            for index in saved.mru.iter().rev() {
                this.groups.activate_tab(tab_ids[*index])?;
            }
        }
        for index in editors.mru.iter().rev() {
            this.groups.activate_group(group_ids[*index])?;
        }
        for tab in copies.iter_mut() {
            tab.viewport.take();
        }
        debug_assert!(this.validate(copies));
        Ok(this)
    }

    /// Explicit migration transaction. Before calling, capture actual small
    /// editor cursor/scroll states into initial (keyed by stable Tab.id).
    /// The supplied copy slice remains the actual owner; only viewport moves
    /// into the new group view after all identity checks passed.
    pub fn adopt(
        copies: &mut [Tab],
        active: Option<usize>,
        initial: &BTreeMap<u64, ViewInput>,
    ) -> Result<Self> {
        validate_identities(copies)?;
        if copies
            .iter()
            .any(|tab| tab.viewport.is_some() != tab.model.is_virtualized())
        {
            return Err(Error::InvalidStore(
                "legacy view representation inconsistent",
            ));
        }
        if active.is_some_and(|i| i >= copies.len())
            || initial
                .keys()
                .any(|id| !copies.iter().any(|tab| tab.id == *id))
        {
            return Err(Error::InvalidStore("invalid initial selection/capture"));
        }
        let mut this = Self::default();
        let group = this.active_group();
        let mut opened = Vec::with_capacity(copies.len());
        for tab in copies.iter() {
            let result = this.open_new_record(group, tab, OpenOptions::default())?;
            opened.push(result);
        }
        if let Some(i) = active.or_else(|| (!copies.is_empty()).then_some(0)) {
            this.groups.activate_tab(opened[i].tab)?;
        }
        // No fallible metadata operations after the viewport transfers begin.
        for (tab, result) in copies.iter_mut().zip(opened) {
            let input = initial
                .get(&tab.id)
                .copied()
                .unwrap_or_else(|| initial_input(tab));
            let state = tab.viewport.take();
            this.views.insert(
                result.tab,
                EditorView::new(
                    result.tab,
                    result.working_copy,
                    1,
                    input,
                    &tab.model.doc,
                    state,
                ),
            );
        }
        Ok(this)
    }
    pub fn active_group(&self) -> GroupId {
        self.groups.active_group()
    }
    pub fn layout(&self) -> &Layout {
        self.groups.layout()
    }
    pub fn group(&self, id: GroupId) -> Option<&Group> {
        self.groups.group(id)
    }
    pub fn working_copy_count(&self) -> usize {
        self.groups.working_copy_count()
    }
    pub fn tab_count(&self) -> usize {
        self.groups.tab_count()
    }
    pub fn active_view(&self) -> Option<TabId> {
        self.groups
            .group(self.active_group())
            .and_then(Group::active)
    }
    pub fn handle(&self, copies: &[Tab], view: TabId) -> Result<ViewHandle> {
        let (group, reference) = self.groups.tab(view).ok_or(Error::UnknownView(view))?;
        let record = self
            .records
            .get(&reference.working_copy)
            .ok_or(Error::InvalidStore("missing copy record"))?;
        let index = copies
            .iter()
            .position(|t| t.id == record.stable_id)
            .ok_or(Error::UnknownDocument(record.stable_id))?;
        if !record.identity_matches(&copies[index]) || copies[index].viewport.is_some() {
            return Err(Error::InvalidStore(
                "canonical copy changed outside coordinator",
            ));
        }
        Ok(ViewHandle {
            group,
            view,
            working_copy: reference.working_copy,
            document_id: record.stable_id,
            index,
        })
    }
    pub fn active(&self, copies: &[Tab]) -> Result<Option<ViewHandle>> {
        self.active_view()
            .map(|view| self.handle(copies, view))
            .transpose()
    }
    /// Capture a non-mutating, focused navigation origin. A delayed picker
    /// may use it only if the same view, copy generation and document stamp
    /// are still current; it never acquires a second mutable editor surface.
    pub fn focused_token(&self, copies: &[Tab]) -> Result<Option<ViewToken>> {
        let Some(h) = self.active(copies)? else {
            return Ok(None);
        };
        Ok(Some(ViewToken {
            view: h.view,
            working_copy: h.working_copy,
            document_id: h.document_id,
            stamp: DocumentStamp::capture(&copies[h.index].model.doc),
            generation: self.records[&h.working_copy].generation,
        }))
    }
    pub fn token_is_current(
        &self,
        copies: &[Tab],
        token: ViewToken,
        require_focused: bool,
    ) -> bool {
        (!require_focused || self.active_view() == Some(token.view))
            && self.handle(copies, token.view).is_ok_and(|h| {
                h.working_copy == token.working_copy
                    && h.document_id == token.document_id
                    && self.records[&h.working_copy].generation == token.generation
                    && DocumentStamp::capture(&copies[h.index].model.doc) == token.stamp
            })
    }
    pub fn view(&self, id: TabId) -> Option<&EditorView> {
        self.views.get(&id)
    }
    pub fn activate_view(&mut self, copies: &[Tab], view: TabId) -> Result<ViewHandle> {
        let h = self.handle(copies, view)?;
        self.groups.activate_tab(view)?;
        self.refresh_copy(h.working_copy, &copies[h.index], None)?;
        Ok(h)
    }
    pub fn activate_group(&mut self, group: GroupId) -> Result<()> {
        self.groups.activate_group(group)?;
        Ok(())
    }
    /// The one canonical record and the independent actual view state may be
    /// rendered together. Caller applies edit input only when focused, then
    /// calls record_after_render with the actual post-render document stamp.
    pub fn resolve_mut<'copy, 'view>(
        &'view mut self,
        copies: &'copy mut [Tab],
        id: TabId,
    ) -> Result<ResolvedView<'copy, 'view>> {
        let handle = self.handle(copies, id)?;
        let copy = &mut copies[handle.index];
        self.refresh_copy(handle.working_copy, copy, None)?;
        let focused = self.active_view() == Some(id);
        let token = ViewToken {
            view: id,
            working_copy: handle.working_copy,
            document_id: copy.id,
            stamp: DocumentStamp::capture(&copy.model.doc),
            generation: self.records[&handle.working_copy].generation,
        };
        let view = self.views.get_mut(&id).ok_or(Error::UnknownView(id))?;
        Ok(ResolvedView {
            handle,
            token,
            focused,
            copy,
            view,
        })
    }
    pub fn record_after_render(
        &mut self,
        copies: &[Tab],
        view: TabId,
        rendered: DocumentStamp,
        input: ViewInput,
    ) -> Result<()> {
        let h = self.handle(copies, view)?;
        let doc = &copies[h.index].model.doc;
        if DocumentStamp::capture(doc) != rendered {
            return Err(Error::StaleView);
        }
        // The rendered view itself already reflects the edit; only other
        // views should apply the previous-to-new revision remap.
        self.refresh_copy(h.working_copy, &copies[h.index], Some(view))?;
        let generation = self.records[&h.working_copy].generation;
        self.views
            .get_mut(&view)
            .ok_or(Error::UnknownView(view))?
            .record(input, doc, generation);
        Ok(())
    }
    /// Queue an exact saved/moved active-view state for the destination's
    /// real native widget. Unlike record_after_render, this is a requested
    /// restoration, not an observation of pixels already drawn. The copy
    /// stamp must still match; a stale saved selection cannot cross edits.
    pub fn queue_view_restore(
        &mut self,
        copies: &[Tab],
        view: TabId,
        stamp: DocumentStamp,
        input: ViewInput,
    ) -> Result<()> {
        self.record_after_render(copies, view, stamp, input)?;
        let h = self.handle(copies, view)?;
        let doc = &copies[h.index].model.doc;
        let v = self.views.get_mut(&view).ok_or(Error::UnknownView(view))?;
        v.restore_pending = true;
        v.restore_virtual(doc);
        // A virtual pane uses scalar-column horizontal origin, rather than
        // the physical pixel offset of a small TextEdit. Preserve all its
        // actual session scroll fields without forcing caret reveal.
        let scroll = v.scroll;
        if let Some(state) = v.virtual_state_mut() {
            state.restore_session_scroll(
                scroll.first_row,
                scroll.within_row,
                scroll.horizontal as usize,
            );
        }
        Ok(())
    }
    pub fn record_virtual_after_render(
        &mut self,
        copies: &[Tab],
        view: TabId,
        rendered: DocumentStamp,
    ) -> Result<()> {
        let h = self.handle(copies, view)?;
        let doc = &copies[h.index].model.doc;
        let state = self
            .views
            .get(&view)
            .and_then(EditorView::virtual_state)
            .ok_or(Error::InvalidStore("virtual view missing"))?;
        let (anchor, head) = state.endpoints(doc);
        let (first_row, within_row, left) = state.session_scroll();
        let scroll = ScrollAnchor {
            first_row,
            within_row,
            horizontal: left as f32,
        };
        self.record_after_render(
            copies,
            view,
            rendered,
            ViewInput {
                anchor,
                head,
                scroll,
            },
        )
    }
    fn refresh_copy(&mut self, copy: WorkingCopyId, tab: &Tab, skip: Option<TabId>) -> Result<()> {
        let doc = &tab.model.doc;
        let record = self
            .records
            .get_mut(&copy)
            .ok_or(Error::InvalidStore("missing copy record"))?;
        let stamp = DocumentStamp::capture(doc);
        let virtualized = tab.model.is_virtualized();
        if record.stamp != stamp || record.virtualized != virtualized {
            let same = record.stamp == stamp;
            let delta = immediate_edit(record.stamp, stamp, doc);
            let previous_generation = record.generation;
            record.generation = previous_generation
                .checked_add(1)
                .ok_or(Error::CounterExhausted)?;
            record.stamp = stamp;
            record.virtualized = virtualized;
            for v in self.views.values_mut().filter(|v| v.copy == copy) {
                if Some(v.id) == skip || same {
                    // Rendered view already has current selection; representation
                    // transition alone must not collapse selection.
                    if virtualized && v.virtual_state.is_none() {
                        v.virtual_state = Some(State::default());
                    } else if !virtualized {
                        v.virtual_state = None;
                    }
                    v.generation = record.generation;
                    if same {
                        v.restore_virtual(doc);
                        v.restore_pending = true;
                    }
                } else {
                    let immediate = if v.generation == previous_generation {
                        delta.as_ref()
                    } else {
                        None
                    };
                    v.refresh(doc, immediate, record.generation, virtualized);
                }
            }
        }
        Ok(())
    }
    fn validate_store(&self, copies: &[Tab]) -> Result<()> {
        validate_identities(copies)?;
        if copies.len() != self.records.len()
            || self.records.len() != self.by_stable.len()
            || self.views.len() != self.groups.tab_count()
            || self.groups.working_copy_count() != self.records.len()
            || !self.groups.validate()
        {
            return Err(Error::InvalidStore("copy/ref counts disagree"));
        }
        for group in self.groups.layout().groups() {
            for reference in self.groups.group(group).expect("validated group").tabs() {
                if !self.views.get(&reference.id).is_some_and(|view| {
                    view.id == reference.id && view.copy == reference.working_copy
                }) {
                    return Err(Error::InvalidStore("view/reference identity disagreement"));
                }
            }
        }
        for tab in copies {
            let record = self
                .by_stable
                .get(&tab.id)
                .and_then(|id| self.records.get(id))
                .ok_or(Error::UnknownDocument(tab.id))?;
            if !record.identity_matches(tab) || tab.viewport.is_some() {
                return Err(Error::InvalidStore("uncoordinated copy mutation"));
            }
        }
        Ok(())
    }
    pub fn validate(&self, copies: &[Tab]) -> bool {
        self.validate_store(copies).is_ok()
    }
    fn open_new_record(
        &mut self,
        group: GroupId,
        tab: &Tab,
        opts: OpenOptions,
    ) -> Result<OpenResult> {
        let result = match tab.path.as_deref() {
            Some(path) => self.groups.open_file(group, path, opts)?,
            None => self.groups.new_untitled(group, opts)?,
        };
        if !result.created_copy || !result.created_tab {
            return Err(Error::InvalidStore("new canonical record was deduplicated"));
        }
        self.by_stable.insert(tab.id, result.working_copy);
        self.records
            .insert(result.working_copy, CopyRecord::new(tab));
        Ok(result)
    }
    /// Resolve an already caller-approved file identity before opening another
    /// actual Model. Hard-link aliases reuse the existing canonical document
    /// ID; a path+inode conflict refuses instead of overwriting either.
    pub fn open_existing(
        &mut self,
        copies: &[Tab],
        group: GroupId,
        path: &Path,
        identity: Option<(u64, u64)>,
        opts: OpenOptions,
    ) -> Result<Option<OpenView>> {
        self.validate_store(copies)?;
        let path_match = copies.iter().find(|t| t.path.as_deref() == Some(path));
        let inode_match = identity.and_then(|i| copies.iter().find(|t| t.file_identity == Some(i)));
        if matches!((path_match,inode_match),(Some(a),Some(b)) if a.id!=b.id) {
            return Err(Error::InvalidStore("path and file identity conflict"));
        }
        let Some(tab) = path_match.or(inode_match) else {
            return Ok(None);
        };
        let copy = self.by_stable[&tab.id];
        self.refresh_copy(copy, tab, None)?;
        let existing = self.groups.open_copy(group, copy, opts)?;
        self.ensure_view(existing, &tab.model.doc, None)?;
        Ok(Some(OpenView {
            handle: self.handle(copies, existing.tab)?,
            created_view: existing.created_tab,
            created_copy: false,
        }))
    }
    /// Staged, successfully validated open/new Tab; caller never needs to
    /// construct a second model for an already-open identity. On rejection
    /// return the actual Tab intact, even if the staged copy contains edits.
    pub fn add_copy(
        &mut self,
        copies: &mut Vec<Tab>,
        group: GroupId,
        mut tab: Tab,
        opts: OpenOptions,
    ) -> std::result::Result<OpenView, AddRejected> {
        let checked = (|| -> Result<()> {
            self.validate_store(copies)?;
            if tab.viewport.is_some() != tab.model.is_virtualized() {
                return Err(Error::InvalidStore(
                    "staged editor representation inconsistent",
                ));
            }
            if let Some(old) = copies.iter().find(|old| {
                old.id == tab.id
                    || tab.path.is_some() && old.path == tab.path
                    || tab.file_identity.is_some() && old.file_identity == tab.file_identity
            }) {
                return Err(Error::DuplicateCopy(old.id));
            }
            Ok(())
        })();
        if let Err(error) = checked {
            return Err(AddRejected {
                error,
                copy: Box::new(tab),
            });
        }
        let r = match self.open_new_record(group, &tab, opts) {
            Ok(r) => r,
            Err(error) => {
                return Err(AddRejected {
                    error,
                    copy: Box::new(tab),
                })
            }
        };
        let input = initial_input(&tab);
        let state = tab.viewport.take();
        self.views.insert(
            r.tab,
            EditorView::new(r.tab, r.working_copy, 1, input, &tab.model.doc, state),
        );
        let handle = ViewHandle {
            group,
            view: r.tab,
            working_copy: r.working_copy,
            document_id: tab.id,
            index: copies.len(),
        };
        copies.push(tab);
        Ok(OpenView {
            handle,
            created_view: true,
            created_copy: true,
        })
    }
    fn ensure_view(
        &mut self,
        result: OpenResult,
        doc: &Document,
        from: Option<ViewInput>,
    ) -> Result<()> {
        if result.created_tab {
            let record = self
                .records
                .get(&result.working_copy)
                .ok_or(Error::InvalidStore("missing copy"))?;
            let input = from.unwrap_or_default();
            self.views.insert(
                result.tab,
                EditorView::new(
                    result.tab,
                    result.working_copy,
                    record.generation,
                    input,
                    doc,
                    record.virtualized.then(State::default),
                ),
            );
        } else if !self.views.contains_key(&result.tab) {
            return Err(Error::InvalidStore("missing existing view"));
        }
        Ok(())
    }
    pub fn copy_view(
        &mut self,
        copies: &[Tab],
        view: TabId,
        target: GroupId,
        opts: OpenOptions,
    ) -> Result<OpenView> {
        self.validate_store(copies)?;
        let h = self.handle(copies, view)?;
        let doc = &copies[h.index].model.doc;
        self.refresh_copy(h.working_copy, &copies[h.index], None)?;
        let input = self.views[&view].positions(doc);
        let result = self.groups.copy_tab(view, target, opts)?;
        self.ensure_view(result, doc, Some(input))?;
        Ok(OpenView {
            handle: self.handle(copies, result.tab)?,
            created_view: result.created_tab,
            created_copy: false,
        })
    }
    pub fn move_view(
        &mut self,
        copies: &[Tab],
        view: TabId,
        target: GroupId,
        opts: OpenOptions,
    ) -> Result<MoveResult> {
        self.validate_store(copies)?;
        let h = self.handle(copies, view)?;
        self.refresh_copy(h.working_copy, &copies[h.index], None)?;
        let result = self.groups.move_tab(view, target, opts)?;
        if let Some(old) = result.removed_duplicate {
            self.views.remove(&old);
        }
        Ok(result)
    }
    pub fn split(
        &mut self,
        copies: &[Tab],
        group: GroupId,
        direction: Direction,
        mode: SplitMode,
    ) -> Result<SplitResult> {
        self.split_sized(copies,group,direction,mode,fe_editor_groups::SplitSizing::Split)
    }
    pub fn split_sized(
        &mut self,
        copies:&[Tab],
        group:GroupId,
        direction:Direction,
        mode:SplitMode,
        sizing:fe_editor_groups::SplitSizing,
    )->Result<SplitResult>{
        self.validate_store(copies)?;
        let original = self
            .groups
            .group(group)
            .ok_or(CoreError::UnknownGroup(group))?
            .tabs()
            .to_vec();
        let mut input_by_copy = BTreeMap::new();
        for r in original {
            let h = self.handle(copies, r.id)?;
            let doc = &copies[h.index].model.doc;
            self.refresh_copy(r.working_copy, &copies[h.index], None)?;
            input_by_copy.insert(r.working_copy, self.views[&r.id].positions(doc));
        }
        let result = self.groups.split_with_sizing(group,direction,mode,sizing)?;
        let added = self
            .groups
            .group(result.group)
            .expect("split group")
            .tabs()
            .to_vec();
        for r in added {
            let record = &self.records[&r.working_copy];
            let doc = &copies
                .iter()
                .find(|t| t.id == record.stable_id)
                .expect("validated canonical copy")
                .model
                .doc;
            self.views.insert(
                r.id,
                EditorView::new(
                    r.id,
                    r.working_copy,
                    record.generation,
                    input_by_copy[&r.working_copy],
                    doc,
                    record.virtualized.then(State::default),
                ),
            );
        }
        Ok(result)
    }
    pub fn resize_split(&mut self, id: fe_editor_groups::SplitId, ratio: u16) -> Result<()> {
        self.groups.resize_split(id, ratio)?;
        Ok(())
    }
    pub fn resize_splits(&mut self,changes:&[(fe_editor_groups::SplitId,u16)])->Result<()>{
        self.groups.resize_splits(changes)?;
        Ok(())
    }
    pub fn distribute_split_run(&mut self,id:fe_editor_groups::SplitId)->Result<()>{
        self.groups.distribute_split_run(id)?;
        Ok(())
    }
    pub fn move_group_adjacent(&mut self,copies:&[Tab],source:GroupId,target:GroupId,direction:Direction,sizing:fe_editor_groups::SplitSizing)->Result<()>{
        self.validate_store(copies)?;
        self.groups.move_group_adjacent(source,target,direction,sizing)?;
        Ok(())
    }
    pub fn remove_group(&mut self, copies: &[Tab], group: GroupId) -> Result<Vec<MoveResult>> {
        self.validate_store(copies)?;
        let results = self.groups.remove_group(group)?;
        for m in &results {
            if let Some(old) = m.removed_duplicate {
                self.views.remove(&old);
            }
        }
        Ok(results)
    }
    /// Conditional promotion before text/paste or after a command has grown
    /// the document. Requires the exact focused view token and measured
    /// current selection. Promotion changes rendering strategy once, never
    /// the text, history, stable copy ID or save baseline.
    pub fn promote_if_needed(
        &mut self,
        copies: &mut [Tab],
        token: ViewToken,
        incoming_bytes: usize,
        input: ViewInput,
    ) -> Result<bool> {
        self.validate_store(copies)?;
        if !self.token_is_current(copies, token, true) {
            return Err(Error::StaleView);
        }
        let h = self.handle(copies, token.view)?;
        let tab = &mut copies[h.index];
        if tab.model.is_virtualized()
            || tab.model.doc.len_bytes().saturating_add(incoming_bytes) < VIRTUAL_THRESHOLD
        {
            return Ok(false);
        }
        let record = self
            .records
            .get_mut(&h.working_copy)
            .expect("validated copy");
        let next = record
            .generation
            .checked_add(1)
            .ok_or(Error::CounterExhausted)?;
        // Current rendered small-view selection may not yet have been saved.
        // Record it before the small mirror is detached.
        self.views
            .get_mut(&token.view)
            .expect("validated view")
            .record(input, &tab.model.doc, record.generation);
        tab.promote(State::default());
        let primary = tab.viewport.take();
        record.virtualized = true;
        record.generation = next;
        let mut primary = primary;
        for state in self.views.values_mut().filter(|v| v.copy == h.working_copy) {
            state.virtual_state = if state.id == token.view {
                primary.take()
            } else {
                Some(State::default())
            };
            state.generation = next;
            state.restore_virtual(&tab.model.doc);
            state.restore_pending = true;
        }
        Ok(true)
    }
    /// Check an explicitly requested, clean disk-change reload before the
    /// caller reads new bytes from its already approved workspace capability.
    pub fn prepare_reload(&mut self, copies: &[Tab], document_id: u64) -> Result<ReloadToken> {
        self.validate_store(copies)?;
        let copy = *self
            .by_stable
            .get(&document_id)
            .ok_or(Error::UnknownDocument(document_id))?;
        let tab = copies
            .iter()
            .find(|t| t.id == document_id)
            .ok_or(Error::UnknownDocument(document_id))?;
        if tab.model.doc.is_dirty()
            || tab.disk_state != Some(super::disk_changes::DiskState::Changed)
            || tab.saved.is_none()
        {
            return Err(Error::StaleMutation);
        }
        let path = tab
            .path
            .clone()
            .ok_or(Error::InvalidStore("reload requires a file"))?;
        self.refresh_copy(copy, tab, None)?;
        let record = &self.records[&copy];
        Ok(ReloadToken {
            copy,
            document_id,
            path,
            identity: tab.file_identity,
            stamp: record.stamp,
            generation: record.generation,
        })
    }
    /// A successfully staged scoped read may replace the old CLEAN document,
    /// but the owning App id/WorkingCopyId and every tab reference survive.
    /// Refuse stale content/identity, unexpected dirty staged data, wrong
    /// path, or a newly discovered alias of another working copy. No IO.
    pub fn commit_reload(
        &mut self,
        copies: &mut [Tab],
        token: ReloadToken,
        mut staged: Tab,
    ) -> std::result::Result<ReloadReceipt, AddRejected> {
        let checked = (|| -> Result<(usize, u64)> {
            self.validate_store(copies)?;
            let index = copies
                .iter()
                .position(|t| t.id == token.document_id)
                .ok_or(Error::UnknownDocument(token.document_id))?;
            let current = &copies[index];
            let record = self.records.get(&token.copy).ok_or(Error::StaleMutation)?;
            if self.by_stable.get(&token.document_id) != Some(&token.copy)
                || current.model.doc.is_dirty()
                || current.disk_state != Some(super::disk_changes::DiskState::Changed)
                || current.path.as_deref() != Some(token.path.as_path())
                || current.file_identity != token.identity
                || DocumentStamp::capture(&current.model.doc) != token.stamp
                || record.stamp != token.stamp
                || record.generation != token.generation
            {
                return Err(Error::StaleMutation);
            }
            if staged.model.doc.is_dirty()
                || staged.saved.is_none()
                || staged.path.as_deref() != Some(token.path.as_path())
                || staged.file_identity.is_none()
                || staged.disk_state.is_some()
                || staged.viewport.is_some() != staged.model.is_virtualized()
                || staged.model.doc.instance_id() == token.stamp.instance
            {
                return Err(Error::InvalidStore(
                    "reload requires a new, clean stamped replacement for the exact file",
                ));
            }
            let baseline = staged.saved.as_ref().expect("validated baseline");
            let doc_bytes = || staged.model.doc.chunks().flat_map(str::bytes);
            // No flatten or extra text ownership. Verify the staged clean
            // baseline/mirror still describe the very document being adopted.
            if !baseline.chunks().flat_map(str::bytes).eq(doc_bytes())
                || if staged.model.is_virtualized() {
                    !staged.model.text.is_empty()
                } else {
                    !staged.model.text.bytes().eq(doc_bytes())
                }
            {
                return Err(Error::InvalidStore(
                    "staged reload baseline or mirror disagrees",
                ));
            }
            if let Some(other) = copies
                .iter()
                .find(|t| t.id != token.document_id && t.file_identity == staged.file_identity)
            {
                return Err(Error::DuplicateCopy(other.id));
            }
            let next = record
                .generation
                .checked_add(1)
                .ok_or(Error::CounterExhausted)?;
            Ok((index, next))
        })();
        let (index, next) = match checked {
            Ok(v) => v,
            Err(error) => {
                return Err(AddRejected {
                    error,
                    copy: Box::new(staged),
                })
            }
        };
        // All validation complete: replacing a clean model must not mutate a
        // different editor, reassign identities, or discard an unsaved model.
        staged.id = token.document_id;
        staged.viewport = None;
        let replacement = DocumentStamp::capture(&staged.model.doc);
        let virtualized = staged.model.is_virtualized();
        let identity = staged.file_identity;
        copies[index] = staged;
        let record = self.records.get_mut(&token.copy).expect("validated copy");
        record.stamp = replacement;
        record.file_identity = identity;
        record.virtualized = virtualized;
        record.generation = next;
        let mut views = vec![];
        for view in self.views.values_mut().filter(|v| v.copy == token.copy) {
            // A reload has no trustworthy edit delta; never retain an old
            // selected range. Existing view scrolls remain independent.
            view.refresh(&copies[index].model.doc, None, next, virtualized);
            views.push(view.id);
        }
        Ok(ReloadReceipt {
            document_id: token.document_id,
            working_copy: token.copy,
            path: token.path,
            previous_instance: token.stamp.instance,
            replacement,
            views,
        })
    }
    /// Preflight all canonical working copies affected by one absolute
    /// verified path-prefix rename, BEFORE calling scoped filesystem IO.
    /// No source/destination traversal or file access occurs here.
    pub fn prepare_rename(&mut self, copies: &[Tab], from: &Path, to: &Path) -> Result<RenamePlan> {
        self.validate_store(copies)?;
        if !valid_resource(from) || !valid_resource(to) {
            return Err(CoreError::InvalidResource.into());
        }
        // Core binding can commit several disjoint resources without ever
        // transiently colliding with an old resource. Reject overlap/swaps,
        // which are not a single scoped no-overwrite rename.
        if from != to && (to.starts_with(from) || from.starts_with(to)) {
            return Err(Error::InvalidStore("overlapping rename prefixes"));
        }
        let mut entries = vec![];
        if from != to {
            for tab in copies {
                let Some(path) = tab.path.as_deref() else {
                    continue;
                };
                let Ok(tail) = path.strip_prefix(from) else {
                    continue;
                };
                let target = if tail.as_os_str().is_empty() {
                    to.to_owned()
                } else {
                    to.join(tail)
                };
                let copy = self.by_stable[&tab.id];
                self.refresh_copy(copy, tab, None)?;
                let record = &self.records[&copy];
                entries.push(RenameEntry {
                    copy,
                    document_id: tab.id,
                    from: path.to_owned(),
                    to: target,
                    identity: tab.file_identity,
                    stamp: record.stamp,
                    generation: record.generation,
                });
            }
        }
        self.check_rename_targets(copies, &entries)?;
        Ok(RenamePlan { entries })
    }
    fn check_rename_targets(&self, copies: &[Tab], entries: &[RenameEntry]) -> Result<()> {
        for (i, entry) in entries.iter().enumerate() {
            // Both pairwise final targets and *all* other current resources,
            // including another mover's old path, must be disjoint before
            // the first binding. Case/normalization aliases are conservative.
            if let Some(other) = copies.iter().find(|t| {
                t.id != entry.document_id
                    && t.path
                        .as_deref()
                        .is_some_and(|p| same_or_ambiguous_path(p, &entry.to))
            }) {
                return Err(Error::DuplicateCopy(other.id));
            }
            if let Some(other) = entries[..i]
                .iter()
                .find(|other| same_or_ambiguous_path(&other.to, &entry.to))
            {
                return Err(Error::DuplicateCopy(other.document_id));
            }
            self.groups.can_bind_file(entry.copy, &entry.to)?;
            self.records
                .get(&entry.copy)
                .ok_or(Error::StaleMutation)?
                .generation
                .checked_add(1)
                .ok_or(Error::CounterExhausted)?;
        }
        Ok(())
    }
    /// Caller supplies the successful scoped filesystem receipt's actual
    /// absolute (from,to) retargets before editing any Tab.path. Validate the
    /// complete plan against actual receipts and current copy state, then
    /// commit all bindings and paths together. No text/dirty/history/model
    /// changed. Never silently accept a partial/extra result.
    pub fn commit_rename(
        &mut self,
        copies: &mut [Tab],
        plan: RenamePlan,
        actual: &[(PathBuf, PathBuf)],
    ) -> Result<Vec<RenameReceipt>> {
        self.validate_store(copies)?;
        if actual.len() != plan.entries.len() || actual.len() > fe_editor_groups::MAX_COPIES {
            return Err(Error::StaleMutation);
        }
        let expected: BTreeSet<_> = plan.expected().collect();
        let supplied: BTreeSet<_> = actual
            .iter()
            .map(|(a, b)| (a.as_path(), b.as_path()))
            .collect();
        if supplied != expected || supplied.len() != actual.len() {
            return Err(Error::StaleMutation);
        }
        for entry in &plan.entries {
            let tab = copies
                .iter()
                .find(|t| t.id == entry.document_id)
                .ok_or(Error::StaleMutation)?;
            let record = self.records.get(&entry.copy).ok_or(Error::StaleMutation)?;
            if self.by_stable.get(&entry.document_id) != Some(&entry.copy)
                || tab.path.as_deref() != Some(entry.from.as_path())
                || tab.file_identity != entry.identity
                || DocumentStamp::capture(&tab.model.doc) != entry.stamp
                || record.stamp != entry.stamp
                || record.generation != entry.generation
            {
                return Err(Error::StaleMutation);
            }
        }
        self.check_rename_targets(copies, &plan.entries)?;
        // All final paths are distinct and no target is another copy's old
        // path. Native core bind has no IO and the same checked precondition.
        // If a future core adds fallibility, roll back earlier metadata binds
        // before any canonical Tab.path is changed.
        for (index, entry) in plan.entries.iter().enumerate() {
            if let Err(error) = self.groups.bind_file_after_save(entry.copy, &entry.to) {
                for previous in plan.entries[..index].iter().rev() {
                    self.groups
                        .bind_file_after_save(previous.copy, &previous.from)
                        .map_err(|_| Error::InvalidStore("rename metadata rollback failed"))?;
                }
                return Err(error.into());
            }
        }
        let mut result = Vec::with_capacity(plan.entries.len());
        for entry in plan.entries {
            let tab = copies
                .iter_mut()
                .find(|t| t.id == entry.document_id)
                .expect("preflight verified actual copy");
            tab.path = Some(entry.to.clone());
            let record = self
                .records
                .get_mut(&entry.copy)
                .expect("preflight verified copy");
            record.path = tab.path.clone();
            record.generation += 1;
            for view in self.views.values_mut().filter(|v| v.copy == entry.copy) {
                view.generation = record.generation;
            }
            result.push(RenameReceipt {
                document_id: entry.document_id,
                working_copy: entry.copy,
                from: entry.from,
                to: entry.to,
            });
        }
        Ok(result)
    }
    /// Preflight before the actual caller's guarded Save As/rename; identity
    /// is optional for a not-yet-created destination. No filesystem action.
    pub fn can_rebind(
        &self,
        copies: &[Tab],
        document_id: u64,
        path: &Path,
        identity: Option<(u64, u64)>,
    ) -> Result<()> {
        self.validate_store(copies)?;
        let copy = *self
            .by_stable
            .get(&document_id)
            .ok_or(Error::UnknownDocument(document_id))?;
        if let Some(other) = copies.iter().find(|t| {
            t.id != document_id
                && (t
                    .path
                    .as_deref()
                    .is_some_and(|p| same_or_ambiguous_path(p, path))
                    || identity.is_some() && t.file_identity == identity)
        }) {
            return Err(Error::DuplicateCopy(other.id));
        }
        self.groups.can_bind_file(copy, path)?;
        Ok(())
    }
    /// Call immediately after the canonical Tab's successful guarded save or
    /// rename, before accepting other actions. Every view sees that same
    /// actual record; no new Tab or baseline is created here.
    pub fn rebind_after_save(&mut self, copies: &[Tab], document_id: u64) -> Result<()> {
        validate_identities(copies)?;
        let copy = *self
            .by_stable
            .get(&document_id)
            .ok_or(Error::UnknownDocument(document_id))?;
        let tab = copies
            .iter()
            .find(|t| t.id == document_id)
            .ok_or(Error::UnknownDocument(document_id))?;
        let path = tab
            .path
            .as_deref()
            .ok_or(Error::InvalidStore("saved file has no path"))?;
        if copies.len() != self.records.len()
            || copies.iter().any(|t| {
                t.viewport.is_some()
                    || t.id != document_id
                        && !self
                            .by_stable
                            .get(&t.id)
                            .and_then(|id| self.records.get(id))
                            .is_some_and(|r| r.identity_matches(t))
            })
        {
            return Err(Error::InvalidStore("another copy changed before rebind"));
        }
        if let Some(other) = copies.iter().find(|t| {
            t.id != document_id
                && t.path
                    .as_deref()
                    .is_some_and(|p| same_or_ambiguous_path(p, path))
        }) {
            return Err(Error::DuplicateCopy(other.id));
        }
        let record = &self.records[&copy];
        let next = record
            .generation
            .checked_add(1)
            .ok_or(Error::CounterExhausted)?;
        if record.stamp != DocumentStamp::capture(&tab.model.doc)
            || record.virtualized != tab.model.is_virtualized()
        {
            next.checked_add(1).ok_or(Error::CounterExhausted)?;
        }
        self.groups.bind_file_after_save(copy, path)?;
        let record = self.records.get_mut(&copy).expect("copy");
        record.path = tab.path.clone();
        record.file_identity = tab.file_identity;
        record.generation = next;
        for view in self.views.values_mut().filter(|view| view.copy == copy) {
            view.generation = next;
        }
        self.refresh_copy(copy, tab, None)?;
        Ok(())
    }
    fn close_states(
        &mut self,
        copies: &[Tab],
    ) -> Result<BTreeMap<WorkingCopyId, WorkingCopyState>> {
        self.validate_store(copies)?;
        let mut states = BTreeMap::new();
        for tab in copies {
            let copy = self.by_stable[&tab.id];
            self.refresh_copy(copy, tab, None)?;
            states.insert(
                copy,
                WorkingCopyState {
                    dirty: tab.model.doc.is_dirty(),
                    epoch: self.records[&copy].generation,
                },
            );
        }
        Ok(states)
    }
    fn release(&mut self, copies: &mut Vec<Tab>, result: CloseResult) -> CloseReceipt {
        let mut released = vec![];
        let mut ids = BTreeSet::new();
        for view in &result.closed_tabs {
            self.views.remove(view);
        }
        for copy in result.released_copies {
            if let Some(record) = self.records.remove(&copy) {
                self.by_stable.remove(&record.stable_id);
                ids.insert(record.stable_id);
                released.push(ReleasedCopy {
                    document_id: record.stable_id,
                    path: record.path,
                });
            }
        }
        // Drop actual canonical buffers only after successful final-reference
        // receipt. Other split views keep the exact existing Model.
        copies.retain(|tab| !ids.contains(&tab.id));
        CloseReceipt {
            closed_views: result.closed_tabs,
            released,
            removed_group: result.removed_group,
        }
    }
    fn close_capture(
        &self,
        target: &CloseTarget,
        copies: &[Tab],
        states: &BTreeMap<WorkingCopyId, WorkingCopyState>,
    ) -> Result<CloseCapture> {
        let ids: BTreeSet<_> = match target {
            CloseTarget::Views(views) => {
                if views.len() > fe_editor_groups::MAX_TABS {
                    return Err(CoreError::Capacity("close request").into());
                }
                views.iter().copied().collect()
            }
            CloseTarget::Group(group) => self
                .groups
                .group(*group)
                .ok_or(CoreError::UnknownGroup(*group))?
                .tabs()
                .iter()
                .map(|r| r.id)
                .collect(),
        };
        let mut view_keys = Vec::with_capacity(ids.len());
        let mut required_copies = BTreeSet::new();
        for view in ids {
            let handle = self.handle(copies, view)?;
            view_keys.push(CloseViewKey {
                view,
                group: handle.group,
                copy: handle.working_copy,
            });
            required_copies.insert(handle.working_copy);
        }
        let mut copy_keys = Vec::with_capacity(required_copies.len());
        for copy in required_copies {
            let record = self
                .records
                .get(&copy)
                .ok_or(Error::InvalidStore("missing close record"))?;
            let mut refs = vec![];
            for group in self.groups.layout().groups() {
                for reference in self.groups.group(group).expect("validated group").tabs() {
                    if reference.working_copy == copy {
                        refs.push((group, reference.id));
                    }
                }
            }
            refs.sort_unstable();
            copy_keys.push(CloseCopyKey {
                copy,
                document_id: record.stable_id,
                stamp: record.stamp,
                state: *states.get(&copy).ok_or(Error::StaleView)?,
                refs,
            });
        }
        Ok(CloseCapture {
            views: view_keys,
            copies: copy_keys,
        })
    }
    fn perform_close(
        &mut self,
        target: &CloseTarget,
        approvals: &[DiscardApproval],
        states: &BTreeMap<WorkingCopyId, WorkingCopyState>,
    ) -> std::result::Result<CloseResult, CoreError> {
        match target {
            CloseTarget::Views(views) => self
                .groups
                .close_tabs(views, approvals, |id| states.get(&id).copied()),
            CloseTarget::Group(group) => self
                .groups
                .close_group(*group, approvals, |id| states.get(&id).copied()),
        }
    }
    fn request_close(
        &mut self,
        copies: &mut Vec<Tab>,
        target: CloseTarget,
    ) -> Result<CloseDecision> {
        let states = self.close_states(copies)?;
        let capture = self.close_capture(&target, copies, &states)?;
        match self.perform_close(&target, &[], &states) {
            Ok(result) => Ok(CloseDecision::Closed(self.release(copies, result))),
            Err(CoreError::NeedsDiscard(required)) => {
                let dirty = required
                    .iter()
                    .map(|approval| {
                        let record = &self.records[&approval.working_copy];
                        DirtyClose {
                            document_id: record.stable_id,
                            path: record.path.clone(),
                        }
                    })
                    .collect();
                Ok(CloseDecision::NeedsDiscard(ViewCloseToken {
                    target,
                    capture,
                    required,
                    dirty,
                }))
            }
            Err(error) => Err(error.into()),
        }
    }
    /// Close a clean or non-final view immediately, otherwise return an exact
    /// one-use prompt token. The prompt must not accept a raw copy approval.
    pub fn request_close_view(
        &mut self,
        copies: &mut Vec<Tab>,
        view: TabId,
    ) -> Result<CloseDecision> {
        self.request_close(copies, CloseTarget::Views(vec![view]))
    }
    pub fn request_close_views(
        &mut self,
        copies: &mut Vec<Tab>,
        views: &[TabId],
    ) -> Result<CloseDecision> {
        if views.len() > fe_editor_groups::MAX_TABS {
            return Err(CoreError::Capacity("close request").into());
        }
        self.request_close(copies, CloseTarget::Views(views.to_vec()))
    }
    pub fn request_close_group(
        &mut self,
        copies: &mut Vec<Tab>,
        group: GroupId,
    ) -> Result<CloseDecision> {
        self.request_close(copies, CloseTarget::Group(group))
    }
    /// Confirmation can close precisely the captured views/group and live
    /// copy states, never a newly created/reassigned reference. No action on
    /// cancellation or stale membership, save, edit, rebind, reload or move.
    pub fn confirm_close(
        &mut self,
        copies: &mut Vec<Tab>,
        token: ViewCloseToken,
        explicitly_approved: bool,
    ) -> Result<CloseReceipt> {
        if !explicitly_approved {
            return Err(Error::NotApproved);
        }
        let states = self.close_states(copies)?;
        let capture = self
            .close_capture(&token.target, copies, &states)
            .map_err(|_| Error::StaleView)?;
        if capture != token.capture {
            return Err(Error::StaleView);
        }
        let result = self.perform_close(&token.target, &token.required, &states)?;
        Ok(self.release(copies, result))
    }
}
fn initial_input(tab: &Tab) -> ViewInput {
    if let Some(v) = &tab.viewport {
        let (anchor, head) = v.endpoints(&tab.model.doc);
        ViewInput {
            anchor,
            head,
            scroll: ScrollAnchor {
                first_row: v.first_visible_row(),
                ..Default::default()
            },
        }
    } else {
        ViewInput::default()
    }
}
fn valid_resource(path: &Path) -> bool {
    path.is_absolute()
        && path.file_name().is_some()
        && path.as_os_str().len() <= fe_editor_groups::MAX_PATH_BYTES
        && !path.as_os_str().as_encoded_bytes().contains(&0)
        && !path
            .components()
            .any(|c| matches!(c, Component::CurDir | Component::ParentDir))
}
fn validate_identities(copies: &[Tab]) -> Result<()> {
    if copies.len() > fe_editor_groups::MAX_COPIES {
        return Err(CoreError::Capacity("working-copy").into());
    }
    let mut ids = BTreeSet::new();
    let mut paths = BTreeSet::new();
    let mut identities = BTreeSet::new();
    for t in copies {
        if !ids.insert(t.id)
            || t.path.as_ref().is_some_and(|p| !paths.insert(p.clone()))
            || t.file_identity.is_some_and(|i| !identities.insert(i))
        {
            return Err(Error::DuplicateCopy(t.id));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::TextBuffer;
    use std::sync::Arc;

    fn tab(id: u64, path: &str, text: &str) -> Tab {
        Tab::from_opened(id, PathBuf::from(path), text.to_owned()).unwrap()
    }
    fn input(anchor: usize, head: usize, row: usize) -> ViewInput {
        ViewInput {
            anchor,
            head,
            scroll: ScrollAnchor {
                first_row: row,
                within_row: 3.5,
                horizontal: 15.,
            },
        }
    }
    fn pending(decision: CloseDecision) -> ViewCloseToken {
        match decision {
            CloseDecision::NeedsDiscard(token) => token,
            other => panic!("expected dirty prompt, got {other:?}"),
        }
    }
    fn closed(decision: CloseDecision) -> CloseReceipt {
        match decision {
            CloseDecision::Closed(receipt) => receipt,
            _ => panic!("expected completed close"),
        }
    }
    fn split_one(ws: &mut GroupWorkspace, copies: &[Tab]) -> (TabId, TabId) {
        let left = ws.active_view().unwrap();
        let result = ws
            .split(
                copies,
                ws.active_group(),
                Direction::Right,
                SplitMode::ActiveTab,
            )
            .unwrap();
        let right = ws.group(result.group).unwrap().active().unwrap();
        assert_ne!(left, right);
        (left, right)
    }
    #[test]
    fn split_real_model_and_saved_baseline_once_independent_view_selection_scroll() {
        let mut copies = vec![tab(42, "/synthetic/a.rs", "aa\n😀bb\ncc")];
        let baseline = copies[0].saved.as_ref().unwrap().clone();
        let mut ws = GroupWorkspace::adopt(
            &mut copies,
            Some(0),
            &BTreeMap::from([(42, input(4, 6, 1))]),
        )
        .unwrap();
        let (left, right) = split_one(&mut ws, &copies);
        assert_eq!(copies.len(), 1);
        assert_eq!(ws.working_copy_count(), 1);
        assert_eq!(ws.tab_count(), 2);
        assert_eq!(
            ws.handle(&copies, left).unwrap().index,
            ws.handle(&copies, right).unwrap().index
        );
        assert!(Arc::ptr_eq(copies[0].saved.as_ref().unwrap(), &baseline));
        let old = DocumentStamp::capture(&copies[0].model.doc);
        ws.record_after_render(&copies, right, old, input(0, 0, 0))
            .unwrap();
        assert_eq!(
            ws.view(left)
                .unwrap()
                .positions(&copies[0].model.doc)
                .anchor,
            4
        );
        let stamp = {
            let resolved = ws.resolve_mut(&mut copies, right).unwrap();
            assert!(resolved.focused);
            assert_eq!(resolved.copy.id, 42);
            assert_eq!(resolved.copy.model.insert_text("X\n", 0), 2);
            DocumentStamp::capture(&resolved.copy.model.doc)
        };
        ws.record_after_render(&copies, right, stamp, input(2, 2, 0))
            .unwrap();
        assert_eq!(copies[0].model.text, "X\naa\n😀bb\ncc");
        assert_eq!(copies[0].model.doc.to_string(), copies[0].model.text);
        let l = ws.view(left).unwrap().positions(&copies[0].model.doc);
        assert_eq!((l.anchor, l.head), (6, 8));
        assert_eq!(l.scroll.first_row, 2);
        assert_eq!(l.scroll.within_row, 3.5);
        let r = ws.view(right).unwrap().positions(&copies[0].model.doc);
        assert_eq!((r.anchor, r.head, r.scroll.first_row), (2, 2, 0));
        assert!(copies[0].model.doc.is_dirty());
        assert!(ws.validate(&copies));
    }
    #[test]
    fn queued_view_restore_validates_stamp_and_preserves_directed_state_once() {
        let mut copies = vec![tab(15, "/synthetic/restore.rs", "a\n🦀b\ncc")];
        let mut ws = GroupWorkspace::adopt(&mut copies, Some(0), &BTreeMap::new()).unwrap();
        let (_, view) = split_one(&mut ws, &copies);
        let stamp = DocumentStamp::capture(&copies[0].model.doc);
        let captured = input(4, 2, 1);
        ws.queue_view_restore(&copies, view, stamp, captured)
            .unwrap();
        let r = ws.resolve_mut(&mut copies, view).unwrap();
        assert_eq!(r.view.take_restore(&r.copy.model.doc), Some(captured));
        assert!(r.view.take_restore(&r.copy.model.doc).is_none());
        copies[0].model.doc.replace_bytes(0..1, "A").unwrap();
        copies[0].model.sync_small_mirror();
        let before = ws.view(view).unwrap().positions(&copies[0].model.doc);
        assert!(matches!(
            ws.queue_view_restore(&copies, view, stamp, input(0, 0, 0)),
            Err(Error::StaleView)
        ));
        assert_eq!(
            ws.view(view).unwrap().positions(&copies[0].model.doc),
            before
        );
    }
    #[test]
    fn overlapping_edit_and_undo_collapse_other_stale_ranges_safely() {
        let mut copies = vec![tab(1, "/synthetic/a", "abcdefghi")];
        let mut ws =
            GroupWorkspace::adopt(&mut copies, None, &BTreeMap::from([(1, input(4, 7, 0))]))
                .unwrap();
        let (left, right) = split_one(&mut ws, &copies);
        let old = DocumentStamp::capture(&copies[0].model.doc);
        let stamp = {
            let resolved = ws.resolve_mut(&mut copies, right).unwrap();
            resolved.copy.model.delete_char_range(5..6);
            DocumentStamp::capture(&resolved.copy.model.doc)
        };
        assert!(matches!(
            ws.record_after_render(&copies, right, old, input(5, 5, 0)),
            Err(Error::StaleView)
        ));
        ws.record_after_render(&copies, right, stamp, input(5, 5, 0))
            .unwrap();
        let l = ws.view(left).unwrap().positions(&copies[0].model.doc);
        assert_eq!((l.anchor, l.head), (6, 6));
        ws.record_after_render(&copies, left, stamp, input(1, 4, 0))
            .unwrap();
        let undo = {
            let resolved = ws.resolve_mut(&mut copies, right).unwrap();
            resolved.copy.model.history(false);
            DocumentStamp::capture(&resolved.copy.model.doc)
        };
        ws.record_after_render(&copies, right, undo, input(5, 5, 0))
            .unwrap();
        let l = ws.view(left).unwrap().positions(&copies[0].model.doc);
        assert_eq!(l.anchor, l.head);
        assert_eq!(copies[0].model.text, "abcdefghi");
    }
    #[test]
    fn last_dirty_reference_and_replaced_document_same_epoch_guard() {
        let mut original = Tab::new(7);
        original.model.insert_text("first", 0);
        let mut copies = vec![original];
        let mut ws = GroupWorkspace::adopt(&mut copies, None, &BTreeMap::new()).unwrap();
        let (left, right) = split_one(&mut ws, &copies);
        let closed = closed(ws.request_close_view(&mut copies, left).unwrap());
        assert!(closed.released.is_empty());
        assert_eq!(copies.len(), 1);
        assert!(copies[0].model.doc.is_dirty());
        let blocked = pending(ws.request_close_view(&mut copies, right).unwrap());
        let before = DocumentStamp::capture(&copies[0].model.doc);
        // Different actual Document with same numeric history revision/epoch.
        // This is a synthetic equivalent of replacing a local model.
        copies[0].model = super::super::model::Model::new(String::new());
        copies[0].model.insert_text("other", 0);
        let after = DocumentStamp::capture(&copies[0].model.doc);
        assert_eq!(before.change_epoch, after.change_epoch);
        assert_eq!(before.revision, after.revision);
        assert_ne!(before.instance, after.instance);
        assert!(matches!(
            ws.confirm_close(&mut copies, blocked, true),
            Err(Error::StaleView)
        ));
        let new = pending(ws.request_close_view(&mut copies, right).unwrap());
        assert_eq!(copies[0].model.text, "other");
        let done = ws.confirm_close(&mut copies, new, true).unwrap();
        assert_eq!(
            done.released,
            [ReleasedCopy {
                document_id: 7,
                path: None
            }]
        );
        assert!(copies.is_empty() && ws.validate(&copies));
    }
    #[test]
    fn promote_canonical_model_only_and_independent_actual_virtual_states() {
        let mut copies = vec![tab(8, "/synthetic/large.rs", "a\r\n😀b\nend")];
        let mut ws =
            GroupWorkspace::adopt(&mut copies, None, &BTreeMap::from([(8, input(3, 4, 1))]))
                .unwrap();
        let (left, right) = split_one(&mut ws, &copies);
        let token = ws.resolve_mut(&mut copies, right).unwrap().token;
        assert!(ws
            .promote_if_needed(&mut copies, token, VIRTUAL_THRESHOLD, input(3, 4, 1))
            .unwrap());
        assert!(copies[0].model.is_virtualized());
        assert!(copies[0].model.text.is_empty());
        assert!(copies[0].viewport.is_none());
        assert_eq!(copies.len(), 1);
        assert!(ws.view(left).unwrap().virtual_state().is_some());
        assert!(ws.view(right).unwrap().virtual_state().is_some());
        let stamp = {
            let r = ws.resolve_mut(&mut copies, right).unwrap();
            let state = r.view.virtual_state_mut().unwrap();
            state.select(&r.copy.model.doc, 0, 0);
            assert!(state.edit(&mut r.copy.model.doc, "z"));
            DocumentStamp::capture(&r.copy.model.doc)
        };
        ws.record_virtual_after_render(&copies, right, stamp)
            .unwrap();
        assert_eq!(copies[0].model.doc.to_string(), "za\r\n😀b\nend");
        let left_state = ws.view(left).unwrap().virtual_state().unwrap();
        assert_eq!(left_state.endpoints(&copies[0].model.doc), (4, 5));
        let right_state = ws.view(right).unwrap().virtual_state().unwrap();
        assert_eq!(right_state.endpoints(&copies[0].model.doc), (1, 1));
        assert!(ws.validate(&copies));
    }
    #[test]
    fn staged_duplicate_retains_unsaved_copy_and_hardlink_alias_reuses_model() {
        let mut a = tab(1, "/synthetic/a", "original");
        a.file_identity = Some((3, 9));
        a.model.insert_text("!", 8);
        let mut copies = vec![a];
        let mut ws = GroupWorkspace::adopt(&mut copies, None, &BTreeMap::new()).unwrap();
        let g = ws
            .split(
                &copies,
                ws.active_group(),
                Direction::Down,
                SplitMode::Empty,
            )
            .unwrap()
            .group;
        let existing = ws
            .open_existing(
                &copies,
                g,
                Path::new("/synthetic/alias"),
                Some((3, 9)),
                OpenOptions::default(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(existing.handle.document_id, 1);
        assert!(!existing.created_copy && existing.created_view);
        let mut other = tab(2, "/synthetic/alias", "staged");
        other.file_identity = Some((3, 9));
        other.model.insert_text(" dirty", 6);
        let rejected = ws
            .add_copy(&mut copies, g, other, OpenOptions::default())
            .unwrap_err();
        assert!(matches!(rejected.error, Error::DuplicateCopy(1)));
        assert_eq!(rejected.copy.model.text, "staged dirty");
        assert!(rejected.copy.model.doc.is_dirty());
        assert_eq!(copies[0].model.text, "original!");
        assert_eq!(copies.len(), 1);
        assert!(ws.validate(&copies));
    }
    #[test]
    fn merge_and_duplicate_move_drop_only_view_refs() {
        let mut a = Tab::new(1);
        a.model.insert_text("dirty", 0);
        let mut copies = vec![a];
        let mut ws = GroupWorkspace::adopt(&mut copies, None, &BTreeMap::new()).unwrap();
        let root = ws.active_group();
        let (left, right) = split_one(&mut ws, &copies);
        let dest = ws
            .move_view(&copies, right, root, OpenOptions::default())
            .unwrap();
        assert_eq!(dest.tab, left);
        assert_eq!(dest.removed_duplicate, Some(right));
        assert!(ws.view(right).is_none());
        assert_eq!(copies[0].model.text, "dirty");
        let empty = ws
            .layout()
            .groups()
            .into_iter()
            .find(|g| *g != root)
            .unwrap();
        ws.remove_group(&copies, empty).unwrap();
        assert_eq!(ws.tab_count(), 1);
        assert_eq!(copies.len(), 1);
        assert!(ws.validate(&copies));
    }
    #[test]
    fn resource_rebind_preserves_copy_and_invalidates_prior_view_token() {
        let mut copies = vec![tab(1, "/synthetic/a", "abc"), tab(2, "/synthetic/b", "def")];
        let mut ws = GroupWorkspace::adopt(&mut copies, Some(0), &BTreeMap::new()).unwrap();
        let (left, right) = split_one(&mut ws, &copies);
        let token = ws.resolve_mut(&mut copies, right).unwrap().token;
        assert!(ws.token_is_current(&copies, token, true));
        assert!(matches!(
            ws.can_rebind(&copies, 1, Path::new("/synthetic/b"), None),
            Err(Error::DuplicateCopy(2))
        ));
        let new = Path::new("/synthetic/c");
        ws.can_rebind(&copies, 1, new, None).unwrap();
        // Synthetic successful caller-side rename. No file touched.
        copies[0].path = Some(new.to_owned());
        ws.rebind_after_save(&copies, 1).unwrap();
        assert_eq!(ws.handle(&copies, left).unwrap().document_id, 1);
        assert_eq!(ws.handle(&copies, right).unwrap().document_id, 1);
        assert_eq!(copies[0].path.as_deref(), Some(new));
        assert!(!ws.token_is_current(&copies, token, true));
        assert!(ws.validate(&copies));
    }
    #[test]
    fn crlf_midpoint_and_invalid_scroll_capture_clamp() {
        let mut copies = vec![tab(3, "/synthetic/a", "A\r\n😀B")];
        let mut ws = GroupWorkspace::adopt(
            &mut copies,
            None,
            &BTreeMap::from([(
                3,
                ViewInput {
                    anchor: 2,
                    head: usize::MAX,
                    scroll: ScrollAnchor {
                        first_row: usize::MAX,
                        within_row: f32::NAN,
                        horizontal: -2.,
                    },
                },
            )]),
        )
        .unwrap();
        let r = ws
            .resolve_mut(&mut copies, ws.active_view().unwrap())
            .unwrap();
        let capture = r.view.take_restore(&r.copy.model.doc).unwrap();
        assert_eq!(capture.anchor, 1);
        assert_eq!(capture.head, r.copy.model.doc.len_chars());
        assert_eq!(capture.scroll.first_row, 1);
        assert_eq!(capture.scroll.within_row, 0.);
        assert_eq!(capture.scroll.horizontal, 0.);
    }
    #[test]
    fn clean_reload_replaces_only_document_and_baseline_preserving_every_view_id() {
        let mut a = tab(10, "/synthetic/a", "old text");
        a.file_identity = Some((1, 1));
        a.disk_state = Some(super::super::disk_changes::DiskState::Changed);
        let mut copies = vec![a];
        let mut ws =
            GroupWorkspace::adopt(&mut copies, None, &BTreeMap::from([(10, input(0, 4, 0))]))
                .unwrap();
        let (left, right) = split_one(&mut ws, &copies);
        let old_token = ws.resolve_mut(&mut copies, right).unwrap().token;
        let before = DocumentStamp::capture(&copies[0].model.doc);
        let reload = ws.prepare_reload(&copies, 10).unwrap();
        let mut staged = tab(999, "/synthetic/a", &"x".repeat(VIRTUAL_THRESHOLD + 1));
        staged.file_identity = Some((1, 2));
        let staged_baseline = staged.saved.as_ref().unwrap().clone();
        let receipt = ws.commit_reload(&mut copies, reload, staged).unwrap();
        assert_eq!(copies.len(), 1);
        assert_eq!(copies[0].id, 10);
        assert_eq!(receipt.working_copy, old_token.working_copy);
        assert_eq!(receipt.previous_instance, before.instance);
        assert_ne!(receipt.replacement.instance, before.instance);
        assert_eq!(copies[0].file_identity, Some((1, 2)));
        assert!(Arc::ptr_eq(
            copies[0].saved.as_ref().unwrap(),
            &staged_baseline
        ));
        assert!(!copies[0].model.doc.is_dirty());
        assert!(copies[0].model.is_virtualized() && copies[0].viewport.is_none());
        assert_eq!(copies[0].model.doc.len_bytes(), VIRTUAL_THRESHOLD + 1);
        assert!(ws.view(left).unwrap().virtual_state().is_some());
        assert!(ws.view(right).unwrap().virtual_state().is_some());
        assert_eq!(
            ws.handle(&copies, left).unwrap().working_copy,
            old_token.working_copy
        );
        assert_eq!(
            ws.handle(&copies, right).unwrap().working_copy,
            old_token.working_copy
        );
        assert!(!ws.token_is_current(&copies, old_token, true));
        let selection = ws.view(left).unwrap().positions(&copies[0].model.doc);
        assert_eq!(selection.anchor, selection.head);
        assert!(ws.validate(&copies));
    }

    #[test]
    fn reload_refuses_stale_or_dirty_or_alias_replacements_without_consuming_staged_tab() {
        let mut first = tab(1, "/synthetic/a", "first");
        first.file_identity = Some((4, 1));
        first.disk_state = Some(super::super::disk_changes::DiskState::Changed);
        let mut other = tab(2, "/synthetic/b", "second");
        other.file_identity = Some((4, 2));
        let mut copies = vec![first, other];
        let mut ws = GroupWorkspace::adopt(&mut copies, Some(0), &BTreeMap::new()).unwrap();
        let token = ws.prepare_reload(&copies, 1).unwrap();
        let mut staged = tab(3, "/synthetic/a", "alias");
        staged.file_identity = Some((4, 2));
        let rejected = ws.commit_reload(&mut copies, token, staged).unwrap_err();
        assert!(matches!(rejected.error, Error::DuplicateCopy(2)));
        assert_eq!(rejected.copy.model.text, "alias");
        assert_eq!(copies[0].model.text, "first");
        let token = ws.prepare_reload(&copies, 1).unwrap();
        let mut staged = tab(4, "/synthetic/a", "tampered baseline");
        staged.file_identity = Some((4, 3));
        staged.saved = copies[1].saved.clone();
        assert!(matches!(
            ws.commit_reload(&mut copies, token, staged)
                .unwrap_err()
                .error,
            Error::InvalidStore(_)
        ));
        let token = ws.prepare_reload(&copies, 1).unwrap();
        copies[0].model.insert_text(" dirty", 5);
        let mut staged = tab(5, "/synthetic/a", "scoped replacement");
        staged.file_identity = Some((4, 3));
        let rejected = ws.commit_reload(&mut copies, token, staged).unwrap_err();
        assert!(matches!(rejected.error, Error::StaleMutation));
        assert_eq!(rejected.copy.model.text, "scoped replacement");
        assert_eq!(copies[0].model.text, "first dirty");
        assert!(copies[0].model.doc.is_dirty());
        assert!(matches!(
            ws.prepare_reload(&copies, 1),
            Err(Error::StaleMutation)
        ));
        assert_eq!(copies.len(), 2);
        assert!(ws.validate(&copies));
    }

    #[test]
    fn directory_rename_exact_multi_receipt_preserves_dirty_model_and_all_views() {
        let mut a = tab(1, "/synthetic/pkg/a.rs", "a");
        a.file_identity = Some((5, 1));
        a.model.insert_text(" dirty", 1);
        let mut b = tab(2, "/synthetic/pkg/sub/b.rs", "b");
        b.file_identity = Some((5, 2));
        let third = tab(3, "/synthetic/out.rs", "out");
        let mut copies = vec![a, b, third];
        let old_doc = DocumentStamp::capture(&copies[0].model.doc);
        let baseline = copies[0].saved.clone().unwrap();
        let mut ws = GroupWorkspace::adopt(&mut copies, Some(0), &BTreeMap::new()).unwrap();
        let (left, right) = split_one(&mut ws, &copies);
        let old_token = ws.resolve_mut(&mut copies, right).unwrap().token;
        let plan = ws
            .prepare_rename(
                &copies,
                Path::new("/synthetic/pkg"),
                Path::new("/synthetic/renamed"),
            )
            .unwrap();
        let mut actual: Vec<_> = plan
            .expected()
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .collect();
        assert_eq!(actual.len(), 2);
        actual.reverse(); // Receipt ordering is not identity.
        let renamed = ws.commit_rename(&mut copies, plan, &actual).unwrap();
        assert_eq!(renamed.len(), 2);
        assert_eq!(
            copies[0].path.as_deref(),
            Some(Path::new("/synthetic/renamed/a.rs"))
        );
        assert_eq!(
            copies[1].path.as_deref(),
            Some(Path::new("/synthetic/renamed/sub/b.rs"))
        );
        assert_eq!(
            copies[2].path.as_deref(),
            Some(Path::new("/synthetic/out.rs"))
        );
        assert_eq!(copies[0].model.text, "a dirty");
        assert!(copies[0].model.doc.is_dirty());
        assert_eq!(DocumentStamp::capture(&copies[0].model.doc), old_doc);
        assert!(Arc::ptr_eq(copies[0].saved.as_ref().unwrap(), &baseline));
        assert_eq!(copies[0].file_identity, Some((5, 1)));
        assert_eq!(
            ws.handle(&copies, left).unwrap().working_copy,
            old_token.working_copy
        );
        assert_eq!(
            ws.handle(&copies, right).unwrap().working_copy,
            old_token.working_copy
        );
        assert!(!ws.token_is_current(&copies, old_token, true));
        assert!(ws.validate(&copies));
    }

    #[test]
    fn rename_preflight_conflict_or_mismatched_receipt_or_stale_copy_never_partially_rebinds() {
        let mut copies = vec![
            tab(1, "/synthetic/pkg/a", "a"),
            tab(2, "/synthetic/pkg/b", "b"),
            tab(3, "/synthetic/taken/a", "c"),
        ];
        let mut ws = GroupWorkspace::adopt(&mut copies, Some(0), &BTreeMap::new()).unwrap();
        assert!(matches!(
            ws.prepare_rename(
                &copies,
                Path::new("/synthetic/pkg"),
                Path::new("/synthetic/taken")
            ),
            Err(Error::DuplicateCopy(3))
        ));
        assert!(ws
            .prepare_rename(
                &copies,
                Path::new("/synthetic/pkg"),
                Path::new("/synthetic/pkg/child")
            )
            .is_err());
        let from = Path::new("/synthetic/pkg");
        let to = Path::new("/synthetic/new");
        let before = || {
            vec![
                Some(PathBuf::from("/synthetic/pkg/a")),
                Some(PathBuf::from("/synthetic/pkg/b")),
                Some(PathBuf::from("/synthetic/taken/a")),
            ]
        };
        let plan = ws.prepare_rename(&copies, from, to).unwrap();
        let actual: Vec<_> = plan
            .expected()
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .collect();
        assert!(matches!(
            ws.commit_rename(&mut copies, plan, &actual[..1]),
            Err(Error::StaleMutation)
        ));
        assert_eq!(
            copies.iter().map(|t| t.path.clone()).collect::<Vec<_>>(),
            before()
        );
        let plan = ws.prepare_rename(&copies, from, to).unwrap();
        let mut wrong: Vec<_> = plan
            .expected()
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .collect();
        wrong[1].1 = wrong[0].1.clone();
        assert!(matches!(
            ws.commit_rename(&mut copies, plan, &wrong),
            Err(Error::StaleMutation)
        ));
        assert_eq!(
            copies.iter().map(|t| t.path.clone()).collect::<Vec<_>>(),
            before()
        );
        let plan = ws.prepare_rename(&copies, from, to).unwrap();
        let actual: Vec<_> = plan
            .expected()
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .collect();
        copies[1].model.insert_text("!", 1);
        assert!(matches!(
            ws.commit_rename(&mut copies, plan, &actual),
            Err(Error::StaleMutation)
        ));
        assert_eq!(
            copies.iter().map(|t| t.path.clone()).collect::<Vec<_>>(),
            before()
        );
        assert_eq!(copies[1].model.text, "b!");
        assert!(ws.validate(&copies));
        assert!(ws
            .open_existing(
                &copies,
                ws.active_group(),
                Path::new("/synthetic/pkg/a"),
                None,
                OpenOptions::default()
            )
            .unwrap()
            .is_some());
        assert!(ws
            .open_existing(
                &copies,
                ws.active_group(),
                Path::new("/synthetic/new/a"),
                None,
                OpenOptions::default()
            )
            .unwrap()
            .is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn rename_preflight_catches_case_normalization_destination_alias() {
        let mut copies = vec![
            tab(1, "/synthetic/pkg/Café.RS", "a"),
            tab(2, "/synthetic/new/cafe\u{301}.rs", "b"),
        ];
        let mut ws = GroupWorkspace::adopt(&mut copies, None, &BTreeMap::new()).unwrap();
        assert!(matches!(
            ws.prepare_rename(
                &copies,
                Path::new("/synthetic/pkg"),
                Path::new("/synthetic/new")
            ),
            Err(Error::DuplicateCopy(2))
        ));
    }

    #[test]
    fn exact_close_token_refuses_new_ref_move_and_different_view_of_same_dirty_model() {
        let mut a = Tab::new(31);
        a.model.insert_text("dirty", 0);
        let mut copies = vec![a];
        let mut ws = GroupWorkspace::adopt(&mut copies, None, &BTreeMap::new()).unwrap();
        let view = ws.active_view().unwrap();
        let token = pending(ws.request_close_view(&mut copies, view).unwrap());
        assert_eq!(token.views().collect::<Vec<_>>(), [view]);
        assert_eq!(
            token.dirty_documents(),
            [DirtyClose {
                document_id: 31,
                path: None
            }]
        );
        let (left, right) = split_one(&mut ws, &copies);
        assert_eq!(left, view);
        assert!(matches!(
            ws.confirm_close(&mut copies, token, true),
            Err(Error::StaleView)
        ));
        assert_eq!(ws.tab_count(), 2);
        assert_eq!(copies.len(), 1);
        let token = pending(ws.request_close_views(&mut copies, &[left, right]).unwrap());
        let left_group = ws.handle(&copies, left).unwrap().group;
        let moved = ws
            .move_view(&copies, right, left_group, OpenOptions::default())
            .unwrap();
        assert_eq!(moved.removed_duplicate, Some(right));
        assert!(matches!(
            ws.confirm_close(&mut copies, token, true),
            Err(Error::StaleView)
        ));
        assert!(copies[0].model.doc.is_dirty());
        assert_eq!(ws.tab_count(), 1);
        let token = pending(ws.request_close_view(&mut copies, left).unwrap());
        assert!(matches!(
            ws.confirm_close(&mut copies, token, false),
            Err(Error::NotApproved)
        ));
        assert_eq!(copies[0].model.text, "dirty");
        let token = pending(ws.request_close_view(&mut copies, left).unwrap());
        let receipt = ws.confirm_close(&mut copies, token, true).unwrap();
        assert_eq!(receipt.closed_views, [left]);
        assert_eq!(
            receipt.released,
            [ReleasedCopy {
                document_id: 31,
                path: None
            }]
        );
        assert!(copies.is_empty() && ws.validate(&copies));
    }

    #[test]
    fn group_close_confirmation_is_atomic_if_any_member_changes_and_stale_on_new_tab() {
        let mut a = Tab::new(1);
        a.model.insert_text("a", 0);
        let mut b = Tab::new(2);
        b.model.insert_text("b", 0);
        let mut copies = vec![a, b];
        let mut ws = GroupWorkspace::adopt(&mut copies, None, &BTreeMap::new()).unwrap();
        let group = ws.active_group();
        let token = pending(ws.request_close_group(&mut copies, group).unwrap());
        assert_eq!(token.dirty_documents().len(), 2);
        let _ = ws
            .add_copy(&mut copies, group, Tab::new(3), OpenOptions::default())
            .unwrap();
        assert!(matches!(
            ws.confirm_close(&mut copies, token, true),
            Err(Error::StaleView)
        ));
        assert_eq!(copies.len(), 3);
        let token = pending(ws.request_close_group(&mut copies, group).unwrap());
        copies[0].model.insert_text("!", 1);
        assert!(matches!(
            ws.confirm_close(&mut copies, token, true),
            Err(Error::StaleView)
        ));
        assert_eq!(copies.len(), 3);
        assert_eq!(copies[0].model.text, "a!");
        let token = pending(ws.request_close_group(&mut copies, group).unwrap());
        let done = ws.confirm_close(&mut copies, token, true).unwrap();
        assert_eq!(done.released.len(), 3);
        assert!(done.removed_group.is_none());
        assert!(copies.is_empty() && ws.validate(&copies));
    }

    #[test]
    fn promotion_is_conditional_idempotent_and_exact_focused_token() {
        let mut copies = vec![tab(7, "/synthetic/promote", "a\nabc")];
        let mut ws =
            GroupWorkspace::adopt(&mut copies, None, &BTreeMap::from([(7, input(2, 3, 1))]))
                .unwrap();
        let (left, right) = split_one(&mut ws, &copies);
        let inactive = ws.resolve_mut(&mut copies, left).unwrap().token;
        let active = ws.resolve_mut(&mut copies, right).unwrap().token;
        assert!(matches!(
            ws.promote_if_needed(&mut copies, inactive, VIRTUAL_THRESHOLD, input(0, 0, 0)),
            Err(Error::StaleView)
        ));
        assert!(!ws
            .promote_if_needed(&mut copies, active, 1, input(0, 0, 0))
            .unwrap());
        assert!(!copies[0].model.is_virtualized());
        let stamp = DocumentStamp::capture(&copies[0].model.doc);
        let baseline = copies[0].saved.clone().unwrap();
        assert!(ws
            .promote_if_needed(&mut copies, active, VIRTUAL_THRESHOLD, input(4, 4, 1))
            .unwrap());
        assert_eq!(DocumentStamp::capture(&copies[0].model.doc), stamp);
        assert!(Arc::ptr_eq(copies[0].saved.as_ref().unwrap(), &baseline));
        assert!(copies[0].model.is_virtualized());
        assert!(!ws.token_is_current(&copies, active, true));
        let left_pos = ws.view(left).unwrap().positions(&copies[0].model.doc);
        let right_pos = ws.view(right).unwrap().positions(&copies[0].model.doc);
        assert_eq!((left_pos.anchor, left_pos.head), (2, 3));
        assert_eq!((right_pos.anchor, right_pos.head), (4, 4));
        let fresh = ws.resolve_mut(&mut copies, right).unwrap().token;
        assert!(!ws
            .promote_if_needed(&mut copies, fresh, VIRTUAL_THRESHOLD, input(0, 0, 0))
            .unwrap());
        assert_eq!(
            ws.view(right).unwrap().positions(&copies[0].model.doc),
            right_pos
        );
        assert!(ws.validate(&copies));
    }
}
