//! Explorer geometry: Code-OSS paneview.css, views.css, explorerviewlet.css,
//! modernUI padding/paneHeaders/fontRamp and 28px modernUI.contribution.
//! vs-seti has no folder icons; file icons and folder twisties line up.
use super::*;

#[allow(clippy::too_many_arguments)]
pub(in crate) fn paint_entry(ui:&egui::Ui, bounds:Rect, name:&str, depth:usize, folder:Option<bool>,
                             selection:TreeSelection, hovered:bool, p:theme_ui::PaintPalette) {
    let row=bounds.shrink2(vec2(4.,0.));
    let fill=match selection {
        TreeSelection::Focused=>p.list_row_over(p.sidebar,true),
        TreeSelection::Active=>p.list_row_over(p.sidebar,false),
        TreeSelection::None if hovered=>p.hover_over(p.sidebar),
        TreeSelection::None=>p.sidebar,
    };
    if hovered || selection!=TreeSelection::None {ui.painter().rect_filled(row,3.,fill);}
    if selection==TreeSelection::Focused {ui.painter().rect_stroke(row,3.,Stroke::new(1.,p.focus_over(fill)));}
    let start=row.left()+10.;
    if depth>0 && ui.rect_contains_pointer(ui.clip_rect()) {
        for i in 0..depth {
            let x=start + i as f32 * 8.;
            if x>row.right() { break; }
            ui.painter().vline(x, row.y_range(), Stroke::new(1.,p.tree_guide));
        }
    }
    let x=start+depth as f32*8.;
    let y=row.center().y;
    if let Some(open)=folder {
        icon(ui,pos2(x,y),if open {"chevron-down"} else {"chevron-right"},16.,p.dim);
    } else {
        seti::paint(ui,pos2(x,y),name,p);
    }
    ui.painter().with_clip_rect(row.intersect(ui.clip_rect())).text(pos2(x+13.,y),
        Align2::LEFT_CENTER,name,FontId::proportional(13.),match selection {TreeSelection::Focused=>p.list_active_fg,TreeSelection::Active=>p.list_inactive_fg,TreeSelection::None=>p.sidebar_fg});
}

impl App {
    pub(super) fn explorer_header(&mut self, ui:&mut egui::Ui, p:theme_ui::PaintPalette) {
        let (rr,_) = ui.allocate_exact_size(vec2(ui.available_width(),28.),Sense::hover());
        let inset=rr.shrink2(vec2(4.,0.));
        let remaining=ui.available_height().max(0.);
        let outline=if self.outline_open {(remaining*0.3).clamp(60.,280.).min((remaining-28.).max(0.))} else {0.};
        let pane = Rect::from_min_max(rr.min,pos2(rr.right(),(ui.max_rect().bottom()-28.-outline-6.).max(rr.bottom())));
        let selected = self.explorer_keys.selected_index(&self.tree_rows);
        let actions=self.root.is_some() && self.tree_open &&
            (ui.rect_contains_pointer(pane) || self.explorer_keys.focused(ui.ctx()) || ui.memory(|m|m.has_focus(ui.id().with("toggle-tree"))
                || (0usize..4).any(|j|m.has_focus(ui.make_persistent_id(("tree-actions",j))))));
        let title_end=if actions {inset.right()-100.} else {inset.right()};
        let title=Rect::from_min_max(inset.min,pos2(title_end.max(inset.left()),inset.bottom()));
        let handle=ui.interact(title,ui.id().with("toggle-tree"),Sense::click());
        handle.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,true,"Expand or collapse folders pane"));
        if handle.hovered() {ui.painter().rect_filled(inset,4.,p.hover_over(p.sidebar));}
        icon(ui,pos2(inset.left()+10.,rr.center().y),if self.tree_open {"chevron-down"} else {"chevron-right"},16.,p.dim);
        let name=if self.multi_root.is_active() {self.multi_root.workspace_name().unwrap_or("Folders")} else {
            self.root.as_ref().and_then(|w| w.root().file_name()).and_then(|n|n.to_str()).unwrap_or("No Folder Open")
        };
        ui.painter().with_clip_rect(title.intersect(ui.clip_rect())).text(pos2(inset.left()+22.,rr.center().y),
            Align2::LEFT_CENTER,name,FontId::proportional(12.),p.sidebar_fg);
        if !self.multi_root.is_active() {
            if let Some(owner)=self.root.clone(){
                handle.context_menu(|ui|if ui.button("Find in Folder...").clicked(){
                    ui.close_menu();self.find_in_explorer_folder(owner,Path::new(""));
                });
            }
        }
        if handle.clicked() {self.tree_open = !self.tree_open;}
        if !actions {return;}
        for (j,(g,tip)) in [("new-file","New File…"),("new-folder","New Folder…"),
            ("refresh","Refresh Explorer"),("collapse-all","Collapse Folders in Explorer")].into_iter().enumerate() {
            let b=boxat(inset.right()-96.+24.*j as f32,rr.center().y-10.,20.,20.);
            let action=chip(ui,b,("tree-actions",j),g,tip,false,true,16.);
            action.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,true,tip));
            if action.clicked() {
                match j {
                    0|1 => {
                        // Use the containing directory, not always the root.
                        let rel=selected.filter(|_|!self.multi_root.is_active()).and_then(|n|self.tree_rows.get(n))
                            .map(|(path,dir,_)|if *dir {path.as_path()} else {path.parent().unwrap_or(Path::new(""))})
                            .unwrap_or(Path::new("")).to_owned();
                        self.file_prompt(if j==0 {file_actions::Operation::File} else {file_actions::Operation::Folder}, &rel);
                    }
                    2=>self.refresh(),
                    _=>self.collapse_explorer_folders(),
                }
            }
        }
    }
}

pub(super) fn empty_folder(ui:&mut egui::Ui,p:theme_ui::PaintPalette)->bool {
    ui.add_space(13.);
    let bounds = ui.available_rect_before_wrap().shrink2(vec2(20.,0.));
    let mut body=ui.new_child(egui::UiBuilder::new().max_rect(bounds));
    body.add(egui::Label::new(egui::RichText::new("You have not yet opened a folder.").size(13.).color(p.sidebar_fg)).wrap());
    body.add_space(13.);
    let width=body.available_width().clamp(1.,300.);
    let (area,_) = body.allocate_exact_size(vec2(body.available_width(),28.),Sense::hover());
    let rect=Rect::from_center_size(area.center(),vec2(width,28.));
    let r=body.interact(rect,body.id().with("open-folder"),Sense::click());
    body.painter().rect(rect,3.,if r.hovered() {p.buttons.primary_hover} else {p.buttons.primary},
        Stroke::new(1.,if r.has_focus() {p.focus_over(p.sidebar)} else {p.buttons.primary_border}));
    body.painter().text(rect.center(),Align2::CENTER_CENTER,"Open Folder",FontId::proportional(13.),p.buttons.primary_fg);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button,true,"Open Folder"));
    r.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs,time::{Duration,Instant}};

    fn render(app:&mut App,c:&egui::Context,events:Vec<egui::Event>)->egui::FullOutput {
        c.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(1000.,700.))),events,..Default::default()},|c|app.draw(c))
    }
    fn pos(out:&egui::FullOutput,text:&str)->Option<Pos2> {
        out.shapes.iter().find_map(|s|match &s.shape {
            egui::Shape::Text(t) if t.galley.text()==text => {
                let pos=s.shape.visual_bounding_rect().center();
                s.clip_rect.contains(pos).then_some(pos)
            } _=>None
        })
    }

    #[test]
    fn toolbar_follows_pane_hover_and_collapse_click_keeps_top_level() {
        let tmp=tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("branch")).unwrap();
        fs::write(tmp.path().join("branch/child.txt"),"child").unwrap();
        let c=egui::Context::default();
        let mut app=App::new(&c,Some(tmp.path().into()));
        let until=Instant::now()+Duration::from_secs(5);
        let header=loop {
            let out=render(&mut app,&c,vec![]);
            if let Some(p)=pos(&out,"branch") { break p; }
            assert!(Instant::now()<until,"initial Explorer root listing: {}",app.status);
            std::thread::sleep(Duration::from_millis(2));
        };
        app.expand("branch".into());
        while !app.tree.contains_key(Path::new("branch")) {
            render(&mut app,&c,vec![]);
            assert!(Instant::now()<until);
            std::thread::sleep(Duration::from_millis(2));
        }
        let glyph=workbench_icons::glyph("collapse-all").unwrap().to_string();
        let out=render(&mut app,&c,vec![egui::Event::PointerMoved(pos2(815.,360.))]);
        assert!(pos(&out,&glyph).is_none(),"toolbar should be absent at rest");
        let out=render(&mut app,&c,vec![egui::Event::PointerMoved(header)]);
        let target=pos(&out,&glyph).expect("collapse action when Explorer pane hovered");
        let event=|pressed|egui::Event::PointerButton{pos:target,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        render(&mut app,&c,vec![egui::Event::PointerMoved(target),event(true)]);
        let out=render(&mut app,&c,vec![event(false)]);
        assert!(app.tree.contains_key(Path::new("")));
        assert!(!app.tree.contains_key(Path::new("branch")));
        assert!(pos(&out,"child.txt").is_none());
        assert!(pos(&out,"branch").is_some());
    }
}
