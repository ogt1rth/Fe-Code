//! Independent local terminals. This collection is inert until an approved start;
//! selecting a tab routes input to its existing PTY and never launches a process.
use crate::{Error, LaunchConsent, SessionStatus, TerminalSession, TerminalSize};
use std::path::{Path, PathBuf};

/// Includes retained exited tabs, so scrollback and UI memory are bounded.
pub const MAX_TERMINAL_TABS: usize = 8;
/// Divide the original 16 × 4 KiB output budget among all live terminals.
pub(crate) const POLL_CHUNKS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalId(u64);
impl TerminalId {
    pub fn number(self) -> u64 {
        self.0
    }
}
pub struct TerminalTab {
    id: TerminalId,
    directory: PathBuf,
    workspace_directory: PathBuf,
    workspace_identity: Option<(u64,u64)>,
    task_label: Option<String>,
    profile: Option<(crate::ShellKind,crate::ShellMode,PathBuf)>,
    session: TerminalSession,
}
impl TerminalTab {
    pub fn id(&self) -> TerminalId {
        self.id
    }
    /// Folder at launch, not a guess about the shell's current directory.
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    /// Original selected workspace, distinct from a reviewed split cwd.
    pub fn workspace_directory(&self)->&Path{&self.workspace_directory}
    pub fn profile(&self)->Option<(crate::ShellKind,crate::ShellMode,&Path)> {
        self.profile.as_ref().map(|(kind,mode,path)|(*kind,*mode,path.as_path()))
    }
    pub fn task_label(&self) -> Option<&str> { self.task_label.as_deref() }
    pub fn session(&self) -> &TerminalSession {
        &self.session
    }
}
#[derive(Default)]
pub struct TerminalTabs {
    tabs: Vec<TerminalTab>,
    active: Option<TerminalId>,
    last_id: u64,
    groups: crate::groups::Groups,
}
impl TerminalTabs {
    pub fn all(&self) -> &[TerminalTab] { &self.tabs }
    pub fn groups(&self)->&[crate::TerminalGroup]{self.groups.all()}
    pub fn group_of(&self,id:TerminalId)->Option<&crate::TerminalGroup>{self.groups.group_of(id)}
    pub fn by_id(&self,id:TerminalId)->Option<&TerminalTab>{self.tabs.iter().find(|t|t.id==id)}
    pub fn session_mut(&mut self,id:TerminalId)->Option<&mut TerminalSession>{
        self.tabs.iter_mut().find(|t|t.id==id).map(|t|&mut t.session)
    }
    pub fn active_id(&self)->Option<TerminalId>{self.active}
    pub fn visible_ids(&self)->&[TerminalId]{
        self.active.and_then(|id|self.groups.group_of(id)).map(crate::TerminalGroup::members).unwrap_or(&[])
    }
    pub fn can_split(&self,anchor:TerminalId)->bool{
        self.has_room()&&self.active==Some(anchor)&&self.groups.can_split(anchor)
    }
    pub fn has_room(&self) -> bool {
        self.tabs.len() < MAX_TERMINAL_TABS && self.last_id < u64::MAX
    }
    pub fn live_count(&self) -> usize {
        self.tabs
            .iter()
            .filter(|t| !t.session.status().is_finished())
            .count()
    }
    pub fn active(&self) -> Option<&TerminalTab> {
        self.tabs.iter().find(|t| Some(t.id) == self.active)
    }
    pub fn active_session_mut(&mut self) -> Option<&mut TerminalSession> {
        self.tabs
            .iter_mut()
            .find(|t| Some(t.id) == self.active)
            .map(|t| &mut t.session)
    }
    pub fn select(&mut self, id: TerminalId) -> bool {
        if self.tabs.iter().any(|t| t.id == id) {
            self.active = Some(id);
            true
        } else {
            false
        }
    }
    pub fn start_user_shell(
        &mut self,
        dir: &Path,
        size: TerminalSize,
        consent: LaunchConsent,
    ) -> Result<TerminalId, Error> {
        if consent != LaunchConsent::Confirmed {
            return Err(Error::Denied);
        }
        self.open_with(dir, || {
            TerminalSession::start_user_shell(dir, size, consent)
        })
    }
    pub fn start_profile(&mut self,plan:crate::ShellLaunch,size:TerminalSize,consent:LaunchConsent)->Result<TerminalId,Error>{
        self.start_profile_in_group(None,plan,size,consent)
    }
    /// A split is a new independently reviewed shell in an existing exact
    /// selected group. Require the same original approved workspace identity;
    /// nested working folders are separately reviewed and never inferred as authority.
    pub fn split_profile(&mut self,anchor:TerminalId,plan:crate::ShellLaunch,size:TerminalSize,consent:LaunchConsent)->Result<TerminalId,Error>{
        self.start_profile_in_group(Some(anchor),plan,size,consent)
    }
    fn start_profile_in_group(&mut self,anchor:Option<TerminalId>,plan:crate::ShellLaunch,size:TerminalSize,consent:LaunchConsent)->Result<TerminalId,Error>{
        if consent!=LaunchConsent::Confirmed{return Err(Error::Denied);}
        if !self.has_room(){return Err(Error::TabCapacity);}
        if let Some(anchor)=anchor {
            if !self.can_split(anchor){return Err(Error::SplitUnavailable);}
            if self.by_id(anchor).is_none_or(|t|t.workspace_directory()!=plan.workspace_directory()||t.workspace_identity.is_some_and(|identity|identity!=plan.workspace_identity())){return Err(Error::InvalidDirectory);}
        }
        let profile=(plan.profile().kind(),plan.mode(),plan.profile().executable().to_owned());
        let directory=plan.directory().to_owned();
        let workspace_directory=plan.workspace_directory().to_owned();
        let workspace_identity=Some(plan.workspace_identity());
        let session=TerminalSession::start_profile(&plan,size,consent)?;
        self.last_id+=1;
        let id=TerminalId(self.last_id);
        if let Some(anchor)=anchor {
            if !self.groups.split(anchor,id){return Err(Error::SplitUnavailable);}
        } else {self.groups.create(id);}
        self.tabs.push(TerminalTab{id,directory,workspace_directory,workspace_identity,task_label:None,profile:Some(profile),session});
        self.active=Some(id);Ok(id)
    }
    pub(crate) fn open_with(
        &mut self,
        dir: &Path,
        start: impl FnOnce() -> Result<TerminalSession, Error>,
    ) -> Result<TerminalId, Error> {
        if !self.has_room() {
            return Err(Error::TabCapacity);
        }
        let session = start()?;
        self.last_id += 1;
        let id = TerminalId(self.last_id);
        self.groups.create(id);
        self.tabs.push(TerminalTab {
            id,
            directory: dir.to_owned(),
            workspace_directory:dir.to_owned(),
            workspace_identity:None,
            task_label: None,
            profile: Some((crate::ShellKind::Bash,crate::ShellMode::Clean,PathBuf::from("/bin/bash"))),
            session,
        });
        self.active = Some(id);
        Ok(id)
    }
    /// Adopt an already started explicitly approved task. A failed adoption
    /// drops its exact session, stopping the owned child rather than leaking it.
    pub fn adopt_task(&mut self, started: crate::StartedTask) -> Result<TerminalId, Error> {
        if !self.has_room() { return Err(Error::TabCapacity); }
        self.last_id += 1;
        let id = TerminalId(self.last_id);
        self.groups.create(id);
        self.tabs.push(TerminalTab { id, workspace_directory:started.cwd.clone(),workspace_identity:None,directory: started.cwd, task_label: Some(started.label), profile: None, session: started.session });
        self.active = Some(id);
        Ok(id)
    }
    /// Keep polling hidden PTYs. The aggregate read budget is at most 64 KiB.
    pub fn poll(&mut self) -> bool {
        let live = self.live_count();
        if live == 0 {
            return false;
        }
        let base = POLL_CHUNKS / live;
        let remainder = POLL_CHUNKS % live;
        let mut changed = false;
        for (n, tab) in self
            .tabs
            .iter_mut()
            .filter(|t| !t.session.status().is_finished())
            .enumerate()
        {
            // Poll every session even if a previous one changed.
            changed |= tab.session.poll_chunks(base + usize::from(n < remainder));
        }
        changed
    }
    /// A queued confirmation cannot accidentally stop a replacement tab.
    pub fn stop_selected(&mut self, id: TerminalId) -> bool {
        if Some(id) != self.active {
            return false;
        }
        let Some(session) = self.active_session_mut() else {
            return false;
        };
        if !matches!(session.status(), SessionStatus::Running) {
            return false;
        }
        session.close();
        true
    }
    /// Never dismiss a running, stopping or draining terminal.
    pub fn dismiss_finished(&mut self, id: TerminalId) -> bool {
        let Some(index) = self
            .tabs
            .iter()
            .position(|t| t.id == id && t.session.status().is_finished())
        else {
            return false;
        };
        self.tabs.remove(index);
        let adjacent=self.groups.remove(id);
        if self.active==Some(id){self.active=adjacent;}
        true
    }
}
