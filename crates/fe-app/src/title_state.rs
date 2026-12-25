//! Source-inspired workbench navigation and layout controls. The pinned
//! editorActions.ts uses the actual navigation history for Go Back/Forward,
//! not the visual order of editor tabs. This bounded initial native stack
//! records visited live working copies and restores exact unchanged selections.
use super::*;

const HISTORY_LIMIT: usize = 128;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Visit { copy: u64, instance: u64, epoch: u64, selection: (usize,usize) }
#[derive(Default)]
struct History { visits: Vec<Visit>, current: usize }
impl History {
    fn observe(&mut self, entry: Visit) {
        if let Some(old)=self.visits.get_mut(self.current) {
            if old.copy==entry.copy && old.instance==entry.instance { *old=entry; return; }
            self.visits.truncate(self.current+1);
        }
        if self.visits.len()==HISTORY_LIMIT { self.visits.remove(0); }
        self.visits.push(entry); self.current=self.visits.len()-1;
    }
    fn target(&self, direction:isize, tabs:&[model::Tab])->Option<(usize,usize)> {
        let mut i=self.current;
        loop {
            i=i.checked_add_signed(direction)?;
            let entry=self.visits.get(i)?;
            if let Some(index)=tabs.iter().position(|t| t.id==entry.copy && t.model.doc.instance_id()==entry.instance) { return Some((i,index)); }
        }
    }
}
pub(super) struct TitleState {
    history: History,
    pub(super) secondary: bool,
    pub(super) activity: bool,
    pub(super) customize: bool,
}
impl Default for TitleState {
    fn default()->Self { Self { history: History::default(),secondary:false,activity:true,customize:false } }
}
impl App {
    pub(super) fn observe_title_history(&mut self) {
        if self.prefs.settings_open() || self.language.tools_open() || self.key_sheet || self.scm.editor_open() {return;}
        if let Some(tab)=self.current.and_then(|i|self.tabs.get(i)) {
            let selection=self.select.unwrap_or_else(||self.active_input_selection(&self.ui_ctx,false));
            let len=tab.model.doc.len_chars();
            self.title_state.history.observe(Visit{copy:tab.id,instance:tab.model.doc.instance_id(),epoch:tab.model.doc.change_epoch(),selection:(selection.0.min(len),selection.1.min(len))});
        }
    }
    pub(super) fn can_navigate_title(&self, direction:isize)->bool {self.title_state.history.target(direction,&self.tabs).is_some()}
    pub(super) fn navigate_title(&mut self,direction:isize) {
        self.observe_title_history();
        let Some((position,index))=self.title_state.history.target(direction,&self.tabs) else {return;};
        let visit=self.title_state.history.visits[position];
        if self.focus_copy_checked(index).is_ok() {
            self.title_state.history.current=position;
            self.prefs.close_settings(); self.language.close_tools(); self.key_sheet=false; self.scm.close_editor();
            let tab=&self.tabs[index];
            if tab.model.doc.change_epoch()==visit.epoch && visit.selection.0<=tab.model.doc.len_chars() && visit.selection.1<=tab.model.doc.len_chars() { self.select=Some(visit.selection); }
        }
    }
    pub(super) fn set_primary_sidebar_location(&mut self, right:bool) {
        let mut next=(**self.prefs.user_snapshot()).clone();
        if next.set("workbench.sideBar.location",fe_settings::SettingValue::Choice(if right {"right"}else{"left"}.into())).is_ok(){self.prefs.set_user(next);}
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn visited_order_not_tab_order_skips_closed_and_reused_copy() {
        let tabs=vec![model::Tab::new(1), model::Tab::new(2), model::Tab::new(3)];
        let visit=|t:&model::Tab| Visit{copy:t.id,instance:t.model.doc.instance_id(),epoch:t.model.doc.change_epoch(),selection:(0,0)};
        let mut h=History::default();
        h.observe(visit(&tabs[0])); h.observe(visit(&tabs[2])); h.observe(visit(&tabs[1]));
        assert_eq!(h.target(-1,&tabs),Some((1,2)));h.current=1;
        h.observe(visit(&tabs[2]));assert_eq!(h.target(1,&tabs),Some((2,1)));
        h.current=2;
        let replaced=vec![model::Tab::new(3),model::Tab::new(2)];
        assert!(h.target(-1,&replaced).is_none());
        h.current=0;h.observe(visit(&tabs[1]));assert!(h.target(1,&tabs).is_none());
        assert_eq!(h.visits.len(),2);
    }
}
