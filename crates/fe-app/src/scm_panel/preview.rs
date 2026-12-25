//! Immutable local Git preview, indexed once on the Git worker. The native
//! window paints only visible visual rows, never a whole multi-MiB label.
use super::*;
mod split;
use split::{Aligned, Cell, Visual};

// Bound shaping even when a patch contains a giant minified single line.
// Chunks are UTF-8 scalar-aligned; the raw preview remains intact for Copy.
const MAX_ROW_BYTES: usize = 1024;
const INSET: f32 = 4.0;
const COL_GUTTER: f32 = 44.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Unified,
    Merge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Style {
    Plain,
    Header,
    Hunk,
    Added,
    Removed,
}

struct Row {
    start: u32,
    end: u32,
    style: Style,
    continuation: bool,
}

pub(super) struct HunkSelection {
    pub(super) ordinal: usize,
    pub(super) text: String,
}

pub(super) struct Preview {
    text: String,
    kind: Kind,
    rows: Vec<Row>,
    hunks: Vec<usize>,
    max_columns: usize,
    fresh: bool,
    top_row: usize,
    aligned: Option<Aligned>,
    side_by_side: bool,
    pending_jump: Option<usize>,
    review_side:fe_scm_write::HunkSide,
}

impl Preview {
    pub(super) fn new(text: String, kind: Kind) -> Self {
        // fe-scm has a 2 MiB patch byte cap; lossy UTF-8 conversion and
        // summary headers can grow that, but remain far below u32::MAX.
        let mut rows = Vec::new();
        let mut hunks = Vec::new();
        let mut offset = 0;
        let mut max_columns = 0;
        let mut in_hunk = false;
        for raw in text.split_inclusive('\n') {
            let line = raw.strip_suffix('\n').unwrap_or(raw);
            let line = line.strip_suffix('\r').unwrap_or(line);
            let style = if kind == Kind::Merge {
                // This is unprefixed file content. A stage may itself
                // contain a patch-looking line: do not invent hunks.
                Style::Plain
            } else if line.starts_with("diff --git ") {
                in_hunk = false;
                Style::Header
            } else if line.starts_with("@@ -") && line.contains(" @@") {
                hunks.push(rows.len());
                in_hunk = true;
                Style::Hunk
            } else if in_hunk && line.starts_with('+') {
                Style::Added
            } else if in_hunk && line.starts_with('-') {
                Style::Removed
            } else if !in_hunk && (line.starts_with("index ")
                || line.starts_with("--- ") || line.starts_with("+++ "))
            {
                Style::Header
            } else {
                Style::Plain
            };
            let mut pos = 0;
            loop {
                let mut end = (pos + MAX_ROW_BYTES).min(line.len());
                while !line.is_char_boundary(end) { end -= 1; }
                let continuation = pos > 0;
                let columns: usize = line[pos..end].chars().map(|ch| {
                    match ch {
                        '\t' => 4,
                        ch if ch.is_ascii() => 1,
                        _ => 2,
                    }
                }).sum();
                max_columns = max_columns.max(columns + usize::from(continuation) * 2);
                rows.push(Row {
                    start: (offset + pos) as u32,
                    end: (offset + end) as u32,
                    style,
                    continuation,
                });
                if end == line.len() { break; }
                pos = end;
            }
            offset += raw.len();
        }
        let aligned = (kind == Kind::Unified && !hunks.is_empty()).then(|| Aligned::new(&text,&rows));
        let side_by_side = aligned.is_some();
        Self { text, kind, rows, hunks, max_columns, fresh: true, top_row: 0,
            aligned, side_by_side, pending_jump: None,review_side:fe_scm_write::HunkSide::Unstaged }
    }

    fn row_text(&self, row: &Row) -> &str {
        &self.text[row.start as usize..row.end as usize]
    }

    fn navigation(&self, split: bool) -> &[usize] {
        if split {
            self.aligned.as_ref().map_or(&self.hunks,|a|&a.hunks)
        } else { &self.hunks }
    }
    fn previous_hunk(&self, split: bool) -> Option<usize> {
        let hunks=self.navigation(split);
        let n=hunks.partition_point(|&i|i<=self.top_row);
        n.checked_sub(2).map(|idx|hunks[idx])
    }
    fn next_hunk(&self, split: bool) -> Option<usize> {
        let hunks=self.navigation(split);
        hunks.get(hunks.partition_point(|&i|i<=self.top_row)).copied()
    }
    pub(super) fn can_split(&self)->bool { self.aligned.is_some() }
    pub(super) fn is_split(&self)->bool { self.side_by_side && self.can_split() }
    pub(super) fn toggle_layout(&mut self) {
        if !self.can_split(){return;}
        let old=self.navigation(self.side_by_side);
        let active=old.partition_point(|&i|i<=self.top_row).checked_sub(1);
        self.side_by_side = !self.side_by_side;
        let target=active.map_or(0,|i|self.navigation(self.side_by_side)[i]);
        self.pending_jump=Some(target);
        self.top_row=target;
        self.fresh=true;
    }

    pub(super) fn set_review_side(&mut self,side:fe_scm_write::HunkSide){self.review_side=side;}
    pub(super) fn draw(&mut self, ui: &mut egui::Ui, reviewable: bool) -> Option<HunkSelection> {
        self.draw_mode(ui,reviewable,false,None)
    }
    pub(super) fn draw_editor(&mut self, ui:&mut egui::Ui, reviewable:bool)->Option<HunkSelection>{
        self.draw_mode(ui,reviewable,true,None)
    }
    pub(super) fn draw_compact(&mut self,ui:&mut egui::Ui,height:f32){
        self.draw_mode(ui,false,false,Some(height));
    }
    fn draw_mode(&mut self, ui:&mut egui::Ui, reviewable:bool, editor:bool,height:Option<f32>)->Option<HunkSelection>{
        let split=editor && self.is_split();
        let row_height = ui.text_style_height(&egui::TextStyle::Monospace).max(1.) + 2.;
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let mut jump = self.pending_jump.take();
        let mut review = None;
        ui.horizontal_wrapped(|ui| {
            if !self.hunks.is_empty() {
                let (prev, next) = (self.previous_hunk(split), self.next_hunk(split));
                if ui.add_enabled(prev.is_some(), egui::Button::new("Previous hunk").small()).clicked() {
                    jump = prev;
                }
                if ui.add_enabled(next.is_some(), egui::Button::new("Next hunk").small()).clicked() {
                    jump = next;
                }
                let current = self.navigation(split).partition_point(|&i| i <= self.top_row);
                ui.small(format!("Hunk {current}/{}", self.hunks.len()));
                if reviewable && self.kind == Kind::Unified {
                    let ordinal = current.saturating_sub(1);
                    let (verb,tip)=match self.review_side{
                        fe_scm_write::HunkSide::Unstaged=>("stage","Review the exact worktree/index hunk before staging it."),
                        fe_scm_write::HunkSide::Staged=>("unstage","Review the exact HEAD/index hunk before reversing it in the index."),
                    };
                    let title=format!("Review {verb} hunk {}",ordinal+1);
                    if ui.small_button(title).on_hover_text(tip).clicked() {
                        let start = self.rows[self.hunks[ordinal]].start as usize;
                        let end = self.hunks.get(ordinal+1)
                            .map(|&i| self.rows[i].start as usize).unwrap_or(self.text.len());
                        review = Some(HunkSelection { ordinal, text: self.text[start..end].to_owned() });
                    }
                }
            }
            if ui.small_button("Copy preview").clicked() {
                ui.ctx().copy_text(self.text.clone());
            }
        });
        if editor {
            ui.weak(if split {
                "Changed regions only · use Inline for long lines · read only"
            } else {
                "Changed regions only · read only"
            });
            if split {
                let palette=chrome::paint_palette(ui.ctx());
                let (r,_)=ui.allocate_exact_size(egui::vec2(ui.available_width(),22.),egui::Sense::hover());
                ui.painter().rect_filled(r,0.,palette.tab_bar);
                for (x,title) in [(r.left()+8.,"Original"),(r.center().x+8.,"Modified")]{
                    ui.painter().text(egui::pos2(x,r.center().y),egui::Align2::LEFT_CENTER,title,
                        egui::FontId::proportional(12.),palette.editor_fg);
                }
                ui.painter().vline(r.center().x,r.y_range(),egui::Stroke::new(1.,palette.edge));
            }
        } else if height.is_none() {
            ui.weak("Read-only · long lines have continuation rows; Copy preserves the original preview.");
        }
        if self.rows.is_empty() {
            ui.label("No changes to display.");
            return review;
        }
        let mut area = (if split {egui::ScrollArea::vertical()} else {egui::ScrollArea::both()})
            .id_salt(("scm-preview-scroll",editor,split))
            .max_height(height.unwrap_or_else(||if editor {ui.available_height().max(row_height)} else {500.}))
            .auto_shrink([false,!editor]);
        if self.fresh {
            area = area.vertical_scroll_offset(0.).horizontal_scroll_offset(0.);
            self.fresh = false;
        }
        if let Some(target) = jump {
            area = area.vertical_scroll_offset(target as f32 * row_height);
        }
        // Set a stable horizontal extent without laying out all rows. Wide
        // and tab scalars use a conservative cell estimate. Actual galleys
        // are shaped only in the vertical viewport.
        let cell = ui.fonts(|fonts| fonts.glyph_width(&font, 'M')).max(1.);
        let width = if split {ui.available_width().max(2.*COL_GUTTER+40.)} else {
            (self.max_columns as f32 * cell * 1.2 + INSET * 2. + if editor && self.aligned.is_some(){2.*COL_GUTTER}else{0.})
                .max(ui.available_width())
        };
        let count=if split {self.aligned.as_ref().unwrap().rows.len()} else {self.rows.len()};
        let palette=chrome::paint_palette(ui.ctx());
        let result = area.show_viewport(ui, |ui, viewport| {
            let tail=if self.hunks.is_empty(){0.}else{(viewport.height()-row_height).max(0.)};
            let (_,rect)=ui.allocate_space(egui::vec2(width,count as f32*row_height+tail));
            let first=((viewport.min.y/row_height).floor() as usize).min(count);
            let last=((viewport.max.y/row_height).ceil() as usize).saturating_add(1).min(count);
            let painter=ui.painter();
            for i in first..last {
                let rowrect=egui::Rect::from_min_size(egui::pos2(rect.min.x,rect.min.y+i as f32*row_height),
                    egui::vec2(width,row_height));
                if split {
                    let aligned=self.aligned.as_ref().unwrap();
                    match aligned.rows[i] {
                        Visual::Meta(idx)=>self.paint_inline(painter,rowrect,idx,font.clone(),palette, false),
                        Visual::Pair{left,right}=>{
                            let mid=rowrect.center().x;
                            let l=egui::Rect::from_min_max(rowrect.min,egui::pos2(mid,rowrect.bottom()));
                            let r=egui::Rect::from_min_max(egui::pos2(mid,rowrect.top()),rowrect.max);
                            self.paint_cell(painter,l,left,font.clone(),palette);
                            self.paint_cell(painter,r,right,font.clone(),palette);
                            painter.vline(mid,rowrect.y_range(),egui::Stroke::new(1.,if palette.diff_border==egui::Color32::TRANSPARENT{palette.edge}else{palette.diff_border}));
                        }
                    }
                } else if editor {
                    self.paint_inline(painter,rowrect,i,font.clone(),palette,self.aligned.is_some());
                } else {
                    let row=&self.rows[i];
                    let text=self.row_text(row);
                    let text=if row.continuation{format!("↳ {text}")}else{text.to_owned()};
                    painter.text(egui::pos2(rowrect.min.x+INSET,rowrect.min.y),egui::Align2::LEFT_TOP,
                        text,font.clone(),row_color(ui,row.style));
                }
            }
            ((viewport.min.y/row_height+0.01).floor() as usize).min(count)
        });
        if self.top_row != result.inner {
            self.top_row = result.inner;
            // The toolbar was emitted before the scroll viewport; redraw
            // its count/enabled state on the next frame after navigation.
            ui.ctx().request_repaint();
        }
        review
    }
    fn paint_cell(&self,painter:&egui::Painter,rect:egui::Rect,cell:Option<Cell>,font:egui::FontId,p:theme_ui::PaintPalette){
        let Some(cell)=cell else {
            // Empty aligned line: no invented text or number. Use the
            // editor surface, contrasting only with the changed neighbour.
            painter.rect_filled(rect,0.,p.editor);
            return;
        };
        let row=&self.rows[cell.row];
        let q=painter.with_clip_rect(rect);
        let (bg,gutter,mark,mark_color)=match row.style{
            Style::Added=>(p.diff_added_line,p.diff_added_gutter,"+",p.scm_added),
            Style::Removed=>(p.diff_removed_line,p.diff_removed_gutter,"−",p.scm_deleted),
            _=>(p.editor,p.editor,"",p.editor_fg),
        };
        q.rect_filled(rect,0.,bg);
        let gutter_rect=egui::Rect::from_min_size(rect.min,egui::vec2(COL_GUTTER,rect.height()));
        q.rect_filled(gutter_rect,0.,gutter);
        if let Some(number)=cell.number{
            q.text(egui::pos2(gutter_rect.right()-5.,rect.top()),egui::Align2::RIGHT_TOP,
                number,font.clone(),p.gutter);
            q.text(egui::pos2(gutter_rect.right()+4.,rect.top()),egui::Align2::LEFT_TOP,
                mark,font.clone(),mark_color);
        }
        let raw=self.row_text(row);
        let code=if row.continuation {format!("↳ {raw}")} else {
            raw.strip_prefix([' ','+','-']).unwrap_or(raw).to_owned()
        };
        q.text(egui::pos2(gutter_rect.right()+18.,rect.top()),egui::Align2::LEFT_TOP,
            code,font,p.editor_fg);
    }
    fn paint_inline(&self,painter:&egui::Painter,rect:egui::Rect,idx:usize,font:egui::FontId,p:theme_ui::PaintPalette,numbers:bool){
        let row=&self.rows[idx];
        let q=painter.with_clip_rect(rect);
        let (bg,color)=match row.style{
            Style::Added=>(p.diff_added_line,p.editor_fg),Style::Removed=>(p.diff_removed_line,p.editor_fg),
            Style::Hunk=>(p.control,p.link),_ => (p.editor,p.editor_fg),
        };
        q.rect_filled(rect,0.,bg);
        let mut x=rect.left()+INSET;
        if numbers {
            let nums=self.aligned.as_ref().unwrap().numbers[idx];
            for (n,number) in [nums.old,nums.new].into_iter().enumerate(){
                let right=rect.left()+COL_GUTTER*(n+1) as f32;
                if let Some(number)=number{
                    q.text(egui::pos2(right-5.,rect.top()),egui::Align2::RIGHT_TOP,number,font.clone(),p.gutter);
                }
            }
            x+=COL_GUTTER*2.;
        }
        let text=self.row_text(row);
        let text=if row.continuation{format!("↳ {text}")}else{text.to_owned()};
        q.text(egui::pos2(x,rect.top()),egui::Align2::LEFT_TOP,text,font,color);
    }

}

fn row_color(ui: &egui::Ui, style: Style) -> egui::Color32 {
    let palette = chrome::paint_palette(ui.ctx());
    match style {
        Style::Added => palette.scm_added,
        Style::Removed => palette.scm_deleted,
        Style::Hunk => palette.link,
        Style::Header | Style::Plain => palette.editor_fg,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_continuations_keep_preview_exact_and_never_shape_an_unbounded_line() {
        let long = format!("+{}🚀end", "a".repeat(MAX_ROW_BYTES - 2));
        let text = format!("diff --git a/test b/test\r\n@@ -1 +1 @@\r\n{long}\r\n+++ content not a header\n");
        let preview = Preview::new(text.clone(), Kind::Unified);
        assert_eq!(preview.text, text);
        assert_eq!(preview.rows.len(), 5);
        assert_eq!(preview.hunks, vec![1]);
        assert!(preview.rows.iter().all(|row| preview.row_text(row).len() <= MAX_ROW_BYTES));
        assert_eq!([
            preview.row_text(&preview.rows[2]),
            preview.row_text(&preview.rows[3]),
        ].concat(), long);
        assert!(!preview.rows[2].continuation);
        assert!(preview.rows[3].continuation);
        assert_eq!(preview.rows[4].style, Style::Added);
        assert_eq!(preview.row_text(&preview.rows[4]), "+++ content not a header");
    }

    #[test]
    fn merge_content_cannot_create_a_fake_diff_hunk() {
        let text = "thing — Both modified\n\nBase (common ancestor)\n@@ -1 +1 @@\n+raw content\n";
        let preview = Preview::new(text.to_owned(), Kind::Merge);
        assert!(preview.hunks.is_empty());
        assert!(preview.rows.iter().all(|row| row.style == Style::Plain));
        assert_eq!(preview.row_text(&preview.rows[3]), "@@ -1 +1 @@");
        assert_eq!(preview.text, text);
    }

    fn frame(preview: &mut Preview, ctx: &egui::Context, events: Vec<egui::Event>) -> egui::FullOutput {
        ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(680., 420.))),
            events,
            ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| { preview.draw(ui, false); });
        })
    }

    fn labels(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| labels(s, out)),
            _ => (),
        }
    }

    fn center(shape: &egui::Shape, needle: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(t) if t.galley.job.text == needle => {
                Some(t.pos + t.galley.size() * 0.5)
            }
            egui::Shape::Vec(v) => v.iter().find_map(|s| center(s, needle)),
            _ => None,
        }
    }

    fn click(preview: &mut Preview, ctx: &egui::Context, output: &egui::FullOutput, needle: &str) -> egui::FullOutput {
        let p = output.shapes.iter().find_map(|s| center(&s.shape, needle))
            .unwrap_or_else(|| panic!("Missing visible button {needle}"));
        let event = |pressed| egui::Event::PointerButton {
            pos: p, button: egui::PointerButton::Primary, pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(preview, ctx, vec![egui::Event::PointerMoved(p), event(true)]);
        frame(preview, ctx, vec![event(false)])
    }

    #[test]
    fn native_hunk_review_button_requests_exact_displayed_second_hunk_only() {
        let text = "diff --git a/file b/file\n--- a/file\n+++ b/file\n@@ -1 +1 @@\n-old\n+new\n@@ -20 +20 @@\n-previous\n+next\n";
        let mut preview = Preview::new(text.into(), Kind::Unified);
        // The current hunk is the one navigated to in the real viewport.
        preview.top_row = preview.hunks[1];
        let ctx = egui::Context::default();
        let requests = std::cell::RefCell::new(Vec::new());
        let frame = |preview:&mut Preview, events| ctx.run(egui::RawInput {
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(680.,420.))),
            events,..Default::default()
        },|ctx| {
            egui::CentralPanel::default().show(ctx,|ui| {
                if let Some(selection)=preview.draw(ui,true) {requests.borrow_mut().push(selection);}
            });
        });
        // Simulate a previously navigated viewport at the exact second hunk:
        // draw the first frame then select using the ordinary Next hunk UI.
        preview.top_row=0;
        let mut out=frame(&mut preview,vec![]);
        for _ in 0..2 {
            let p=out.shapes.iter().find_map(|s|center(&s.shape,"Next hunk")).unwrap();
            for pressed in [true,false] {
                frame(&mut preview,vec![egui::Event::PointerMoved(p),egui::Event::PointerButton{
                    pos:p,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]);
            }
            out=frame(&mut preview,vec![]);
        }
        assert_eq!(preview.top_row,preview.hunks[1]);
        let p=out.shapes.iter().find_map(|s|center(&s.shape,"Review stage hunk 2")).unwrap();
        for pressed in [true,false] {
            frame(&mut preview,vec![egui::Event::PointerMoved(p),egui::Event::PointerButton{
                pos:p,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]);
        }
        let requests=requests.borrow();
        assert_eq!(requests.len(),1);
        assert_eq!(requests[0].ordinal,1);
        assert_eq!(requests[0].text,"@@ -20 +20 @@\n-previous\n+next\n");
    }

    #[test]
    fn large_native_patch_paints_only_visible_rows_jumps_and_copies_exact_preview() {
        let mut text = "diff --git a/file b/file\n--- a/file\n+++ b/file\n@@ -1,0 +1,20000 @@\n".to_owned();
        for i in 0..20_000 {
            text.push_str(&format!("+first hunk row {i}\n"));
        }
        text.push_str("@@ -20010,0 +40010,1 @@\n+LAST CHANGE\n");
        let ctx = egui::Context::default();
        let mut preview = Preview::new(text.clone(), Kind::Unified);
        assert_eq!(preview.rows.len(), 20_006);
        let out = frame(&mut preview, &ctx, vec![]);
        let mut painted = Vec::new();
        for s in &out.shapes { labels(&s.shape, &mut painted); }
        assert!(painted.iter().any(|s| s == "+first hunk row 0"));
        assert!(painted.iter().filter(|s| s.starts_with("+first hunk row")).count() < 40);
        assert!(!painted.iter().any(|s| s.contains("LAST CHANGE")));
        click(&mut preview, &ctx, &out, "Next hunk");
        assert_eq!(preview.top_row, preview.hunks[0]);
        let first = frame(&mut preview, &ctx, vec![]);
        click(&mut preview, &ctx, &first, "Next hunk");
        assert_eq!(preview.top_row, preview.hunks[1]);
        let second = frame(&mut preview, &ctx, vec![]);
        let mut painted = Vec::new();
        for s in &second.shapes { labels(&s.shape, &mut painted); }
        assert!(painted.iter().any(|s| s == "+LAST CHANGE"), "{painted:?}");
        let before = click(&mut preview, &ctx, &second, "Previous hunk");
        assert_eq!(preview.top_row, preview.hunks[0]);
        let copied = click(&mut preview, &ctx, &before, "Copy preview");
        assert_eq!(copied.platform_output.copied_text, text);
    }
}
