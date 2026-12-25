//! Source Control composition and the explicit local-commit review dialog.
use super::*;
use crate::{chrome::paint_palette,theme_ui::{self,ButtonKind,css_over},workbench_icons};

pub(super) fn compose(ui:&mut egui::Ui, draft:&mut String, editable:bool, staged:bool)->bool{
    let p=paint_palette(ui.ctx());
    let mut clicked=false;
    egui::Frame::none().inner_margin(egui::Margin{left:11.,right:12.,top:0.,bottom:7.}).show(ui,|ui|{
        let text=egui::TextEdit::multiline(draft)
            .hint_text("Message").desired_rows(2).desired_width(f32::INFINITY)
            .char_limit(8191).text_color(p.sidebar_fg);
        let response=ui.scope(|ui|{
            ui.visuals_mut().extreme_bg_color=p.control;
            ui.visuals_mut().widgets.inactive.bg_stroke=egui::Stroke::new(1.,p.control_edge);
            ui.visuals_mut().widgets.active.bg_stroke=egui::Stroke::new(1.,p.focus_over(p.control));
            ui.add_enabled(editable,text)
        }).inner;
        response.on_hover_text("Commit message for explicitly reviewed staged changes.");
        ui.add_space(5.);
        let enabled=editable && staged && !draft.trim().is_empty();
        let (rect,response)=ui.allocate_exact_size(egui::vec2(ui.available_width(),26.),
            if enabled{egui::Sense::click()}else{egui::Sense::hover()});
        response.widget_info(||egui::WidgetInfo::labeled(egui::WidgetType::Button,enabled,"Review Commit"));
        let fill=if !enabled{p.control}else if response.hovered(){css_over(p.buttons.primary_hover,p.sidebar)}
            else{css_over(p.buttons.primary,p.sidebar)};
        let fg=if enabled{p.buttons.primary_fg}else{p.disabled};
        ui.painter().rect_filled(rect,4.,fill);
        if enabled&&response.has_focus(){ui.painter().rect_stroke(rect.expand(1.),4.,egui::Stroke::new(1.,p.focus_over(fill)));}
        workbench_icons::paint(ui,rect.center()-egui::vec2(45.,0.),"check",16.,fg);
        ui.painter().text(rect.center()+egui::vec2(7.,0.),egui::Align2::CENTER_CENTER,
            "Review Commit",egui::FontId::proportional(12.),fg);
        clicked=response.on_hover_text(if staged{"Review the exact staged tree and author before a local unsigned commit."}
            else{"Stage files before reviewing a commit."}).clicked()&&enabled;
    });
    clicked
}

#[derive(Clone,Copy,PartialEq,Eq)]
pub(super) enum Decision{Keep,Confirm,Cancel}

pub(super) fn review(ctx:&egui::Context,root:&Path,review:&fe_scm_write::CommitReview)->Decision{
    let mut open=true;
    let mut decision=Decision::Keep;
    egui::Window::new("Review local commit")
        .id(egui::Id::new("scm-commit-review"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER,egui::Vec2::ZERO)
        .default_width(700.).open(&mut open).show(ctx,|ui|{
            let p=paint_palette(ui.ctx());
            ui.label(RichText::new(format!("{} staged path(s) · {}",review.files.len(),review.branch)).strong());
            ui.small(format!("Repository: {}",root.display()));
            ui.label(format!("Author and committer: {} <{}>",review.author_name,review.author_email));
            ui.label("Only the staged tree becomes the new local commit. Unsigned; no hook execution, push, working file or index edits.");
            ui.horizontal(|ui|{
                if theme_ui::button_on(ui,p,p.menu,"Create local commit",ButtonKind::Primary,true).clicked(){decision=Decision::Confirm;}
                if theme_ui::button_on(ui,p,p.menu,"Cancel",ButtonKind::Secondary,true).clicked(){decision=Decision::Cancel;}
            });
            ui.separator();
            ui.small("Parent commit");
            ui.monospace(&review.parent);
            ui.small("Exact staged tree");
            ui.monospace(&review.tree);
            ui.separator();
            ui.small("Commit message");
            egui::ScrollArea::vertical().id_salt("scm-reviewed-message").max_height(110.).show(ui,|ui|ui.label(&review.message));
            ui.separator();
            ui.small("Reviewed staged paths");
            let line_height=super::presentation::ROW_HEIGHT;
            egui::ScrollArea::vertical().id_salt("scm-reviewed-files").max_height(240.).show_rows(ui,line_height,review.files.len(),|ui,range|{
                for i in range{
                    let file=&review.files[i];
                    let color=match file.change{'A'=>p.scm_added,'D'=>p.scm_deleted,_=>p.scm_modified};
                    let (r,response)=ui.allocate_exact_size(egui::vec2(ui.available_width(),line_height),egui::Sense::hover());
                    ui.painter().text(egui::pos2(r.left()+10.,r.center().y),egui::Align2::CENTER_CENTER,file.change,
                        egui::FontId::proportional(12.),color);
                    super::presentation::paint_label(ui,egui::Rect::from_min_max(egui::pos2(r.left()+25.,r.top()),r.max),
                        &file.path,None,p.sidebar_fg,p.dim);
                    response.on_hover_text(&file.path);
                }
            });
        });
    if !open{Decision::Cancel}else{decision}
}
