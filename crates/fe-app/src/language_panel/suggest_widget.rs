//! Native translation of layout/presentation contracts in pinned Code-OSS
//! suggestWidget.ts, suggestWidgetRenderer.ts and media/suggest.css (MIT).
use super::*;
use crate::{editor_ops, theme_ui, virtual_editor::surface_caret::{self, Anchor}, workbench_icons, App};
use egui::{Align2, Color32 as C, FontId, Pos2, Rect, Vec2};

const WIDTH: f32=430.;
const MAX_ROWS: usize=12;

// LSP CompletionItemKind → Codicons and the symbolIcon color registry.
// Values are taken from the same pinned codiconsLibrary.ts as the font.
const KINDS:[(&str,char);26]=[
    ("text",'\u{ea93}'),("text",'\u{ea93}'),("method",'\u{ea8c}'),("function",'\u{ea8c}'),
    ("constructor",'\u{ea8c}'),("field",'\u{eb5f}'),("variable",'\u{ea88}'),("class",'\u{eb5b}'),
    ("interface",'\u{eb61}'),("module",'\u{ea8b}'),("property",'\u{eb65}'),("unit",'\u{ea96}'),
    ("value",'\u{ea95}'),("enumerator",'\u{ea95}'),("keyword",'\u{eb62}'),("snippet",'\u{eb66}'),
    ("color",'\u{eb5c}'),("file",'\u{eb60}'),("reference",'\u{ea94}'),("folder",'\u{ea83}'),
    ("enumeratorMember",'\u{eb5e}'),("constant",'\u{eb5d}'),("struct",'\u{ea91}'),("event",'\u{ea86}'),
    ("operator",'\u{eb64}'),("typeParameter",'\u{ea92}'),
];
#[derive(Clone,Copy)]
pub(super) struct Colors {
    theme: fe_theme::ThemeKey, background:C, border:C, foreground:C, selected:C, selected_fg:C,
    selected_icon:Option<C>, outline:Option<C>, shadow:C, hc:bool, kinds:[C;26], disabled:C,
}
impl Colors {
    fn resolve(t:&fe_theme::ThemeSnapshot,p:theme_ui::PaintPalette)->Self {
        let theme=t.resolved();
        let get=|keys:&[&str]|keys.iter().find_map(|k|theme.color(k)).map(theme_ui::color);
        let hc=matches!(theme.kind,fe_theme::Kind::HighContrastDark|fe_theme::Kind::HighContrastLight);
        let foreground=get(&["editorSuggestWidget.foreground","editor.foreground"]).unwrap_or(p.editor_fg);
        let light=p.file_icons_light;
        let symbol_default=|kind:&str|match kind {
            "class"|"enumerator"|"event"=>if light{C::from_rgb(0xD6,0x7E,0x00)}else{C::from_rgb(0xEE,0x9D,0x28)},
            "constructor"|"function"|"method"=>if light{C::from_rgb(0x65,0x2D,0x90)}else{C::from_rgb(0xB1,0x80,0xD7)},
            "enumeratorMember"|"field"|"interface"|"variable"=>if light{C::from_rgb(0x00,0x7A,0xCC)}else{C::from_rgb(0x75,0xBE,0xFF)},
            _=>p.fg,
        };
        Self{ theme:t.key(),
            background:get(&["editorSuggestWidget.background","editorWidget.background"]).unwrap_or(p.widget),
            border:get(&["editorSuggestWidget.border","editorWidget.border","contrastBorder"]).unwrap_or(p.edge),
            foreground, selected:get(&["editorSuggestWidget.selectedBackground","quickInputList.focusBackground","list.activeSelectionBackground"]).unwrap_or(p.list_selection),
            selected_fg:get(&["editorSuggestWidget.selectedForeground","quickInputList.focusForeground","list.activeSelectionForeground"]).unwrap_or(foreground),
            selected_icon:get(&["editorSuggestWidget.selectedIconForeground","quickInputList.focusIconForeground"]),
            outline:get(&["editorSuggestWidget.focusOutline","activeContrastBorder"]),
            shadow:get(&["widget.shadow"]).unwrap_or(C::from_black_alpha(85)),hc,disabled:p.disabled,
            kinds:std::array::from_fn(|i|{
                let key=format!("symbolIcon.{}Foreground",KINDS[i].0);
                get(&[&key]).unwrap_or_else(||symbol_default(KINDS[i].0))
            })
        }
    }
}
fn place(caret:Rect,bounds:Rect,row:f32,count:usize,border:f32)->Option<Rect>{
    if !bounds.is_positive() || !bounds.is_finite() || !caret.is_finite() || row<1. {return None;}
    let width=WIDTH.min(bounds.width());
    let desired=(count.clamp(1,MAX_ROWS) as f32)*row+2.*border;
    let below=(bounds.bottom()-caret.bottom()).max(0.);
    let above=(caret.top()-bounds.top()).max(0.);
    let down=below>=desired || below>=above;
    let h=desired.min(if down {below}else{above});
    if width<20. || h<row+2.*border {return None;}
    let x=caret.left().clamp(bounds.left(),(bounds.right()-width).max(bounds.left()));
    let y=if down{caret.bottom()}else{caret.top()-h};
    Some(Rect::from_min_size(Pos2::new(x,y),Vec2::new(width,h)))
}

impl App {
    /// Called before editor input: ordinary typing dismisses Suggest and
    /// goes back to the *same* widget without transmitting the changed text.
    pub(crate) fn route_language_overlay_typing(&mut self,c:&egui::Context){
        self.route_peek_input(c);
        self.route_format_input(c);
        self.route_fix_input(c);
        self.route_rename_input(c);
        self.route_marker_input(c);
        self.route_signature_input(c);
        self.route_hover_input(c);
        if !self.language.inline_suggest {return;}
        if self.prefs.settings_open() || self.palette.is_some() || self.theme.is_open() || self.snippets.is_open() || self.pending.is_some() || self.fs_prompt.is_some() {
            self.language.drop_inline(c);return;
        }
        if !self.language.suggest_keys.owns(c){return;}
        let editor_input=c.input(|i| i.events.iter().any(|e| match e {
            egui::Event::Text(s)=>!s.is_empty(),egui::Event::Paste(_)|egui::Event::Ime(_)=>true,
            egui::Event::Key{key:egui::Key::Backspace|egui::Key::Delete|egui::Key::ArrowLeft|egui::Key::ArrowRight,pressed:true,..}=>true,
            _=>false,
        }));
        if editor_input {
            self.language.drop_inline(c);
            if let Some(id)=self.focused_editor_widget(){ c.memory_mut(|m|m.request_focus(id)); self.focus_editor=true; }
        }
    }
    pub(crate) fn show_language_overlay(&mut self,c:&egui::Context){
        if self.language.peek.is_some(){self.show_peek(c);}
        if self.language.marker.is_some(){self.show_marker_zone(c);}
        if self.language.rename.is_some(){self.show_editor_rename(c);}
        if self.language.fix.is_some(){self.show_quick_fix(c);}
        if self.language.format.is_some(){self.show_format(c);}
        if self.language.signature.is_some(){self.show_signature_overlay(c);}
        if self.language.inline_hover.is_some(){self.show_hover_overlay(c);}
        if !self.language.inline_suggest{return;}
        // The main keyboard dispatcher itself is suspended by modal settings;
        // repeating this guard here prevents even an old widget from painting.
        if self.prefs.settings_open() || self.palette.is_some() || self.theme.is_open() || self.snippets.is_open() || self.pending.is_some() || self.fs_prompt.is_some() {
            self.language.drop_inline(c);return;
        }
        let Some((index,widget))=self.checked_focused_copy().ok().flatten().zip(self.focused_editor_widget()) else{
            self.language.drop_inline(c);return;
        };
        let head=self.active_input_selection(c,false).1;
        let tab=&self.tabs[index];
        let Some(origin)=editor_ops::language_input_at(tab,head) else{self.language.drop_inline(c);return;};
        let Some(anchor)=surface_caret::current(c,widget,&tab.model.doc,head) else{
            self.language.drop_inline(c);return;
        };
        let action=self.language.draw_inline(c,anchor,origin,self.theme.snapshot(),self.theme.palette());
        if let Some(action)=action{self.apply_language(c,action);}
    }
}
impl LanguagePanel {
    fn drop_inline(&mut self,c:&egui::Context){
        self.inline_suggest=false;
        self.suggest_keys.clear(c);
        self.query_reply=None;
        if let (Some(id),Some(server))=(self.pending_query.take(),self.session.as_mut()){let _=server.cancel_request(id);}
    }
    fn draw_inline(&mut self,c:&egui::Context,anchor:Anchor,current:(&Path,&Document,usize),theme:&fe_theme::ThemeSnapshot,p:theme_ui::PaintPalette)->Option<PanelAction>{
        let (path,doc,caret)=current;
        if !self.shared.as_ref().is_some_and(|s|s.matches(Some((path,doc)))) {
            self.drop_inline(c);return None;
        }
        let server=self.session.as_ref()?;
        let list=match self.query_reply.as_ref(){
            Some((o,QueryReply::Completion(list))) if query_origin_current(self.shared.as_ref(),server,o,Some(current))=>Some((o,list)),
            None if self.pending_query.is_some()=>None,
            _=>{self.drop_inline(c);return None;}
        };
        if self.suggest_theme.is_none_or(|t|t.theme!=theme.key()){self.suggest_theme=Some(Colors::resolve(theme,p));}
        let colors=self.suggest_theme?;
        let border=if colors.hc {2.}else{1.};
        let row=anchor.row.clamp(8.,1000.);
        let count=list.map_or(1,|(_,l)|l.items.len());
        let bounds=anchor.bounds.intersect(c.screen_rect());
        let Some(pos)=place(anchor.caret,bounds,row,count,border) else{self.drop_inline(c);return None;};
        let mut action=None;
        // A pointer press outside closes the widget without taking focus
        // away from whichever editor/control the user just clicked.
        if c.input(|i|i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p|!pos.contains(p))){
            self.drop_inline(c);return None;
        }
        let pointer_here=c.input(|i|i.pointer.interact_pos().is_some_and(|p|pos.contains(p))
            && (i.pointer.any_down() || i.pointer.any_released()));
        if !self.suggest_keys.owns(c) && !pointer_here {self.drop_inline(c);return None;}
        let inner=pos.shrink(border);
        let area=egui::Area::new(egui::Id::new("fe-editor-suggest-widget"))
            .order(egui::Order::Foreground).fixed_pos(pos.min).movable(false).constrain(false)
            .fade_in(false).default_size(pos.size());
        area.show(c,|ui|{
            ui.set_min_size(pos.size());ui.set_max_size(pos.size());
            let rect=Rect::from_min_size(ui.min_rect().min,pos.size());
            if !colors.hc{
                ui.painter().add(egui::epaint::Shadow{offset:Vec2::new(0.,2.),blur:8.,spread:0.,color:colors.shadow}.as_shape(rect,8.));
            }
            ui.painter().rect(rect,8.,colors.background,egui::Stroke::new(border,colors.border));
            // A new egui Area performs a disabled, invisible sizing pass.
            // Registering its focusable child there surrenders the focus
            // explicitly acquired on Ctrl+Space; the measured pass is not
            // an opportunity to consume keys or accept an invisible row.
            if ui.is_sizing_pass() { return; }
            self.suggest_keys.register_at(ui,rect);
            let mut content=ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
            content.set_clip_rect(inner);content.spacing_mut().item_spacing=Vec2::ZERO;
            if let Some((origin,list))=list {
                let keys=self.suggest_keys.choose(&content,&list.items);
                // Acceptance must not depend on which virtualized rows happen
                // to paint: the list can be wheel-scrolled away from its selection.
                let accepted=|i:usize| -> Option<PanelAction> {
                    let edit=list.items.get(i)?.edit.as_ref()?;
                    let (range,text)=server.completion_edit(origin,edit,doc).ok()?;
                    Some(PanelAction{path:path.into(),instance:doc.instance_id(),epoch:doc.change_epoch(),caret,
                        kind:PanelActionKind::Edit{range,text:text.into()}})
                };
                if let Some(index)=keys.accepted{action=accepted(index);}
                let mut scroll=egui::ScrollArea::vertical().id_salt("suggest-items").auto_shrink([false,false]).max_height(inner.height());
                if keys.moved {
                    if let Some(i)=keys.selected {
                        let fit=(inner.height()/row).floor().max(1.) as usize;
                        scroll=scroll.vertical_scroll_offset(i.saturating_sub(fit-1) as f32*row);
                    }
                }
                if list.items.is_empty(){message(&content,inner,"No suggestions.",colors.foreground,anchor.font);}
                else{scroll.show_rows(&mut content,row,list.items.len(),|ui,rows|{
                    for i in rows {
                        let item=&list.items[i]; let selected=keys.selected==Some(i);
                        let (r,response)=ui.allocate_exact_size(Vec2::new(inner.width(),row),egui::Sense::click());
                        if selected {ui.painter().rect_filled(r,0.,colors.selected);}
                        if selected {if let Some(stroke)=colors.outline{ui.painter().rect_stroke(r,0.,egui::Stroke::new(1.,stroke));}}
                        let kind=item.kind.unwrap_or(0).min(25) as usize;
                        let fg=if item.edit.is_none(){colors.disabled}else if selected{colors.selected_fg}else{colors.foreground};
                        let icon=if selected{colors.selected_icon.unwrap_or(colors.kinds[kind])}else{colors.kinds[kind]};
                        ui.painter().text(Pos2::new(r.left()+row*0.5+2.,r.center().y),Align2::CENTER_CENTER,KINDS[kind].1,
                            FontId::new(16.,workbench_icons::family()),icon);
                        let detail=item.detail.as_deref().unwrap_or("");
                        let max_right=r.width()*0.38;
                        let detail_w=if detail.is_empty(){0.}else{ui.fonts(|f|f.layout_no_wrap(detail.to_owned(),FontId::monospace(anchor.font*0.85),fg).size().x.min(max_right))+6.};
                        let clip=Rect::from_min_max(Pos2::new(r.left()+row+4.,r.top()),Pos2::new((r.right()-detail_w-4.).max(r.left()+row+4.),r.bottom())).intersect(inner);
                        ui.painter().with_clip_rect(clip).text(clip.left_center(),Align2::LEFT_CENTER,&item.label,FontId::monospace(anchor.font),fg);
                        if !detail.is_empty() {
                            let box_=Rect::from_min_max(Pos2::new(r.right()-detail_w,r.top()),r.max).intersect(inner);
                            ui.painter().with_clip_rect(box_).text(r.right_center()-Vec2::new(4.,0.),Align2::RIGHT_CENTER,detail,FontId::monospace(anchor.font*0.85),fg.gamma_multiply(0.75));
                        }
                        let click=response.clicked();
                        if let Some(reason)=item.blocked{response.on_hover_text(reason.to_string());}
                        if click && action.is_none() {action=accepted(i);}
                    }
                });}
            }else{message(&content,inner,"Loading…",colors.foreground,anchor.font);}
        });
        if action.is_some(){self.drop_inline(c);}
        action
    }
}
fn message(ui:&egui::Ui,rect:Rect,text:&str,color:C,font:f32){
    ui.painter().text(rect.left_center()+Vec2::new(5.,0.),Align2::LEFT_CENTER,text,FontId::monospace(font),color);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imported_theme_overrides_suggest_symbol_and_hover_argument_colors(){
        let mut raw=fe_theme::Builtin::Dark2026.load().unwrap();
        let color=fe_theme::Color::from_hex("#123456").unwrap();
        for key in ["editorSuggestWidget.background","symbolIcon.functionForeground","editorHoverWidget.highlightForeground"]{
            raw.colors.insert(key.to_owned(),color);
        }
        let p=theme_ui::PaintPalette::from_theme(&raw);let snapshot=fe_theme::ThemeSnapshot::imported(raw);
        let suggest=Colors::resolve(&snapshot,p);let hover=super::super::hover_widget::Colors::resolve(&snapshot,p);
        let expected=C::from_rgb(0x12,0x34,0x56);
        assert_eq!(suggest.theme,snapshot.key());assert_eq!(suggest.background,expected);
        assert_eq!(suggest.kinds[3],expected);assert_eq!(hover.highlight,expected);
    }
    #[test]
    fn source_width_twelve_rows_and_nearest_available_side(){
        let b=Rect::from_min_size(Pos2::ZERO,Vec2::new(600.,500.));
        let caret=Rect::from_min_size(Pos2::new(560.,20.),Vec2::new(1.,18.));
        let p=place(caret,b,18.,100,1.).unwrap();
        assert_eq!(p.width(),430.);assert_eq!(p.height(),12.*18.+2.);
        assert_eq!(p.top(),caret.bottom());assert_eq!(p.right(),600.);
        let last=caret.translate(Vec2::new(0.,450.));
        let p=place(last,b,18.,2,1.).unwrap();assert_eq!(p.bottom(),last.top());
        assert!(place(caret,Rect::from_min_size(Pos2::ZERO,Vec2::new(8.,8.)),18.,1,1.).is_none());
    }
}
