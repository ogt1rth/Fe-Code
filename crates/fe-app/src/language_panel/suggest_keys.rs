//! Keyboard ownership for an explicitly requested completion list. The
//! request, display and acceptance are separate actions. Never auto-accept.
use super::*;

#[derive(Default,Debug)]
pub(super) struct SuggestKeys {
    active: bool,
    selected: usize,
}
#[derive(Default)]
pub(super) struct Selection {
    pub selected: Option<usize>,
    pub accepted: Option<usize>,
    pub moved: bool,
}
fn id() -> egui::Id { egui::Id::new("fe-lsp-explicit-suggestion-list") }

fn exact_key(c: &egui::Context, key: egui::Key, allow_repeat: bool) -> bool {
    c.input_mut(|i| {
        let Some(at) = i.events.iter().position(|e| matches!(e, egui::Event::Key {
            key:k, modifiers, pressed:true, repeat, ..
        } if *k==key && modifiers.is_none() && (allow_repeat || !repeat))) else {
            return false;
        };
        i.events.remove(at);
        true
    })
}

impl SuggestKeys {
    pub(super) fn start(&mut self, c: &egui::Context) {
        self.selected=0;
        self.active=true;
        c.memory_mut(|m|m.request_focus(id()));
    }
    pub(super) fn clear(&mut self, c:&egui::Context) {
        self.active=false;
        c.memory_mut(|m|m.surrender_focus(id()));
    }
    pub(super) fn forget(&mut self) { self.active=false; }
    pub(super) fn owns(&self,c:&egui::Context)->bool {
        self.active && c.input(|i| i.focused) && c.memory(|m| m.has_focus(id()))
    }
    pub(super) fn escape(&mut self, c:&egui::Context)->bool {
        if !self.active || !c.input(|i|i.focused) { return false; }
        // egui may surrender focus at frame start for Escape. Never consume
        // keys when another widget owns focus.
        let owned=c.memory(|m| m.has_focus(id()) || (m.focused().is_none() && m.had_focus_last_frame(id())));
        if owned && exact_key(c,egui::Key::Escape,false) {
            self.clear(c);
            true
        } else {false}
    }
    /// Place a single navigable focus target. Losing focus disables keyboard
    /// acceptance; a late server reply must never reclaim focus.
    pub(super) fn register_at(&mut self,ui:&egui::Ui,rect:egui::Rect) {
        let _=ui.interact(rect,id(),egui::Sense::focusable_noninteractive());
        if !self.owns(ui.ctx()) { self.clear(ui.ctx()); return; }
        ui.memory_mut(|m| m.set_focus_lock_filter(id(),egui::EventFilter {
            vertical_arrows:true, escape:true, ..Default::default()
        }));
    }
    pub(super) fn choose(&mut self, ui:&egui::Ui, items:&[fe_lsp::CompletionItem])->Selection {
        if !self.owns(ui.ctx()) { return Selection::default(); }
        // Keep an absolute item index. In steady-state paint, the selected
        // row is validated in O(1), without allocating a filtered index list.
        let mut selected = items.get(self.selected).filter(|i| i.edit.is_some())
            .map(|_| self.selected).or_else(||items.iter().position(|i|i.edit.is_some()));
        let before = selected;
        let mut accepted = None;
        ui.input_mut(|input| input.events.retain(|event| {
            let egui::Event::Key {key,modifiers,pressed:true,repeat,..} = event else { return true; };
            if !modifiers.is_none() || !matches!(key,egui::Key::ArrowUp|egui::Key::ArrowDown|egui::Key::Enter) {return true;}
            if accepted.is_some() {return false;}
            if let Some(index) = selected {
                match key {
                    egui::Key::ArrowUp => {
                        if let Some(prev) = items[..index].iter().rposition(|i|i.edit.is_some()){ selected=Some(prev); }
                    }
                    egui::Key::ArrowDown => {
                        if let Some(next)=items.iter().enumerate().skip(index+1).find(|(_,i)|i.edit.is_some()){
                            selected=Some(next.0);
                        }
                    }
                    egui::Key::Enter if !repeat => accepted=selected,
                    _ => {}
                }
            }
            false
        }));
        self.selected=selected.unwrap_or(0);
        Selection{selected,accepted,moved:before!=selected}
    }
}

impl LanguagePanel {
    pub(crate) fn dismiss_suggestions_on_escape(&mut self,c:&egui::Context)->bool {
        if self.dismiss_hover_on_escape(c){return true;}
        if !self.suggest_keys.escape(c) {return false;}
        if let (Some(id),Some(server))=(self.pending_query.take(),self.session.as_mut()){
            let _=server.cancel_request(id);
        }
        self.query_reply=None;
        self.inline_suggest=false;
        self.status="Suggestions dismissed. No edit was applied.".into();
        true
    }
}
