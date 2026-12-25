//! Application owner of exact breakpoint paint/input receipts. The same
//! single core is also compiled by non-window benchmark fixtures.
mod paint;
pub(crate) use paint::{for_document, Source};
use eframe::egui::{self, Color32};
use paint::{publish, take_click};
#[cfg(test)]
use eframe::egui::{Pos2, Rect};
#[cfg(test)]
use paint::in_lane;

impl crate::App {
    pub(crate) fn publish_breakpoint_gutter(&self,ctx:&egui::Context){
        let color=self.theme.snapshot().resolved().color("debugIcon.breakpointForeground").map(crate::theme_ui::color).unwrap_or(Color32::from_rgb(0xe5,0x14,0));
        publish(ctx,self.debug.gutter_source(),color);
    }
    pub(crate) fn apply_breakpoint_gutter_intent(&mut self,ctx:&egui::Context){
        let Some(click)=take_click(ctx)else{return;};
        let Some(tab)=self.current.and_then(|i|self.tabs.get(i)).filter(|tab|
            tab.id==click.copy&&tab.model.doc.instance_id()==click.instance&&tab.model.doc.change_epoch()==click.epoch)else{return;};
        match self.debug.toggle_local_breakpoint(Some(tab),self.root.as_ref().filter(|_|!self.multi_root.is_active()),click.line){
            Ok(true)=>self.status=format!("Local breakpoint at line {}",click.line),
            Ok(false)=>self.status=format!("Removed local breakpoint at line {}",click.line),
            Err(e)=>self.status=e,
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(target_os="macos",target_os="linux"))]
    #[test]
    fn actual_f9_and_glyph_click_toggle_local_breakpoints_in_small_and_virtual_editor(){
        fn marker(shape:&egui::Shape,color:Color32)->Option<Pos2>{
            match shape {
                egui::Shape::Circle(circle) if circle.fill==color&&circle.radius>=3.&&circle.radius<=5.5=>Some(circle.center),
                egui::Shape::Vec(shapes)=>shapes.iter().find_map(|s|marker(s,color)),
                _=>None,
            }
        }
        for large in [false,true] {
            let temp=tempfile::tempdir().unwrap();let path=temp.path().join("fixture.rs");
            let text=if large{"let value = 1;\n".repeat(6000)}else{"let first = 1;\nlet second = 2;\nlet third = 3;\n".to_owned()};
            std::fs::write(&path,text).unwrap();
            let ctx=egui::Context::default();let mut app=crate::App::new(&ctx,Some(temp.path().to_owned()));
            app.open(path.canonicalize().unwrap());
            let frame=|app:&mut crate::App,events:Vec<egui::Event>|ctx.run(egui::RawInput {
                screen_rect:Some(Rect::from_min_size(Pos2::ZERO,egui::vec2(1080.,710.))),events,..Default::default()
            },|c|app.draw(c));
            let keys=|key|[true,false].into_iter().map(|pressed|egui::Event::Key{key,physical_key:Some(key),pressed,repeat:false,modifiers:egui::Modifiers::NONE}).collect::<Vec<_>>();
            let click=|app:&mut crate::App,point:Pos2|{
                let _=frame(app,vec![egui::Event::PointerMoved(point),egui::Event::PointerButton{pos:point,button:egui::PointerButton::Primary,pressed:true,modifiers:egui::Modifiers::NONE}]);
                let _=frame(app,vec![egui::Event::PointerButton{pos:point,button:egui::PointerButton::Primary,pressed:false,modifiers:egui::Modifiers::NONE}]);
            };
            let _=frame(&mut app,vec![]);let _=frame(&mut app,vec![]);
            let tab=&app.tabs[app.current.unwrap()];assert_eq!(tab.model.is_virtualized(),large);
            let id=tab.id;let instance=tab.model.doc.instance_id();let epoch=tab.model.doc.change_epoch();
            let before=app.active_input_selection(&ctx,false);
            assert!(app.debug.draft_breakpoint_lines(id,instance,epoch).is_empty());
            let _=frame(&mut app,keys(egui::Key::F9));
            assert_eq!(app.debug.draft_breakpoint_lines(id,instance,epoch),&[1],"actual F9 must create a local draft: {}",app.status);
            let color=app.theme.snapshot().resolved().color("debugIcon.breakpointForeground").map(crate::theme_ui::color).unwrap_or(Color32::from_rgb(0xe5,0x14,0));
            let output=frame(&mut app,vec![]);
            let point=output.shapes.iter().find_map(|s|marker(&s.shape,color)).expect("actual glyph marker painted");
            click(&mut app,point);
            assert!(app.debug.draft_breakpoint_lines(id,instance,epoch).is_empty(),"glyph click must remove exact line: {}",app.status);
            let height=app.prefs.values.native_line_height(ctx.pixels_per_point());
            click(&mut app,point+egui::vec2(0.,height));
            assert_eq!(app.debug.draft_breakpoint_lines(id,instance,epoch),&[2],"neighbor glyph click must target exact line: {}",app.status);
            assert_eq!(app.active_input_selection(&ctx,false),before,"glyph clicks must not move caret or select text");
            assert!(app.focused_editor_widget().is_some_and(|widget|ctx.memory(|m|m.has_focus(widget))),"glyph toggle preserves focused editor");
            assert!(!app.tabs[app.current.unwrap()].model.doc.is_dirty());
            assert_eq!(app.tabs[app.current.unwrap()].model.doc.change_epoch(),epoch);
        }
    }

    #[test]
    fn glyph_lane_excludes_line_numbers_blank_and_other_viewport_rows(){
        let editor=Rect::from_min_size(Pos2::new(100.,20.),egui::vec2(400.,200.));
        let visible=Rect::from_min_max(Pos2::new(100.,30.),Pos2::new(500.,190.));
        assert!(in_lane(Pos2::new(109.,45.),editor,visible,20.));
        assert!(!in_lane(Pos2::new(120.,45.),editor,visible,20.));
        assert!(!in_lane(Pos2::new(109.,29.),editor,visible,20.));
        assert!(!in_lane(Pos2::new(99.,45.),editor,visible,20.));
    }
}
