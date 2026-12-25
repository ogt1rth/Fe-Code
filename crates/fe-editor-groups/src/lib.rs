//! Local editor-group metadata, adapted from the Code-OSS EditorGroupModel,
//! EditorGroupView and EditorPart contracts (Copyright (c) Microsoft
//! Corporation; MIT, docs/parity/CODE-OSS-LICENSE.txt).
//!
//! A tab is a *reference* to a working copy, not a text buffer. Callers must
//! keep exactly one actual editable model per working-copy ID; this crate
//! never opens files, duplicates content, persists state or saves/discards
//! a document. A successful last-reference close explicitly returns the
//! released working-copy IDs so the caller can dispose those exact models.
#![forbid(unsafe_code)]
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub const MAX_GROUPS: usize = 16;
pub const MAX_TABS: usize = 256;
pub const MAX_COPIES: usize = 256;
pub const MAX_PATH_BYTES: usize = 4096;

macro_rules! id {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
        pub struct $name(u64);
        impl $name {
            pub fn get(self) -> u64 {
                self.0
            }
        }
    };
}
id!(GroupId);
id!(TabId);
id!(WorkingCopyId);
id!(SplitId);
// Never reuse a tab/copy/group ID during the process lifetime, including
// across a changed workspace/model. Stale UI operations or discard approvals
// must not alias freshly created entities.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
fn reserve_ids(n: usize) -> Result<Range<u64>, Error> {
    NEXT_ID
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| {
            id.checked_add(n as u64)
        })
        .map(|first| first..first + n as u64)
        .map_err(|_| Error::Capacity("identity"))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Axis {
    /// Left then right.
    Horizontal,
    /// Above then below.
    Vertical,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}
impl Direction {
    pub fn axis(self) -> Axis {
        match self {
            Self::Left | Self::Right => Axis::Horizontal,
            Self::Up | Self::Down => Axis::Vertical,
        }
    }
    fn before(self) -> bool {
        matches!(self, Self::Left | Self::Up)
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Layout {
    Group(GroupId),
    Split {
        id: SplitId,
        axis: Axis,
        /// First child's share in per-mille, bounded to 100..=900.
        first_per_mille: u16,
        first: Box<Layout>,
        second: Box<Layout>,
    },
}
impl Layout {
    /// DFS visual traversal; left/above branches precede right/below branches.
    pub fn groups(&self) -> Vec<GroupId> {
        let mut result = vec![];
        self.collect_groups(&mut result);
        result
    }
    fn collect_groups(&self, out: &mut Vec<GroupId>) {
        match self {
            Self::Group(id) => out.push(*id),
            Self::Split { first, second, .. } => {
                first.collect_groups(out);
                second.collect_groups(out);
            }
        }
    }
    /// One same-orientation run is the n-ary sibling list represented by
    /// the portable binary tree. Orthogonal subtrees remain atomic items.
    pub fn axis_items(&self, axis:Axis)->Vec<&Layout> {
        fn visit<'a>(node:&'a Layout,axis:Axis,out:&mut Vec<&'a Layout>){
            match node {
                Layout::Split{axis:own,first,second,..} if *own==axis=>{
                    visit(first,axis,out);visit(second,axis,out);
                }
                _=>out.push(node),
            }
        }
        let mut out=Vec::new();visit(self,axis,&mut out);out
    }
    fn direct_axis_group(&self,group:GroupId,axis:Axis)->bool {
        match self {
            Self::Group(id)=>*id==group,
            Self::Split{axis:own,first,second,..} if *own==axis=>
                first.direct_axis_group(group,axis)||second.direct_axis_group(group,axis),
            _=>false,
        }
    }
    /// Highest contiguous same-axis branch containing the target as a
    /// direct item, or the target leaf when splitting orthogonally.
    pub fn axis_run_for_group(&self,group:GroupId,axis:Axis)->Option<&Layout>{
        if self.direct_axis_group(group,axis){return Some(self);}
        match self {
            Self::Split{first,second,..}=>first.axis_run_for_group(group,axis).or_else(||second.axis_run_for_group(group,axis)),
            _=>None,
        }
    }
    fn direct_axis_split(&self,target:SplitId,axis:Axis)->bool{
        match self {
            Self::Split{id,axis:own,first,second,..} if *own==axis=>
                *id==target||first.direct_axis_split(target,axis)||second.direct_axis_split(target,axis),
            _=>false,
        }
    }
    pub fn axis_run_for_split(&self,target:SplitId)->Option<&Layout>{
        match self {
            Self::Split{axis,first,second,..}=>{
                if self.direct_axis_split(target,*axis){Some(self)}
                else{first.axis_run_for_split(target).or_else(||second.axis_run_for_split(target))}
            }
            _=>None,
        }
    }
    fn split_mut(&mut self,target:SplitId)->Option<&mut Layout>{
        match self {
            Self::Split{id,..} if *id==target=>Some(self),
            Self::Split{first,second,..}=>first.split_mut(target).or_else(||second.split_mut(target)),
            _=>None,
        }
    }
    /// Rebalance one flat sibling run while preserving the in-order divider
    /// IDs and all group/subtree identities. A balanced binary encoding also
    /// keeps every proportional ratio inside the existing session ABI.
    fn distribute_axis_run(&mut self,target:SplitId)->bool {
        let Some(Self::Split{id,axis,..})=self.axis_run_for_split(target) else{return false;};
        let (root,axis)=(*id,*axis);
        let run=self.split_mut(root).expect("existing split");
        fn flatten(node:Layout,axis:Axis,items:&mut Vec<Option<Layout>>,dividers:&mut Vec<SplitId>){
            match node{
                Layout::Split{id,axis:own,first,second,..} if own==axis=>{
                    flatten(*first,axis,items,dividers);dividers.push(id);flatten(*second,axis,items,dividers);
                }
                other=>items.push(Some(other)),
            }
        }
        fn balanced(items:&mut [Option<Layout>],dividers:&[SplitId],axis:Axis)->Layout{
            if items.len()==1{return items[0].take().expect("run item");}
            let n=items.len();let mid=n/2;
            let (first,second)=items.split_at_mut(mid);
            Layout::Split{id:dividers[mid-1],axis,
                first_per_mille:((mid*1000+n/2)/n) as u16,
                first:Box::new(balanced(first,&dividers[..mid-1],axis)),
                second:Box::new(balanced(second,&dividers[mid..],axis))}
        }
        let mut items=Vec::new();let mut dividers=Vec::new();
        flatten(run.clone(),axis,&mut items,&mut dividers);
        *run=balanced(&mut items,&dividers,axis);true
    }
    fn equal_run_removal(&self,group:GroupId)->Option<SplitId>{
        fn parent(node:&Layout,group:GroupId)->Option<(SplitId,Axis)>{
            match node {
                Layout::Split{id,axis,first,second,..}=>{
                    if matches!(first.as_ref(),Layout::Group(g) if *g==group)
                        || matches!(second.as_ref(),Layout::Group(g) if *g==group) {Some((*id,*axis))}
                    else{parent(first,group).or_else(||parent(second,group))}
                }
                _=>None,
            }
        }
        let (removed,axis)=parent(self,group)?;
        let run=self.axis_run_for_group(group,axis)?;
        fn weights(node:&Layout,axis:Axis,w:f64,out:&mut Vec<f64>,dividers:&mut Vec<SplitId>){
            match node{
                Layout::Split{id,axis:own,first_per_mille,first,second} if *own==axis=>{
                    let ratio=f64::from(*first_per_mille)/1000.;
                    weights(first,axis,w*ratio,out,dividers);dividers.push(*id);weights(second,axis,w*(1.-ratio),out,dividers);
                }
                _=>out.push(w),
            }
        }
        let mut sizes=Vec::new();let mut dividers=Vec::new();weights(run,axis,1.,&mut sizes,&mut dividers);
        // Selection of a default equal-removal run in the model can use
        // only its serialized proportions, including rounding tolerance.
        // Measured add/drag decisions use actual client pixels in the UI.
        let min=sizes.iter().copied().fold(f64::INFINITY,f64::min);
        let max=sizes.iter().copied().fold(f64::NEG_INFINITY,f64::max);
        if max-min<=0.002 {dividers.into_iter().find(|id|*id!=removed)}else{None}
    }
    fn insert(&mut self, target: GroupId, new: GroupId, id: SplitId, direction: Direction) -> bool {
        match self {
            Self::Group(existing) if *existing == target => {
                let (first, second) = if direction.before() {
                    (new, target)
                } else {
                    (target, new)
                };
                *self = Self::Split {
                    id,
                    axis: direction.axis(),
                    first_per_mille: 500,
                    first: Box::new(Self::Group(first)),
                    second: Box::new(Self::Group(second)),
                };
                true
            }
            Self::Group(_) => false,
            Self::Split { first, second, .. } => {
                first.insert(target, new, id, direction)
                    || second.insert(target, new, id, direction)
            }
        }
    }
    fn resize(&mut self, target: SplitId, ratio: u16) -> bool {
        match self {
            Self::Group(_) => false,
            Self::Split {
                id,
                first_per_mille,
                first,
                second,
                ..
            } => {
                if *id == target {
                    *first_per_mille = ratio;
                    true
                } else {
                    first.resize(target, ratio) || second.resize(target, ratio)
                }
            }
        }
    }
    fn remove(self, target: GroupId) -> Option<Self> {
        match self {
            Self::Group(id) => (id != target).then_some(Self::Group(id)),
            Self::Split {
                id,
                axis,
                first_per_mille,
                first,
                second,
            } => match (first.remove(target), second.remove(target)) {
                (Some(first), Some(second)) => Some(Self::Split {
                    id,
                    axis,
                    first_per_mille,
                    first: Box::new(first),
                    second: Box::new(second),
                }),
                (Some(rest), None) | (None, Some(rest)) => Some(rest),
                (None, None) => None,
            },
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Resource {
    /// Caller-resolved stable identity, not an authorization to open this path.
    File(PathBuf),
    Untitled,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TabRef {
    pub id: TabId,
    pub working_copy: WorkingCopyId,
}
#[derive(Debug)]
pub struct Group {
    tabs: Vec<TabRef>,
    mru: Vec<TabId>,
    active: Option<TabId>,
}
impl Group {
    fn new() -> Self {
        Self {
            tabs: vec![],
            mru: vec![],
            active: None,
        }
    }
    pub fn tabs(&self) -> &[TabRef] {
        &self.tabs
    }
    pub fn mru(&self) -> &[TabId] {
        &self.mru
    }
    pub fn active(&self) -> Option<TabId> {
        self.active
    }
    pub fn tab_for(&self, copy: WorkingCopyId) -> Option<TabId> {
        self.tabs
            .iter()
            .find(|t| t.working_copy == copy)
            .map(|t| t.id)
    }
    fn tab_index(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|r| r.id == id)
    }
    fn activate(&mut self, id: TabId) {
        self.active = Some(id);
        self.mru.retain(|x| *x != id);
        self.mru.insert(0, id);
    }
    fn insertion(&self, requested: Option<usize>) -> usize {
        requested
            .unwrap_or_else(|| {
                self.active
                    .and_then(|a| self.tab_index(a))
                    .map_or(self.tabs.len(), |i| i + 1)
            })
            .min(self.tabs.len())
    }
    fn insert(&mut self, tab: TabRef, opts: OpenOptions) {
        let i = self.insertion(opts.index);
        self.tabs.insert(i, tab);
        if self.active.is_none() || opts.activate {
            self.activate(tab.id);
        } else {
            // Upstream's inactive openings are MRU immediately after active.
            self.mru.insert(1.min(self.mru.len()), tab.id);
        }
    }
    fn move_to(&mut self, id: TabId, index: usize) {
        let Some(from) = self.tab_index(id) else {
            return;
        };
        let to = index.min(self.tabs.len() - 1);
        if from != to {
            let tab = self.tabs.remove(from);
            self.tabs.insert(to, tab);
        }
    }
    fn remove(&mut self, ids: &BTreeSet<TabId>) {
        self.tabs.retain(|t| !ids.contains(&t.id));
        self.mru.retain(|id| !ids.contains(id));
        if self.active.is_some_and(|id| ids.contains(&id)) {
            self.active = self.mru.first().copied();
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OpenOptions {
    /// None inserts immediately to the right of the active tab.
    pub index: Option<usize>,
    /// If true, activates both the opened tab and its group.
    pub activate: bool,
}
impl Default for OpenOptions {
    fn default() -> Self {
        Self {
            index: None,
            activate: true,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OpenResult {
    pub tab: TabId,
    pub working_copy: WorkingCopyId,
    pub created_tab: bool,
    /// Allocate one actual buffer only when this is true. A caller must have
    /// completed (or staged) any file read before creating its metadata.
    pub created_copy: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SplitMode {
    Empty,
    ActiveTab,
    AllTabs,
}
/// Pinned SplitView sizing decisions. UI resolves its default Auto mode
/// against actual sibling pixel widths/heights (<=2px difference).
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum SplitSizing { Split, Distribute }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SplitResult {
    pub group: GroupId,
    pub split: SplitId,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MoveResult {
    pub tab: TabId,
    pub working_copy: WorkingCopyId,
    /// Source reference removed due to a destination duplicate; it did not
    /// release the shared working copy.
    pub removed_duplicate: Option<TabId>,
}
/// Obtained synchronously from the real working-copy store, not from stale
/// per-tab flags. Epoch must change on all buffer mutations/replacements.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WorkingCopyState {
    pub dirty: bool,
    pub epoch: u64,
}
/// Return from a blocked close. Supply it only after an explicit user choice
/// to discard that exact working copy/revision. A subsequent edit invalidates
/// the choice even when the file path and tab IDs remain unchanged.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct DiscardApproval {
    pub working_copy: WorkingCopyId,
    pub epoch: u64,
}
#[derive(Debug, Default, Eq, PartialEq)]
pub struct CloseResult {
    pub closed_tabs: Vec<TabId>,
    pub released_copies: Vec<WorkingCopyId>,
    pub removed_group: Option<GroupId>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    UnknownGroup(GroupId),
    UnknownTab(TabId),
    UnknownWorkingCopy(WorkingCopyId),
    UnknownSplit(SplitId),
    InvalidResource,
    ResourceConflict(WorkingCopyId),
    Capacity(&'static str),
    LastGroup,
    GroupNotEmpty,
    SameGroup,
    InvalidRatio,
    MissingWorkingCopyState(WorkingCopyId),
    NeedsDiscard(Vec<DiscardApproval>),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownGroup(id) => write!(f, "Unknown group {}", id.get()),
            Self::UnknownTab(id) => write!(f, "Unknown tab {}", id.get()),
            Self::UnknownWorkingCopy(id) => write!(f, "Unknown working copy {}", id.get()),
            Self::UnknownSplit(id) => write!(f, "Unknown split {}", id.get()),
            Self::InvalidResource => f.write_str("Expected a verified absolute file identity"),
            Self::ResourceConflict(id) => {
                write!(f, "Path already has open working copy {}", id.get())
            }
            Self::Capacity(what) => write!(f, "Editor {what} limit reached"),
            Self::LastGroup => f.write_str("Cannot remove the last editor group"),
            Self::GroupNotEmpty => f.write_str("Group still owns tab references"),
            Self::SameGroup => f.write_str("Expected distinct editor groups"),
            Self::InvalidRatio => f.write_str("Split ratio must be 100..=900 per-mille"),
            Self::MissingWorkingCopyState(id) => {
                write!(f, "Working copy {} has no live state", id.get())
            }
            Self::NeedsDiscard(items) => write!(
                f,
                "{} dirty working cop{}",
                items.len(),
                if items.len() == 1 { "y" } else { "ies" }
            ),
        }
    }
}
impl std::error::Error for Error {}

pub struct EditorGroups {
    layout: Layout,
    groups: BTreeMap<GroupId, Group>,
    working_copies: BTreeMap<WorkingCopyId, Resource>,
    files: BTreeMap<PathBuf, WorkingCopyId>,
    mru_groups: Vec<GroupId>,
    active_group: GroupId,
}
impl Default for EditorGroups {
    fn default() -> Self {
        let id = GroupId(
            reserve_ids(1)
                .expect("process identity space exhausted")
                .start,
        );
        Self {
            layout: Layout::Group(id),
            groups: BTreeMap::from([(id, Group::new())]),
            working_copies: BTreeMap::new(),
            files: BTreeMap::new(),
            mru_groups: vec![id],
            active_group: id,
        }
    }
}
impl EditorGroups {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn layout(&self) -> &Layout {
        &self.layout
    }
    pub fn active_group(&self) -> GroupId {
        self.active_group
    }
    pub fn group(&self, id: GroupId) -> Option<&Group> {
        self.groups.get(&id)
    }
    pub fn mru_groups(&self) -> &[GroupId] {
        &self.mru_groups
    }
    pub fn group_count(&self) -> usize {
        self.groups.len()
    }
    pub fn tab_count(&self) -> usize {
        self.groups.values().map(|g| g.tabs.len()).sum()
    }
    pub fn working_copy_count(&self) -> usize {
        self.working_copies.len()
    }
    pub fn resource(&self, id: WorkingCopyId) -> Option<&Resource> {
        self.working_copies.get(&id)
    }
    pub fn file_copy(&self, path: &Path) -> Option<WorkingCopyId> {
        self.files.get(path).copied()
    }
    pub fn tab(&self, id: TabId) -> Option<(GroupId, TabRef)> {
        self.groups
            .iter()
            .find_map(|(group, g)| g.tabs.iter().find(|t| t.id == id).map(|r| (*group, *r)))
    }
    pub fn reference_count(&self, id: WorkingCopyId) -> usize {
        self.groups
            .values()
            .filter(|g| g.tab_for(id).is_some())
            .count()
    }
    fn check_group(&self, id: GroupId) -> Result<(), Error> {
        self.groups
            .contains_key(&id)
            .then_some(())
            .ok_or(Error::UnknownGroup(id))
    }
    fn capacity(
        &self,
        groups: usize,
        tabs: usize,
        copies: usize,
        ids: usize,
    ) -> Result<Range<u64>, Error> {
        if groups > MAX_GROUPS - self.group_count() {
            return Err(Error::Capacity("group"));
        }
        if tabs > MAX_TABS - self.tab_count() {
            return Err(Error::Capacity("tab"));
        }
        if copies > MAX_COPIES - self.working_copy_count() {
            return Err(Error::Capacity("working-copy"));
        }
        reserve_ids(ids)
    }
    pub fn activate_group(&mut self, id: GroupId) -> Result<(), Error> {
        self.check_group(id)?;
        self.active_group = id;
        self.mru_groups.retain(|g| *g != id);
        self.mru_groups.insert(0, id);
        Ok(())
    }
    pub fn activate_tab(&mut self, tab: TabId) -> Result<(), Error> {
        let (group, _) = self.tab(tab).ok_or(Error::UnknownTab(tab))?;
        self.groups
            .get_mut(&group)
            .expect("known group")
            .activate(tab);
        self.activate_group(group)
    }
    /// No path canonicalization, filesystem access, or file creation. Caller's
    /// working-copy store must supply one canonical identity for aliases.
    pub fn open_file(
        &mut self,
        group: GroupId,
        path: &Path,
        opts: OpenOptions,
    ) -> Result<OpenResult, Error> {
        validate_file(path)?;
        self.check_group(group)?;
        if let Some(copy) = self.file_copy(path) {
            return self.open_copy(group, copy, opts);
        }
        self.create_copy(group, Resource::File(path.to_owned()), opts)
    }
    pub fn new_untitled(&mut self, group: GroupId, opts: OpenOptions) -> Result<OpenResult, Error> {
        self.check_group(group)?;
        self.create_copy(group, Resource::Untitled, opts)
    }
    fn create_copy(
        &mut self,
        group: GroupId,
        resource: Resource,
        opts: OpenOptions,
    ) -> Result<OpenResult, Error> {
        let mut ids = self.capacity(0, 1, 1, 2)?;
        let copy = WorkingCopyId(ids.next().expect("reserved copy"));
        let tab = TabId(ids.next().expect("reserved tab"));
        if let Resource::File(path) = &resource {
            self.files.insert(path.clone(), copy);
        }
        self.working_copies.insert(copy, resource);
        self.groups.get_mut(&group).expect("known group").insert(
            TabRef {
                id: tab,
                working_copy: copy,
            },
            opts,
        );
        if opts.activate {
            self.activate_group(group)?;
        }
        Ok(OpenResult {
            tab,
            working_copy: copy,
            created_tab: true,
            created_copy: true,
        })
    }
    pub fn open_copy(
        &mut self,
        group: GroupId,
        copy: WorkingCopyId,
        opts: OpenOptions,
    ) -> Result<OpenResult, Error> {
        self.check_group(group)?;
        if !self.working_copies.contains_key(&copy) {
            return Err(Error::UnknownWorkingCopy(copy));
        }
        if let Some(tab) = self.groups[&group].tab_for(copy) {
            if let Some(index) = opts.index {
                self.groups
                    .get_mut(&group)
                    .expect("known group")
                    .move_to(tab, index);
            }
            if opts.activate {
                self.activate_tab(tab)?;
            }
            return Ok(OpenResult {
                tab,
                working_copy: copy,
                created_tab: false,
                created_copy: false,
            });
        }
        let tab = TabId(self.capacity(0, 1, 0, 1)?.start);
        self.groups.get_mut(&group).expect("known group").insert(
            TabRef {
                id: tab,
                working_copy: copy,
            },
            opts,
        );
        if opts.activate {
            self.activate_group(group)?;
        }
        Ok(OpenResult {
            tab,
            working_copy: copy,
            created_tab: true,
            created_copy: false,
        })
    }
    pub fn copy_tab(
        &mut self,
        tab: TabId,
        target: GroupId,
        opts: OpenOptions,
    ) -> Result<OpenResult, Error> {
        let (_, r) = self.tab(tab).ok_or(Error::UnknownTab(tab))?;
        self.open_copy(target, r.working_copy, opts)
    }
    /// Move preserves the tab ID when no destination duplicate exists. A
    /// duplicate reuses its existing destination ID and removes only the
    /// source reference, preserving its unique working copy and edits.
    pub fn move_tab(
        &mut self,
        tab: TabId,
        target: GroupId,
        opts: OpenOptions,
    ) -> Result<MoveResult, Error> {
        let (source, reference) = self.tab(tab).ok_or(Error::UnknownTab(tab))?;
        self.check_group(target)?;
        let copy = reference.working_copy;
        if source == target {
            if let Some(index) = opts.index {
                self.groups
                    .get_mut(&source)
                    .expect("known group")
                    .move_to(tab, index);
            }
            if opts.activate {
                self.activate_tab(tab)?;
            }
            return Ok(MoveResult {
                tab,
                working_copy: copy,
                removed_duplicate: None,
            });
        }
        let dest = self.groups[&target].tab_for(copy);
        // Open/insert destination before removing source. The last reference
        // never disappears, so no dirty-close path is invoked.
        let result = if let Some(existing) = dest {
            let g = self.groups.get_mut(&target).expect("known group");
            if let Some(index) = opts.index {
                g.move_to(existing, index);
            }
            if opts.activate {
                g.activate(existing);
            }
            MoveResult {
                tab: existing,
                working_copy: copy,
                removed_duplicate: Some(tab),
            }
        } else {
            self.groups
                .get_mut(&target)
                .expect("known group")
                .insert(reference, opts);
            MoveResult {
                tab,
                working_copy: copy,
                removed_duplicate: None,
            }
        };
        self.groups
            .get_mut(&source)
            .expect("known group")
            .remove(&BTreeSet::from([tab]));
        if opts.activate {
            self.activate_group(target)?;
        }
        Ok(result)
    }
    /// Update the identity metadata only *after* caller validates a successful
    /// scoped Save As/rename. All references keep the identical copy ID.
    pub fn bind_file_after_save(&mut self, copy: WorkingCopyId, path: &Path) -> Result<(), Error> {
        self.can_bind_file(copy, path)?;
        if let Some(Resource::File(old)) = self.working_copies.get(&copy) {
            self.files.remove(old);
        }
        self.files.insert(path.to_owned(), copy);
        self.working_copies
            .insert(copy, Resource::File(path.to_owned()));
        Ok(())
    }
    /// Side-effect-free conflict check for the caller *before* doing Save As.
    pub fn can_bind_file(&self, copy: WorkingCopyId, path: &Path) -> Result<(), Error> {
        validate_file(path)?;
        if !self.working_copies.contains_key(&copy) {
            return Err(Error::UnknownWorkingCopy(copy));
        }
        if let Some(other) = self.file_copy(path).filter(|other| *other != copy) {
            return Err(Error::ResourceConflict(other));
        }
        Ok(())
    }
    pub fn split(
        &mut self,
        group: GroupId,
        direction: Direction,
        mode: SplitMode,
    ) -> Result<SplitResult, Error> {
        // Explicit half-split retained for portable session restoration.
        self.split_with_sizing(group,direction,mode,SplitSizing::Split)
    }
    pub fn split_with_sizing(
        &mut self,
        group:GroupId,
        direction:Direction,
        mode:SplitMode,
        sizing:SplitSizing,
    )->Result<SplitResult,Error>{
        self.check_group(group)?;
        let original = &self.groups[&group];
        let refs: Vec<_> = match mode {
            SplitMode::Empty => vec![],
            SplitMode::ActiveTab => original
                .tabs
                .iter()
                .filter(|r| Some(r.id) == original.active)
                .copied()
                .collect(),
            SplitMode::AllTabs => original.tabs.clone(),
        };
        let previous_mru = original.mru.clone();
        let previous_active = original.active;
        let mut ids = self.capacity(1, refs.len(), 0, 2 + refs.len())?;
        let new = GroupId(ids.next().expect("reserved group"));
        let split = SplitId(ids.next().expect("reserved split"));
        let mut created = Group::new();
        let mut mapping = BTreeMap::new();
        for r in refs {
            let id = TabId(ids.next().expect("reserved tab"));
            mapping.insert(r.id, id);
            created.tabs.push(TabRef {
                id,
                working_copy: r.working_copy,
            });
        }
        created.mru = previous_mru
            .iter()
            .filter_map(|old| mapping.get(old).copied())
            .collect();
        created.active = previous_active.and_then(|old| mapping.get(&old).copied());
        let inserted = self.layout.insert(group, new, split, direction);
        debug_assert!(inserted);
        if sizing==SplitSizing::Distribute {
            let distributed=self.layout.distribute_axis_run(split);
            debug_assert!(distributed);
        }
        self.groups.insert(new, created);
        self.activate_group(new)?;
        Ok(SplitResult { group: new, split })
    }
    pub fn resize_split(&mut self, split: SplitId, ratio: u16) -> Result<(), Error> {
        if !(100..=900).contains(&ratio) {
            return Err(Error::InvalidRatio);
        }
        if !self.layout.resize(split, ratio) {
            return Err(Error::UnknownSplit(split));
        }
        Ok(())
    }
    /// A flat sibling divider can change several ratios in the portable
    /// binary encoding. Apply the measured changes atomically, never leave
    /// a partially resized tree if a divider identity went stale.
    pub fn resize_splits(&mut self,changes:&[(SplitId,u16)])->Result<(),Error>{
        if changes.len()>=MAX_GROUPS{return Err(Error::InvalidRatio);}
        let mut next=self.layout.clone();
        let mut seen=BTreeSet::new();
        for &(id,ratio) in changes{
            if !(100..=900).contains(&ratio)||!seen.insert(id){return Err(Error::InvalidRatio);}
            if !next.resize(id,ratio){return Err(Error::UnknownSplit(id));}
        }
        self.layout=next;Ok(())
    }
    /// Source sash reset distributes the entire parent same-axis sibling
    /// list when editor groups have no preferred size.
    pub fn distribute_split_run(&mut self,split:SplitId)->Result<(),Error>{
        if self.layout.distribute_axis_run(split){Ok(())}else{Err(Error::UnknownSplit(split))}
    }
    /// Rehome an actual group at another pane's edge. The source's group,
    /// tab and working-copy IDs all survive. This is the source editor
    /// drop-target optimization for moving a sole editor to an edge when
    /// empty groups close. No extra editor/view capacity is needed.
    pub fn move_group_adjacent(&mut self,source:GroupId,target:GroupId,direction:Direction,sizing:SplitSizing)->Result<SplitId,Error>{
        self.check_group(source)?;
        self.check_group(target)?;
        if source==target{return Err(Error::SameGroup);}
        let mut ids=self.capacity(0,0,0,1)?;
        let divider=SplitId(ids.next().expect("reserved divider"));
        let distribute=self.layout.equal_run_removal(source);
        let mut next=self.layout.clone().remove(source).ok_or(Error::LastGroup)?;
        if let Some(old)=distribute{next.distribute_axis_run(old);}
        if !next.insert(target,source,divider,direction){return Err(Error::UnknownGroup(target));}
        if sizing==SplitSizing::Distribute{next.distribute_axis_run(divider);}
        self.layout=next;
        self.activate_group(source)?;
        Ok(divider)
    }
    /// Remove an empty group without changing working copies. Last root stays.
    pub fn remove_empty_group(&mut self, group: GroupId) -> Result<(), Error> {
        self.check_group(group)?;
        if self.group_count() == 1 {
            return Err(Error::LastGroup);
        }
        if !self.groups[&group].tabs.is_empty() {
            return Err(Error::GroupNotEmpty);
        }
        let distribute=self.layout.equal_run_removal(group);
        self.groups.remove(&group);
        self.layout = self
            .layout
            .clone()
            .remove(group)
            .expect("at least one group remains");
        if let Some(divider)=distribute {self.layout.distribute_axis_run(divider);}
        self.mru_groups.retain(|g| *g != group);
        if self.active_group == group {
            self.active_group = self.mru_groups[0];
        }
        Ok(())
    }
    /// The Code-OSS remove-group behavior with editors is a *merge*, not
    /// closing/discarding them. Destination receives same references or dedups
    /// against existing refs. Explicit group selection determines the target.
    pub fn merge_group(
        &mut self,
        source: GroupId,
        target: GroupId,
    ) -> Result<Vec<MoveResult>, Error> {
        self.check_group(source)?;
        self.check_group(target)?;
        if source == target {
            return Err(Error::SameGroup);
        }
        let refs = self.groups[&source].tabs.clone();
        let old_active = self.groups[&source].active;
        let was_active = self.active_group == source;
        let mut moved = Vec::with_capacity(refs.len());
        for r in refs {
            let index = self.groups[&target].tabs.len();
            moved.push(self.move_tab(
                r.id,
                target,
                OpenOptions {
                    index: Some(index),
                    activate: was_active && Some(r.id) == old_active,
                },
            )?);
        }
        self.remove_empty_group(source)?;
        Ok(moved)
    }
    /// Standard group removal: merge to the most recently active other group.
    /// Never drop a working copy. Last root cannot be removed.
    pub fn remove_group(&mut self, group: GroupId) -> Result<Vec<MoveResult>, Error> {
        self.check_group(group)?;
        let target = self
            .mru_groups
            .iter()
            .copied()
            .find(|g| *g != group)
            .ok_or(Error::LastGroup)?;
        self.merge_group(group, target)
    }
    /// Atomic close of explicit tab references. Last-reference states are
    /// reread now on the owning UI thread. A blocked/unknown/stale approval
    /// changes neither tabs, order, layout, MRU nor copy ownership.
    pub fn close_tabs(
        &mut self,
        tabs: &[TabId],
        approvals: &[DiscardApproval],
        mut state: impl FnMut(WorkingCopyId) -> Option<WorkingCopyState>,
    ) -> Result<CloseResult, Error> {
        if tabs.len() > MAX_TABS || approvals.len() > MAX_COPIES {
            return Err(Error::Capacity("close request"));
        }
        let ids: BTreeSet<_> = tabs.iter().copied().collect();
        let mut counts = BTreeMap::<WorkingCopyId, usize>::new();
        for tab in &ids {
            let (_, r) = self.tab(*tab).ok_or(Error::UnknownTab(*tab))?;
            *counts.entry(r.working_copy).or_default() += 1;
        }
        let release: Vec<_> = counts
            .into_iter()
            .filter_map(|(copy, count)| (self.reference_count(copy) == count).then_some(copy))
            .collect();
        let mut blockers = vec![];
        for &copy in &release {
            let current = state(copy).ok_or(Error::MissingWorkingCopyState(copy))?;
            let required = DiscardApproval {
                working_copy: copy,
                epoch: current.epoch,
            };
            if current.dirty && !approvals.contains(&required) {
                blockers.push(required);
            }
        }
        if !blockers.is_empty() {
            return Err(Error::NeedsDiscard(blockers));
        }
        // No fallible work after the preflight decision. Caller disposes only
        // returned released_copies after successful commit.
        for g in self.groups.values_mut() {
            g.remove(&ids);
        }
        for copy in &release {
            if let Some(Resource::File(path)) = self.working_copies.remove(copy) {
                self.files.remove(&path);
            }
        }
        Ok(CloseResult {
            closed_tabs: ids.into_iter().collect(),
            released_copies: release,
            removed_group: None,
        })
    }
    pub fn close_tab(
        &mut self,
        tab: TabId,
        approvals: &[DiscardApproval],
        state: impl FnMut(WorkingCopyId) -> Option<WorkingCopyState>,
    ) -> Result<CloseResult, Error> {
        self.close_tabs(&[tab], approvals, state)
    }
    /// Explicit 'close editors and group', distinct from normal merge removal.
    /// Closing the sole remaining group keeps its empty root leaf.
    pub fn close_group(
        &mut self,
        group: GroupId,
        approvals: &[DiscardApproval],
        state: impl FnMut(WorkingCopyId) -> Option<WorkingCopyState>,
    ) -> Result<CloseResult, Error> {
        let tabs = self
            .groups
            .get(&group)
            .ok_or(Error::UnknownGroup(group))?
            .tabs
            .iter()
            .map(|r| r.id)
            .collect::<Vec<_>>();
        let mut result = self.close_tabs(&tabs, approvals, state)?;
        if self.group_count() > 1 {
            self.remove_empty_group(group)?;
            result.removed_group = Some(group);
        }
        Ok(result)
    }
    /// Expensive metadata-only invariant audit for deterministic tests/debug.
    pub fn validate(&self) -> bool {
        let leaves = self.layout.groups();
        let leaf_ids: BTreeSet<_> = leaves.iter().copied().collect();
        let groups: BTreeSet<_> = self.groups.keys().copied().collect();
        if leaves.len() != groups.len()
            || leaf_ids != groups
            || groups.is_empty()
            || self.mru_groups.len() != groups.len()
            || self.mru_groups.iter().copied().collect::<BTreeSet<_>>() != groups
            || self.mru_groups.first() != Some(&self.active_group)
        {
            return false;
        }
        let mut tabs = BTreeSet::new();
        let mut copies = BTreeSet::new();
        for g in self.groups.values() {
            let ids: BTreeSet<_> = g.tabs.iter().map(|r| r.id).collect();
            let group_copies: BTreeSet<_> = g.tabs.iter().map(|r| r.working_copy).collect();
            if g.tabs.len() != ids.len()
                || group_copies.len() != ids.len()
                || g.mru.len() != ids.len()
                || g.mru.iter().copied().collect::<BTreeSet<_>>() != ids
                || g.active != g.mru.first().copied()
            {
                return false;
            }
            for id in ids {
                if !tabs.insert(id) {
                    return false;
                }
            }
            copies.extend(group_copies);
        }
        if copies != self.working_copies.keys().copied().collect() {
            return false;
        }
        if self.files.len()
            != self
                .working_copies
                .values()
                .filter(|r| matches!(r, Resource::File(_)))
                .count()
        {
            return false;
        }
        self.files
            == self
                .working_copies
                .iter()
                .filter_map(|(id, resource)| match resource {
                    Resource::File(path) => Some((path.clone(), *id)),
                    Resource::Untitled => None,
                })
                .collect()
    }
}
fn validate_file(path: &Path) -> Result<(), Error> {
    if !path.is_absolute()
        || path.as_os_str().len() > MAX_PATH_BYTES
        || path.file_name().is_none()
        || path.as_os_str().as_encoded_bytes().contains(&0)
        || path
            .components()
            .any(|c| matches!(c, Component::CurDir | Component::ParentDir))
    {
        return Err(Error::InvalidResource);
    }
    Ok(())
}
