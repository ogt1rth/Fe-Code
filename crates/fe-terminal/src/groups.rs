//! Native terminal instance groups following the pinned Code-OSS
//! terminalGroup/terminalGroupService model. Stable IDs survive removal of
//! the first pane; creating/splitting geometry itself never starts a PTY.
use crate::TerminalId;

pub const MAX_GROUP_PANES:usize=4;
#[derive(Clone,Copy,Debug,Eq,PartialEq,Ord,PartialOrd,Hash)]
pub struct TerminalGroupId(u64);
impl TerminalGroupId {
    pub fn number(self)->u64{self.0}
}
#[derive(Debug)]
pub struct TerminalGroup {
    id:TerminalGroupId,
    members:Vec<TerminalId>,
}
impl TerminalGroup {
    pub fn id(&self)->TerminalGroupId{self.id}
    pub fn members(&self)->&[TerminalId]{&self.members}
}
#[derive(Default)]
pub(crate) struct Groups {
    groups:Vec<TerminalGroup>,
}
impl Groups {
    pub(crate) fn all(&self)->&[TerminalGroup]{&self.groups}
    pub(crate) fn group_of(&self,terminal:TerminalId)->Option<&TerminalGroup>{
        self.groups.iter().find(|g|g.members.contains(&terminal))
    }
    pub(crate) fn can_split(&self,anchor:TerminalId)->bool{
        self.group_of(anchor).is_some_and(|group|group.members.len()<MAX_GROUP_PANES)
    }
    pub(crate) fn create(&mut self,id:TerminalId){
        debug_assert!(self.group_of(id).is_none());
        self.groups.push(TerminalGroup{id:TerminalGroupId(id.number()),members:vec![id]});
    }
    pub(crate) fn split(&mut self,anchor:TerminalId,new:TerminalId)->bool{
        if self.group_of(new).is_some(){return false;}
        let Some(group)=self.groups.iter_mut().find(|g|g.members.contains(&anchor))else{return false};
        if group.members.len()>=MAX_GROUP_PANES{return false;}
        let index=group.members.iter().position(|id|*id==anchor).unwrap()+1;
        group.members.insert(index,new);true
    }
    /// Adjacent sibling wins first. A group remains stable even when its
    /// original terminal ID is gone; empty groups disappear.
    pub(crate) fn remove(&mut self,id:TerminalId)->Option<TerminalId>{
        let group_index=self.groups.iter().position(|g|g.members.contains(&id))?;
        let group=&mut self.groups[group_index];
        let member_index=group.members.iter().position(|m|*m==id).unwrap();
        group.members.remove(member_index);
        if !group.members.is_empty(){
            return group.members.get(member_index).or_else(||group.members.last()).copied();
        }
        self.groups.remove(group_index);
        self.groups.get(group_index).or_else(||self.groups.last()).and_then(|g|g.members.first()).copied()
    }
}
