//! Optional visual row gap in the small native TextEdit. The text job,
//! document, scalar indices, selection and undo history are never altered.
//! A transformed galley is reused until the source Arc or dimensions change.
use eframe::egui;
use std::sync::Arc;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) struct Request{
    pub widget:egui::Id,pub instance:u64,pub epoch:u64,pub line:usize,pub lines:u8,
}
#[derive(Clone)]
struct Cached{
    request:Request, original:Arc<egui::Galley>, transformed:Arc<egui::Galley>, y:f32,height:f32,
}
#[derive(Clone,Copy)]
pub(crate) struct Band{
    pub request:Request,pub rect:egui::Rect,pub clip:egui::Rect,pub layer:egui::LayerId,pass:u64,
}
fn id(k:&str)->egui::Id{egui::Id::new(("fe-native-marker-zone",k))}
pub(crate) fn set(c:&egui::Context,request:Request){
    c.data_mut(|d|{d.insert_temp(id("request"),request);d.insert_temp(id("reveal"),request);d.remove::<Band>(id("painted"));});
}
/// Owner changes may discard their overlay state before the next editor pass.
/// Release an old band's galley only when neither marker nor Peek owns it.
pub(crate) fn clear_orphan(c:&egui::Context){
    if c.data(|d|d.get_temp::<Request>(id("request")).is_some()){clear(c);}
}
pub(crate) fn clear(c:&egui::Context){
    c.data_mut(|d|{d.remove::<Request>(id("request"));d.remove::<Request>(id("reveal"));d.remove::<Cached>(id("layout"));d.remove::<Band>(id("painted"));});
}
pub(crate) fn active(c:&egui::Context,widget:egui::Id,instance:u64,epoch:u64)->Option<Request>{
    c.data(|d|d.get_temp::<Request>(id("request"))).filter(|r|r.widget==widget&&r.instance==instance&&r.epoch==epoch)
}
fn transformed(original:&egui::Galley,logical_line:usize,height:f32)->Option<(egui::Galley,f32)>{
    if !height.is_finite() || height<=0. {return None;}
    let mut logical=0;
    let at=original.rows.iter().enumerate().find_map(|(i,row)|{
        let end=row.ends_with_newline || i+1==original.rows.len();
        if !end{return None;}
        if logical==logical_line{return Some(i);}
        logical+=1;None
    })?;
    let y=original.rows[at].rect.bottom();
    let delta=egui::vec2(0.,height);
    let mut galley=original.clone();
    for row in galley.rows.iter_mut().skip(at+1){
        row.rect=row.rect.translate(delta);
        for g in &mut row.glyphs{g.pos+=delta;}
        for v in &mut row.visuals.mesh.vertices{v.pos+=delta;}
        row.visuals.mesh_bounds=row.visuals.mesh_bounds.translate(delta);
    }
    galley.rect.max.y+=height;
    galley.mesh_bounds=galley.rows.iter().fold(egui::Rect::NOTHING,|bounds,r|bounds.union(r.visuals.mesh_bounds));
    Some((galley,y))
}
pub(crate) fn reserve(c:&egui::Context,r:Option<Request>,row:f32,original:Arc<egui::Galley>)->Arc<egui::Galley>{
    let Some(r)=r else{return original;};
    let height=row*f32::from(r.lines);
    if let Some(hit)=c.data(|d|d.get_temp::<Cached>(id("layout"))).filter(|m|
        m.request==r && m.height==height && Arc::ptr_eq(&m.original,&original)){
        return hit.transformed;
    }
    let Some((galley,y))=transformed(&original,r.line,height)else{return original;};
    let galley=Arc::new(galley);
    c.data_mut(|d|d.insert_temp(id("layout"),Cached{request:r,original,transformed:Arc::clone(&galley),y,height}));
    galley
}
pub(crate) fn publish(ui:&egui::Ui,r:Option<Request>,actual:&Arc<egui::Galley>,origin:egui::Pos2,pane:egui::Rect,clip:egui::Rect){
    let Some(r)=r else{return;};
    let Some(cache)=ui.ctx().data(|d|d.get_temp::<Cached>(id("layout"))).filter(|m|m.request==r&&Arc::ptr_eq(&m.transformed,actual))else{return;};
    let top=origin.y+cache.y;
    let rect=egui::Rect::from_min_max(egui::pos2(pane.left(),top),egui::pos2(pane.right(),top+cache.height));
    if ui.ctx().data_mut(|d|{let k=id("reveal");let got=d.get_temp::<Request>(k);d.remove::<Request>(k);got})==Some(r){ui.scroll_to_rect(rect,Some(egui::Align::Center));}
    let clip=rect.intersect(clip).intersect(pane);if !clip.is_positive(){return;}
    let band=Band{request:r,rect,clip,layer:ui.layer_id(),pass:ui.ctx().cumulative_pass_nr()};
    ui.ctx().data_mut(|d|d.insert_temp(id("painted"),band));
}
pub(crate) fn current(c:&egui::Context,r:Request)->Option<Band>{
    c.data(|d|d.get_temp::<Band>(id("painted"))).filter(|b|b.request==r&&b.pass==c.cumulative_pass_nr())
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn wraps_utf8_and_glyph_mesh_after_inserted_gap_without_any_synthetic_text_or_cursors(){
        let c=egui::Context::default();
        let _=c.run(egui::RawInput::default(),|c|{
            let source="😀 repeated repeated repeated\nnext row\n";
            let original=c.fonts(|f|f.layout(source.into(),egui::FontId::monospace(14.),egui::Color32::WHITE,80.));
            let r=Request{widget:egui::Id::new("a"),instance:7,epoch:1,line:0,lines:3};
            let shaped=reserve(c,Some(r),19.,original.clone());let again=reserve(c,Some(r),19.,original.clone());
            assert!(Arc::ptr_eq(&again,&shaped));assert_ne!(original.size().y,shaped.size().y);
            assert_eq!(shaped.size().y,original.size().y+57.);assert_eq!(shaped.text(),source);
            assert_eq!(shaped.rows.len(),original.rows.len());assert!(original.rows.len()>3);
            let split=original.rows.iter().position(|r|r.ends_with_newline).unwrap();assert!(split>0);
            for (i,(old,new)) in original.rows.iter().zip(&shaped.rows).enumerate(){
                let dy=if i>split{57.}else{0.};
                assert_eq!(new.rect.min.y,old.rect.min.y+dy);
                for (a,b) in old.visuals.mesh.vertices.iter().zip(&new.visuals.mesh.vertices){assert_eq!(a.pos+egui::vec2(0.,dy),b.pos);}
            }
            let head=source.chars().take_while(|ch|*ch!='\n').count()+1;
            let cursor=egui::text::CCursor::new(head);let before=original.pos_from_cursor(&original.from_ccursor(cursor));
            let after=shaped.pos_from_cursor(&shaped.from_ccursor(cursor));assert_eq!(after,before.translate(egui::vec2(0.,57.)));
            assert_eq!(shaped.cursor_from_pos(after.left_center().to_vec2()).ccursor.index,head);
            assert!(transformed(&original,99,57.).is_none());
            assert_eq!(transformed(&original,2,57.).unwrap().0.size().y,original.size().y+57.);
        });
    }
}
