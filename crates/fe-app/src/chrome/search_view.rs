//! Native presentation of pinned Code-OSS Search view geometry. Reference:
//! search/browser/media/searchview.css, base/browser/ui/findinput/findInput.css,
//! toggle/toggle.css, modernUI/browser/media/{padding,fontRamp}.css.
//! Pinned source: 37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d (MIT; see docs/parity).
use super::*;
use std::{collections::BTreeSet,ops::Range,time::{Duration,Instant}};
mod actions;
mod find_folder;
mod navigation;
mod replace_review;
mod typing;

const ROW: f32 = crate::explorer_keys::ROW_HEIGHT; // both workbench lists use 22px rows
const INPUT: f32 = 26.0;
const TOGGLE: f32 = 20.0;
const STEP: f32 = 22.0;

#[derive(Default)]
pub(in crate) struct SearchView {
    pub(in crate) query: String,
    pub(in crate) hits: Hits,
    pub(in crate) message: String,
    pub(in crate) pending: Option<u64>,
    pub(in crate) resume: bool,
    pub(in crate) collapsed: BTreeSet<usize>,
    pub(in crate) selection: Option<usize>,
    groups: Vec<Range<usize>>,
    rows: Vec<navigation::Row>,
    cursor: Option<navigation::Row>,
    since: Option<(u64,Instant)>,
    typing: typing::Typing,
    folder: Option<find_folder::Selected>,
    #[cfg(test)]
    pub(super) painted_rows: usize,
    replace:replace_review::ReplaceUi,
    details: bool,
}
impl SearchView {
    pub(in crate) fn started(&mut self,id:u64) {
        self.started_at(id,Instant::now());
    }
    pub(super) fn started_at(&mut self,id:u64,now:Instant) {
        self.pending=Some(id);
        self.since=Some((id,now));
    }
    // Upstream searchView.ts enters SlowSearch after 2000ms. The timer may
    // not grant Stop to a different request (including a Quick Open worker).
    pub(super) fn slow_at(&self,now:Instant)->bool {
        self.since.is_some_and(|(id,t)|self.pending==Some(id) && now.saturating_duration_since(t)>=Duration::from_secs(2))
    }
    fn rebuild_rows(&mut self) {
        navigation::rebuild(&self.groups,&self.collapsed,&mut self.rows);
    }

    pub(in crate) fn clear_results(&mut self) {
        self.hits.clear();
        self.groups.clear();
        self.rows.clear();
        self.since=None;
        self.cancel_typing();
        self.collapsed.clear();
        self.cursor=None;
        self.selection=None;
        self.message.clear();
        self.replace.invalidate();
    }
    pub(in crate) fn publish(&mut self,hits:Hits) {
        self.clear_results();
        for (i,hit) in hits.iter().enumerate() {
            if let Some(group)=self.groups.last_mut() {
                let head=&hits[group.start];
                if head.path==hit.path && Arc::ptr_eq(&head.scope,&hit.scope) {group.end=i+1;continue;}
            }
            self.groups.push(i..i+1);
        }
        self.hits=hits;
        self.rebuild_rows();
    }
    pub(in crate) fn reset(&mut self,paths:&mut fe_workspace::SearchPathFilters) {
        // A generated label must not turn into a free-standing glob in a
        // different workspace after the original descriptor is discarded.
        if self.folder.is_some(){paths.include.clear();}
        let mut replace=std::mem::take(&mut self.replace);
        replace.reset();
        *self=Self::default();
        self.replace=replace; // one worker permit survives context invalidation
    }
}

#[allow(clippy::too_many_arguments)]
fn input(ui: &mut egui::Ui, rect: Rect, edit: Rect, id: &'static str, value: &mut String,
         hint: &str, limit: usize, palette: theme_ui::PaintPalette) -> Response {
    let field = egui::Id::new(id);
    let focus = ui.memory(|m| m.has_focus(field));
    ui.painter().rect(rect, 3., palette.control, Stroke::new(1., if focus { palette.focus } else { palette.control_edge }));
    ui.put(edit, egui::TextEdit::singleline(value).id(field).font(FontId::proportional(13.))
        .hint_text(hint).char_limit(limit).desired_width(edit.width()).margin(vec2(0., 0.)).frame(false))
}

fn clipped_text(ui: &egui::Ui, rect: Rect, s: impl Into<String>, font: f32, color: C) {
    ui.painter().with_clip_rect(ui.clip_rect().intersect(rect)).text(
        pos2(rect.left(), rect.center().y), Align2::LEFT_CENTER, s.into(), FontId::proportional(font), color);
}

impl App {
    pub(in crate) fn draw_search_sidebar(&mut self, ui: &mut egui::Ui) {
        let p = self.theme.palette();
        ui.add_space(6.);
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), INPUT), Sense::hover());
        let rect = Rect::from_min_max(row.min + vec2(20., 0.), row.max - vec2(12., 0.));
        let disclosure=boxat(row.left()+2.,row.center().y-9.,16.,18.);
        let expanded=self.search_view.replace.expanded;
        let show=chip(ui,disclosure,"fe.search.replace.toggle",if expanded {"chevron-down"} else {"chevron-right"},
            "Toggle Replace",false,true,16.);
        show.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,true,"Toggle Replace"));
        if show.clicked() {
            self.search_view.replace.expanded = !expanded;
            if expanded {self.search_view.replace.invalidate();}
        }
        let toggle_x = rect.right() - 2. - 3. * STEP;
        let edit = Rect::from_min_max(rect.min + vec2(6., 2.), pos2((toggle_x - 2.).max(rect.left()+8.), rect.bottom()-2.));
        let entered=if ui.input(|i|i.key_pressed(Key::Enter)) {ui.memory(|m|m.focused())} else {None};
        let r = input(ui, rect, edit, "fe.search.pattern", &mut self.search_view.query, "Search", 4096, p);
        if self.focus && self.palette.is_none() && !self.find.is_open() {
            r.request_focus();
            self.focus = false;
        }
        let typed_pattern = r.changed();
        let mut typed = typed_pattern;
        let mut immediate = entered==Some(egui::Id::new("fe.search.pattern"));
        for (j, (name, title, val)) in [
            ("case-sensitive", "Match Case", &mut self.search_options.match_case),
            ("whole-word", "Match Whole Word", &mut self.search_options.whole_word),
            ("regex", "Use Regular Expression", &mut self.search_options.regex),
        ].into_iter().enumerate() {
            let b = boxat(toggle_x + j as f32 * STEP + 2., rect.top()+3., TOGGLE, TOGGLE);
            if chip(ui, b, ("search-option", name), name, title, *val, true, 16.).clicked() {
                *val = !*val;
                immediate = true;
            }
        }

        if self.search_view.replace.expanded {
            ui.add_space(4.);
            let (line,_)=ui.allocate_exact_size(vec2(ui.available_width(),INPUT),Sense::hover());
            let b=Rect::from_min_max(line.min+vec2(20.,0.),line.max-vec2(12.,0.));
            let toggle=boxat(b.right()-24.,b.center().y-10.,20.,20.);
            let edit=Rect::from_min_max(b.min+vec2(6.,2.),pos2((toggle.left()-2.).max(b.left()+7.),b.bottom()-2.));
            let rr=input(ui,b,edit,"fe.search.replace.text",&mut self.search_view.replace.text,
                "Replace",fe_workspace::replace_preview::MAX_REPLACEMENT,p);
            let pc=chip(ui,toggle,"fe.search.preserve","preserve-case","Preserve Case",self.search_view.replace.preserve,true,16.);
            pc.widget_info(||egui::WidgetInfo::selected(egui::WidgetType::Checkbox,true,self.search_view.replace.preserve,"Preserve Case"));
            if pc.clicked(){self.search_view.replace.preserve = !self.search_view.replace.preserve;}
            if pc.clicked() || rr.changed(){self.search_view.replace.invalidate();}
        }
        let (more, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.), Sense::hover());
        let more_rect = boxat(more.right()-35., more.top(), 25., 16.);
        let active = self.search_view.details || !self.search_paths.include.is_empty() || !self.search_paths.exclude.is_empty();
        if chip(ui, more_rect, "fe.search.details", "ellipsis", "Toggle Search Details",
            active, true, 16.).clicked() { self.search_view.details = !self.search_view.details; }
        if self.search_view.details {
            for (id, label, hint, value) in [
                ("fe.search.include", "files to include", "e.g. *.ts, src/**/include", &mut self.search_paths.include),
                ("fe.search.exclude", "files to exclude", "e.g. *.ts, src/**/exclude", &mut self.search_paths.exclude),
            ] {
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 19.), Sense::hover());
                text(ui, pos2(line.left()+20., line.center().y+2.), label, 11., p.sidebar_fg);
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.), Sense::hover());
                let b = Rect::from_min_max(line.min+vec2(20.,0.), line.max-vec2(12.,0.));
                let field=input(ui,b,b.shrink2(vec2(6.,2.)),id,value,hint,fe_workspace::MAX_FILTER_BYTES,p);
                typed |= field.changed();
                immediate |= entered==Some(egui::Id::new(id));
            }
            ui.add_space(4.);
        }
        self.drop_edited_search_folder();
        if immediate { self.run_search(false); }
        else if typed { self.schedule_typed_search(ui.ctx(),typed_pattern && self.search_options.regex); }
        if !self.search_view.message.is_empty() {
            let (msg, r) = ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::hover());
            let label = Rect::from_min_max(msg.min+vec2(22.,0.), msg.max-vec2(12.,0.));
            clipped_text(ui, label, &self.search_view.message, 13., p.dim);
            r.on_hover_text(&self.search_view.message);
        }
        self.show_replace_review(ui);
        self.search_results(ui, p);
    }

    fn search_results(&mut self, ui: &mut egui::Ui, p: theme_ui::PaintPalette) {
        use navigation::{Row as NR,Key as NK};
        #[cfg(test)] {self.search_view.painted_rows=0;}
        if self.search_view.rows.is_empty() { self.search_view.cursor=None; return; }
        let tree_id=egui::Id::new("fe.search.results.tree");
        let area=ui.available_rect_before_wrap().intersect(ui.clip_rect());
        let tree=ui.interact(area,tree_id,Sense::focusable_noninteractive());
        tree.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Other,true,"Search Results"));
        let focused=tree.has_focus() && self.palette.is_none() && self.pending.is_none();
        let mut preview=None;
        let mut activate=None;
        let mut reveal=None;
        if focused {
            ui.memory_mut(|m|m.set_focus_lock_filter(tree_id, egui::EventFilter{
                horizontal_arrows:true,vertical_arrows:true,..Default::default()}));
            if self.search_view.cursor.is_none() {self.search_view.cursor=Some(NR::File(0));}
            for (k,nav) in [(Key::ArrowUp,NK::Up),(Key::ArrowDown,NK::Down),(Key::Home,NK::Home),
                (Key::End,NK::End),(Key::ArrowLeft,NK::Left),(Key::ArrowRight,NK::Right),(Key::Enter,NK::Activate)] {
                if ui.input_mut(|i|i.consume_key(egui::Modifiers::NONE,k)) {
                    let view=&mut self.search_view;
                    let count=view.collapsed.len();
                    activate=navigation::move_cached(&view.rows,&view.groups,&mut view.collapsed,&mut view.cursor,nav);
                    if count!=view.collapsed.len(){view.rebuild_rows();}
                    reveal=self.search_view.cursor;
                    break;
                }
            }
        }
        let row_sense=Sense{click:true,drag:false,focusable:false};
        const SCROLL:&str="fe.search.results";
        let mut scroll=egui::ScrollArea::vertical().id_salt(SCROLL);
        if let Some(index)=reveal.and_then(|r|self.search_view.rows.iter().position(|v|*v==r)) {
            let current=egui::containers::scroll_area::State::load(ui.ctx(),ui.make_persistent_id(egui::Id::new(SCROLL)))
                .map_or(0.,|s|s.offset.y);
            let height=ui.available_height().min(ui.clip_rect().height()).max(1.);
            if let Some(offset)=crate::explorer_keys::nearest_offset(index,self.search_view.rows.len(),ui.spacing().item_spacing.y,height,current) {
                scroll=scroll.vertical_scroll_offset(offset);
            }
        }
        let mut toggle=None;
        scroll.show_rows(ui,ROW,self.search_view.rows.len(),|ui,range|{
            #[cfg(test)] {self.search_view.painted_rows=range.len();}
            for logical in range {
                match self.search_view.rows[logical] {
                    NR::File(start)=>{
                        let group=&self.search_view.groups[self.search_view.groups.binary_search_by_key(&start,|g|g.start).expect("published file group")];
                        let hit=&self.search_view.hits[start];
                        let collapsed=self.search_view.collapsed.contains(&start);
                        let (bounds,r)=ui.allocate_exact_size(vec2(ui.available_width(),ROW),row_sense);
                        let row=bounds.shrink2(vec2(4.,0.));
                        let current=self.search_view.cursor==Some(NR::File(start));
                        let sg=focused && current;
                        let (_,fg)=selected_row(p,ui,row,sg,sg,r.hovered());
                        let y=row.center().y;
                        icon(ui,pos2(row.left()+10.,y),if collapsed {"chevron-right"} else {"chevron-down"},16.,p.dim);
                        let name=hit.path.file_name().unwrap_or_default().to_string_lossy();
                        seti::paint(ui,pos2(row.left()+29.,y),&name,p);
                        let count=group.len().to_string();
                        let badge_w=(count.len() as f32*7.+10.).max(16.);
                        let badge=boxat(row.right()-12.-badge_w,y-8.,badge_w,16.);
                        let offer=self.search_view.replace.expanded && (ui.rect_contains_pointer(row) || sg);
                        let preview_click=if offer {
                            let b=Rect::from_center_size(badge.center(),vec2(20.,20.));
                            let enabled=self.palette.is_none() && !self.search_view.replace.working();
                            let title="Preview replacements in this file";
                            let a=chip(ui,b,("fe.search.file.replace",start),"replace",title,false,enabled,16.);
                            a.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,enabled,title));
                            a.clicked()
                        } else {
                            ui.painter().rect_filled(badge,8.,p.badge_bg);
                            ui.painter().text(badge.center(),Align2::CENTER_CENTER,&count,FontId::proportional(11.),p.badge_fg);
                            false
                        };
                        if preview_click{preview=Some(start);}
                        let name_rect=Rect::from_min_max(pos2(row.left()+42.,row.top()),pos2(badge.left()-5.,row.bottom()));
                        let painter=ui.painter().with_clip_rect(ui.clip_rect().intersect(name_rect));
                        let written=painter.text(pos2(name_rect.left(),y),Align2::LEFT_CENTER,&name,FontId::proportional(13.),fg);
                        let owner=hit.origin.as_ref().and_then(|(_,i)|self.multi_root.search_root_label(*i));
                        let parent=hit.path.parent().unwrap_or(Path::new("")).to_string_lossy();
                        let path=match owner {
                            Some(owner) if !parent.is_empty()=>format!("{owner} / {parent}"),
                            Some(owner)=>owner.into(),None=>parent.into_owned(),
                        };
                        painter.text(pos2(written.right()+6.,y),Align2::LEFT_CENTER,path,FontId::proportional(12.),p.dim);
                        r.widget_info(||egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel,true,sg,
                            format!("{name}, {count} matches, {}",if collapsed {"collapsed"} else {"expanded"})));
                        // Establish keyboard ownership on pointer-down (as a DOM tree
                        // does), then preserve its arrow-key filter on release. A fresh
                        // request_focus on every click would reset egui's stored filter.
                        if r.is_pointer_button_down_on() && !ui.memory(|m|m.has_focus(tree_id)) {
                            tree.request_focus();
                            ui.ctx().request_repaint();
                        }
                        if r.on_hover_text(hit.scope.root().join(&hit.path).display().to_string()).clicked() && !preview_click {
                            if !ui.memory(|m|m.has_focus(tree_id)) {tree.request_focus();}
                            ui.ctx().request_repaint();
                            self.search_view.cursor=Some(NR::File(start));
                            toggle=Some(start);
                        }
                    }
                    NR::Match(index)=>{
                        let item=&self.search_view.hits[index];
                        let (bounds,r)=ui.allocate_exact_size(vec2(ui.available_width(),ROW),row_sense);
                        let row=bounds.shrink2(vec2(4.,0.));
                        let current=self.search_view.cursor==Some(NR::Match(index));
                        let selected=if focused {current} else {self.search_view.selection==Some(index)};
                        let (bg,fg)=selected_row(p,ui,row,selected,focused&&current,r.hovered());
                        let fmt=|background|egui::TextFormat{font_id:FontId::proportional(13.),color:fg,background,..Default::default()};
                        let mut job=egui::text::LayoutJob::default();
                        job.wrap.max_width=f32::INFINITY;
                        let range=&item.highlight;
                        job.append(&item.preview[..range.start],0.,fmt(C::TRANSPARENT));
                        job.append(&item.preview[range.clone()],0.,fmt(p.search_match_over(bg)));
                        job.append(&item.preview[range.end..],0.,fmt(C::TRANSPARENT));
                        let g=ui.fonts(|fonts|fonts.layout_job(job));
                        let pos=pos2(row.left()+38.,row.center().y-g.size().y*0.5);
                        ui.painter().with_clip_rect(ui.clip_rect().intersect(row)).galley(pos,g,fg);
                        if let Some((l,col,_))=item.position {
                            r.widget_info(||egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel,true,selected,
                                format!("Line {l}, column {col}: {}",item.preview)));
                            if r.on_hover_text(format!("{}:{l}:{col}",item.path.display())).clicked() {
                                self.search_view.cursor=Some(NR::Match(index));
                                activate=Some(index);
                            }
                        }
                    }
                }
            }
        });
        if let Some(start)=toggle {
            if !self.search_view.collapsed.remove(&start){self.search_view.collapsed.insert(start);}
            self.search_view.rebuild_rows();
        }
        if let Some(index)=preview {self.preview_replace_file(index);}
        if let Some(index)=activate {
            self.search_view.selection=Some(index);
            self.jump(self.search_view.hits[index].clone());
        }
    }
}

fn selected_row(p:theme_ui::PaintPalette,ui:&egui::Ui,row:Rect,selected:bool,focused:bool,hovered:bool)->(C,C) {
    let bg=if selected {p.list_row_over(p.sidebar,focused)} else if hovered {p.hover_over(p.sidebar)} else {p.sidebar};
    let fg=if selected {if focused {p.list_active_fg} else {p.list_inactive_fg}} else {p.sidebar_fg};
    if selected || hovered {ui.painter().rect_filled(row,3.,bg);}
    if focused {ui.painter().rect_stroke(row,3.,Stroke::new(1.,p.focus_over(bg)));}
    (bg,fg)
}
