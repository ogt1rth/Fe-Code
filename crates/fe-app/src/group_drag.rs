//! Pinned Code OSS editorDropTarget.ts: native pointer drop geometry for
//! an actual local editor tab. No file/path ingestion or external drag data.
use eframe::egui::{self, Pos2, Rect};
use fe_editor_groups::Direction;

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) enum DropRegion { Center, Edge(Direction) }

/// Exact editor (not whole-group) drop policy: middle 80% horizontally AND
/// vertically moves into the group. Outside those thresholds, the preferred
/// right split uses outer thirds of width for left/right then upper/lower
/// halves for up/down (and conversely for preferred down).
pub(crate) fn body_region(rect:Rect,point:Pos2,prefer_right:bool,splitting:bool)->Option<DropRegion>{
    if !rect.is_positive()||!rect.contains(point){return None;}
    let x=(point.x-rect.left())/rect.width();let y=(point.y-rect.top())/rect.height();
    if !splitting||(x>0.1&&x<0.9&&y>0.1&&y<0.9){return Some(DropRegion::Center);}
    let edge=if prefer_right {
        if x<1./3.{Direction::Left}else if x>2./3.{Direction::Right}else if y<0.5{Direction::Up}else{Direction::Down}
    }else if y<1./3.{Direction::Up}else if y>2./3.{Direction::Down}else if x<0.5{Direction::Left}else{Direction::Right};
    Some(DropRegion::Edge(edge))
}
/// Source drag overlay previews half of the current body's extent for an
/// edge, the whole body for a center merge. Actual min/sizing decisions are
/// applied through EditorGroups, not by mutating this preview rectangle.
pub(crate) fn preview(rect:Rect,region:DropRegion)->Rect{
    let c=rect.center();
    match region{
        DropRegion::Center=>rect,
        DropRegion::Edge(Direction::Left)=>Rect::from_min_max(rect.min,egui::pos2(c.x,rect.bottom())),
        DropRegion::Edge(Direction::Right)=>Rect::from_min_max(egui::pos2(c.x,rect.top()),rect.max),
        DropRegion::Edge(Direction::Up)=>Rect::from_min_max(rect.min,egui::pos2(rect.right(),c.y)),
        DropRegion::Edge(Direction::Down)=>Rect::from_min_max(egui::pos2(rect.left(),c.y),rect.max),
    }
}
pub(crate) fn copy_modifier(m:egui::Modifiers,mac:bool)->bool{if mac{m.alt}else{m.ctrl}}
pub(crate) fn splitting_enabled(configured:bool,m:egui::Modifiers,mac:bool)->bool{
    configured ^ if mac{m.shift}else{m.alt}
}
/// Convert a pre-removal tab insertion boundary to a final index in the
/// same group. A cross-group insertion uses the original boundary.
pub(crate) fn reorder_index(from:usize,boundary:usize)->usize{
    if from<boundary{boundary-1}else{boundary}
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn exact_source_editor_drop_thresholds_preview_and_platform_modifiers(){
        use DropRegion::*;use Direction::*;
        let r=Rect::from_min_size(egui::pos2(20.,30.),egui::vec2(600.,300.));
        let at=|x:f32,y:f32|r.min+egui::vec2(x*r.width(),y*r.height());
        let region=|x,y,right,split|body_region(r,at(x,y),right,split);
        assert_eq!(region(0.5,0.5,true,true),Some(Center));
        assert_eq!(region(0.11,0.11,true,true),Some(Center));
        assert_eq!(region(0.05,0.05,true,true),Some(Edge(Left)));
        assert_eq!(region(0.95,0.05,true,true),Some(Edge(Right)));
        assert_eq!(region(0.5,0.05,true,true),Some(Edge(Up)));
        assert_eq!(region(0.5,0.95,true,true),Some(Edge(Down)));
        assert_eq!(region(0.05,0.05,false,true),Some(Edge(Up)));
        assert_eq!(region(0.05,0.5,false,true),Some(Edge(Left)));
        assert_eq!(region(0.01,0.01,true,false),Some(Center));
        assert_eq!(body_region(r,at(1.1,0.5),true,true),None);
        assert_eq!(preview(r,Edge(Right)).width(),300.);
        assert_eq!(preview(r,Edge(Down)).height(),150.);
        assert_eq!(preview(r,Center),r);
        assert!(copy_modifier(egui::Modifiers::ALT,true));
        assert!(copy_modifier(egui::Modifiers::CTRL,false));
        assert!(!splitting_enabled(true,egui::Modifiers::SHIFT,true));
        assert!(!splitting_enabled(true,egui::Modifiers::ALT,false));
        assert!(splitting_enabled(false,egui::Modifiers::SHIFT,true));
        assert!(splitting_enabled(false,egui::Modifiers::ALT,false));
        assert!(!splitting_enabled(false,egui::Modifiers::NONE,true));
        assert!(!splitting_enabled(false,egui::Modifiers::NONE,false));
        assert_eq!(reorder_index(0,3),2);
        assert_eq!(reorder_index(2,0),0);
        assert_eq!(reorder_index(2,3),2);
    }
}

use super::*;
use fe_editor_groups::{GroupId,OpenOptions,SplitMode};
use group_workspace::{DocumentStamp,ViewHandle,ViewInput,ScrollAnchor};

#[derive(Clone,Copy,Debug)]
pub(super) struct DragSource {pub handle:ViewHandle,pub stamp:DocumentStamp}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) enum Destination { Into{group:GroupId,index:Option<usize>}, Edge{group:GroupId,direction:Direction} }

impl App {
    pub(super) fn capture_tab_drag(&self,target:TabStripTarget)->Option<DragSource>{
        let handle=self.resolve_strip_target(target)?;
        let stamp=DocumentStamp::capture(&self.tabs.get(handle.index)?.model.doc);
        Some(DragSource{handle,stamp})
    }
    /// A real drag-start from the old single editor tab strip can adopt its
    /// actual source view. This avoids duplicate working copies or a
    /// synthetic path-based open. The grouped pane then owns the drop.
    pub(crate) fn begin_legacy_tab_drag(&mut self,copy_id:u64)->Result<(),String>{
        if self.small_ime.active() || self.active_virtual_composing(){return Err("Finish the current composition before dragging its editor.".into());}
        self.ensure_editor_groups().map_err(|e|e.to_string())?;
        let store=self.groups.as_ref().ok_or("Editor groups missing")?;
        let group=store.active_group();
        let handle=store.group(group).ok_or("Editor group missing")?.tabs().iter()
            .filter_map(|r|store.handle(&self.tabs,r.id).ok()).find(|h|h.document_id==copy_id)
            .ok_or("Dragged working copy changed")?;
        let stamp=DocumentStamp::capture(&self.tabs[handle.index].model.doc);
        self.group_present.dragging=Some(DragSource{handle,stamp});
        self.focus_editor=false;
        Ok(())
    }
    pub(super) fn commit_tab_drop(&mut self,source:DragSource,destination:Destination,copy:bool)->Result<(),String>{
        if !self.groups_interactive()||self.small_ime.active()||self.active_virtual_composing(){return Err("Finish the current editor action before moving the tab.".into());}
        let store=self.groups.as_ref().ok_or("Editor groups missing")?;
        let current=store.handle(&self.tabs,source.handle.view).map_err(|e|e.to_string())?;
        // Vec indexes can change without the drag changing; all stable
        // source identities and the live document stamp must still match.
        if current.group!=source.handle.group||current.working_copy!=source.handle.working_copy
            ||current.document_id!=source.handle.document_id
            ||DocumentStamp::capture(&self.tabs[current.index].model.doc)!=source.stamp
        {return Err("Dragged editor changed before drop".into());}
        let target=match destination{Destination::Into{group,..}|Destination::Edge{group,..}=>group};
        let target_group=store.group(target).ok_or("Drop target changed")?;
        let source_count=store.group(current.group).ok_or("Dragged group changed")?.tabs().len();
        let close_empty=self.prefs.values.close_empty_groups;
        // Moving a sole editor against its own edge cannot produce a second
        // nonempty group. A platform copy modifier explicitly can.
        if matches!(destination,Destination::Edge{..})&&target==current.group&&source_count==1&&!copy {return Ok(());}
        let copy=copy&&(target!=current.group||matches!(destination,Destination::Edge{..}));
        let insertion=match destination {
            Destination::Into{index:Some(boundary),..}=>{
                let boundary=boundary.min(target_group.tabs().len());
                let existing=target_group.tabs().iter().position(|r|r.working_copy==current.working_copy);
                Some(existing.map_or(boundary,|from|reorder_index(from,boundary)))
            }
            _=>None,
        };
        if matches!(destination,Destination::Into{index:None,..})&&target==current.group{return Ok(());}
        let sizing=match destination{
            Destination::Edge{group,direction}=>Some(self.measured_group_split_sizing(store.layout(),group,direction)),
            _=>None,
        };
        let live=if self.group_focus==Some(current.view)&&self.current==Some(current.index){self.select.or_else(||{
            self.focused_editor_widget().filter(|id|self.ui_ctx.memory(|m|m.has_focus(*id)))
                .map(|_|self.active_input_selection(&self.ui_ctx,false))
        })}else{None};
        let (stamp,input)={
            let store=self.groups.as_mut().ok_or("Editor groups missing")?;
            let r=store.resolve_mut(&mut self.tabs,current.view).map_err(|e|e.to_string())?;
            if r.handle!=current||r.token.stamp!=source.stamp{return Err("Dragged editor changed before drop".into());}
            let doc=&r.copy.model.doc;
            let mut input=r.view.positions(doc);
            if let Some(v)=r.view.virtual_state(){
                (input.anchor,input.head)=v.endpoints(doc);
                let (first_row,within_row,left)=v.session_scroll();
                input.scroll=ScrollAnchor{first_row,within_row,horizontal:left as f32};
            }
            if let Some(selection)=live{(input.anchor,input.head)=small_input::snap_selection(doc,selection);}
            (r.token.stamp,input)
        };
        let original_focus=self.groups.as_ref().unwrap().active_group();
        // Source editorDropTarget optimization: a sole editor moving to
        // another edge rehomes its existing group (same group/view IDs),
        // rather than create then discard a transient source group.
        if let Destination::Edge{group,direction}=destination {
            if close_empty&&!copy&&source_count==1&&group!=current.group {
                let store=self.groups.as_mut().unwrap();
                store.move_group_adjacent(&self.tabs,current.group,group,direction,sizing.unwrap()).map_err(|e|e.to_string())?;
                let restore=store.queue_view_restore(&self.tabs,current.view,stamp,input);
                return self.finish_dropped_view(current.view,None,input,restore.map_err(|e|e.to_string()),Ok(()));
            }
        }
        let (view,retired,restore,cleanup)={
            let store=self.groups.as_mut().ok_or("Editor groups missing")?;
            let (target,made)=match destination{
                Destination::Into{group,..}=>(group,false),
                Destination::Edge{group,direction}=>(store.split_sized(&self.tabs,group,direction,SplitMode::Empty,sizing.unwrap()).map_err(|e|e.to_string())?.group,true),
            };
            let opts=OpenOptions{index:insertion,activate:true};
            let transferred=if copy {
                store.copy_view(&self.tabs,current.view,target,opts).map(|opened|(opened.handle.view,None))
            }else{
                store.move_view(&self.tabs,current.view,target,opts).map(|moved|(moved.tab,moved.removed_duplicate))
            };
            let (view,retired)=match transferred{
                Ok(result)=>result,
                Err(reason)=>{
                    if made&&store.group(target).is_some_and(|g|g.tabs().is_empty()){
                        if let Err(rollback)=store.remove_group(&self.tabs,target).map(|_|()).and_then(|_|store.activate_group(original_focus)) {
                            return Err(format!("Tab drop refused: {reason}; empty group rollback failed: {rollback}"));
                        }
                    }
                    return Err(reason.to_string());
                }
            };
            let restore=store.queue_view_restore(&self.tabs,view,stamp,input).map_err(|e|e.to_string());
            let cleanup=if close_empty&&!copy&&store.group(current.group).is_some_and(|g|g.tabs().is_empty()){
                store.remove_group(&self.tabs,current.group).map(|_|()).map_err(|e|e.to_string())
            }else{Ok(())};
            (view,retired,restore,cleanup)
        };
        self.finish_dropped_view(view,retired,input,restore,cleanup)
    }
    fn finish_dropped_view(&mut self,view:fe_editor_groups::TabId,retired:Option<fe_editor_groups::TabId>,input:ViewInput,restore:Result<(),String>,cleanup:Result<(),String>)->Result<(),String>{
        if let Some(retired)=retired {
            let parked=self.parked_drivers.remove(&retired);
            let drivers=if self.group_focus==Some(retired){Some((std::mem::take(&mut self.edits),std::mem::take(&mut self.multi)))}else{parked};
            if let Some(drivers)=drivers {
                if self.group_focus==Some(view){(self.edits,self.multi)=drivers;}
                else{self.parked_drivers.insert(view,drivers);}
            }
            if self.ime_view_owner==Some(group_input::VirtualImeOwner::Group(retired)){self.ime_view_owner=Some(group_input::VirtualImeOwner::Fenced);}
        }
        self.sync_group_focus().map_err(|e|format!("Editor dropped; could not refresh focus: {e}"))?;
        if restore.is_ok(){
            self.select=None;
            if let Some(index)=self.current {
                if !self.tabs[index].model.is_virtualized(){
                    let widget=editor_surface::SurfaceKey::Group(view.get()).widget_id();
                    let mut state=egui::text_edit::TextEditState::default();
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(input.anchor),egui::text::CCursor::new(input.head))));
                    state.clear_undoer();egui::TextEdit::store_state(&self.ui_ctx,widget,state);
                }
            }
        }
        self.focus_editor=true;
        restore?;cleanup?;Ok(())
    }
}

#[derive(Clone,Copy)]
pub(super) struct DropPreview {pub destination:Destination,pub rect:Rect,pub tab_marker:bool,pub copy:bool}
impl DropPreview {
    pub fn paint(self,ui:&egui::Ui,palette:theme_ui::PaintPalette){
        if self.tab_marker {ui.painter().rect_filled(self.rect,0.,palette.tab_drop_border);}
        else{
            ui.painter().rect_filled(self.rect,0.,palette.editor_drop);
            if let Some(border)=palette.editor_drop_border{
                let r=self.rect.shrink(1.);
                let points=vec![r.left_top(),r.right_top(),r.right_bottom(),r.left_bottom(),r.left_top()];
                ui.painter().extend(egui::Shape::dashed_line(&points,egui::Stroke::new(2.,border),6.,4.));
            }
        }
    }
}
impl App {
    pub(super) fn current_tab_drop(&self,source:DragSource,point:Pos2,mods:egui::Modifiers)->Option<DropPreview>{
        let store=self.groups.as_ref()?;
        let current=store.handle(&self.tabs,source.handle.view).ok()?;
        if current.group!=source.handle.group||current.document_id!=source.handle.document_id||current.working_copy!=source.handle.working_copy
            ||DocumentStamp::capture(&self.tabs.get(current.index)?.model.doc)!=source.stamp{return None;}
        let pane=self.group_present.visible.iter().find(|p|exact_contains(p.pane,point))?;
        let copy=copy_modifier(mods,cfg!(target_os="macos"));
        if let Some(tabs)=pane.tabs.filter(|r|exact_contains(*r,point)){
            let mut boundary=0;let mut x=tabs.left();
            for hit in self.group_present.drag_hits.iter().filter(|h|h.target.group==pane.group.get()){
                if point.x<hit.rect.center().x{boundary=hit.index;x=hit.rect.left();break;}
                boundary=hit.index+1;x=hit.rect.right();
            }
            let marker=Rect::from_min_max(egui::pos2((x-1.).max(tabs.left()),tabs.top()),egui::pos2((x+1.).min(tabs.right()),tabs.bottom()));
            return Some(DropPreview{destination:Destination::Into{group:pane.group,index:Some(boundary)},rect:marker,tab_marker:true,copy});
        }
        let body=pane.body.filter(|r|exact_contains(*r,point))?;
        let prefer_right=self.preferred_group_direction()==Direction::Right;
        let splitting=splitting_enabled(self.prefs.values.split_on_drag_and_drop,mods,cfg!(target_os="macos"));
        let region=body_region(body,point,prefer_right,splitting)?;
        let source_count=store.group(current.group)?.tabs().len();
        let destination=match region{
            DropRegion::Center=>{
                if pane.group==current.group{return None;}
                Destination::Into{group:pane.group,index:None}
            }
            DropRegion::Edge(direction)=>{
                if !copy&&source_count==1&&pane.group==current.group{return None;}
                if (copy||source_count>1||!self.prefs.values.close_empty_groups)&&store.layout().groups().len()>=fe_editor_groups::MAX_GROUPS{return None;}
                Destination::Edge{group:pane.group,direction}
            }
        };
        Some(DropPreview{destination,rect:preview(body,region),tab_marker:false,copy})
    }
}
