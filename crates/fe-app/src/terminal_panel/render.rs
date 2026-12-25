//! Native terminal grid colors and cursor geometry. Source contracts:
//! terminalColorRegistry.ts, xtermTerminal.ts (THEME mapping), and
//! terminalConfiguration.ts (focused block / inactive outline defaults).
use crate::theme_ui::PaintPalette;
use super::contrast::{self, ContrastCache};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke, Vec2};
use fe_terminal::{Cell, Color, CursorStyle, Viewport};

fn color(value: Color, fallback: Color32, ansi: &[Color32; 16]) -> Color32 {
    let (r, g, b) = match value {
        Color::Default => return fallback,
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Idx(n @ 0..=15) => return ansi[n as usize],
        Color::Idx(n @ 16..=231) => {
            let index = n - 16;
            let cube = |i: u8| if i == 0 { 0 } else { 55 + i * 40 };
            (cube(index / 36), cube(index / 6 % 6), cube(index % 6))
        }
        Color::Idx(n) => {
            let c = 8 + (n - 232) * 10;
            (c, c, c)
        }
    };
    Color32::from_rgb(r, g, b)
}

fn raw_style(cell: &Cell, palette: &PaintPalette, bright: bool) -> (Color32, Color32, bool) {
    // xterm swaps attributes before resolving the actual foreground.
    // Only palette indexes 0–7 in that foreground can become bright.
    let (foreground, background, fg_default, bg_default) = if cell.inverse {
        (cell.background,cell.foreground,palette.terminal_bg,palette.terminal_fg)
    } else {
        (cell.foreground,cell.background,palette.terminal_fg,palette.terminal_bg)
    };
    let fg = if bright && cell.bold {
        match foreground {
            Color::Idx(n @ 0..=7) => Color::Idx(n + 8),
            other => other,
        }
    } else { foreground };
    let fg = color(fg, fg_default, &palette.terminal_ansi);
    let bg = color(background, bg_default, &palette.terminal_ansi);
    (fg, bg, cell.underline)
}
fn display_style(cell:&Cell,palette:&PaintPalette,cache:&mut ContrastCache,selected:bool,focused:bool)->(Color32,Color32,bool) {
    let (mut fg,mut bg,underline)=raw_style(cell,palette,true);
    let decorative=contrast::background_glyph(&cell.text);
    // CellColorResolver resolves selected cells before contrast and
    // removes dim. Explicit ANSI/RGB/inverse backgrounds retain their
    // color by blending the opaque default selection over them at 0x80.
    if selected {
        let selection=palette.terminal_selection_for(palette.terminal_bg,focused);
        bg=if cell.inverse || cell.background != Color::Default {
            contrast::blend(bg,selection,128)
        } else { selection };
        if decorative {
            fg=if cell.inverse && cell.background == Color::Default { selection }
                else { contrast::blend(raw_style(cell,palette,false).0,selection,128) };
        } else {
            fg=palette.terminal_selection_fg.unwrap_or(fg);
        }
    }
    let dim=cell.dim && !selected;
    let adjusted=if decorative {None}else{cache.adjust(bg,fg,dim)};
    if let Some(adjusted)=adjusted { fg=adjusted; }
    else if dim {
        // WebGL DIM_OPACITY=.5. Source returns an opaque adjusted color
        // instead when half-contrast is not met; only unchanged dim
        // glyphs use reduced foreground opacity.
        fg=contrast::blend(bg,fg,fg.a().div_ceil(2));
    }
    (fg,bg,underline)
}
fn single_ascii(c: &Cell) -> bool {
    !c.wide && !c.continuation && (c.text.is_empty() || c.text.len() == 1 && c.text.is_ascii())
}

pub(super) struct GridPainter<'a> {
    painter: &'a egui::Painter,
    origin: Pos2,
    cell: Vec2,
    font: &'a FontId,
    palette: PaintPalette,
    contrast: &'a mut ContrastCache,
}
impl<'a> GridPainter<'a> {
    pub fn new(painter: &'a egui::Painter, origin: Pos2, cell: Vec2,
        font: &'a FontId, palette: PaintPalette, contrast:&'a mut ContrastCache) -> Self
    {
        Self { painter, origin, cell, font, palette, contrast }
    }
    fn bounds(&self, row: u16, col: usize, width: usize) -> Rect {
        let pos = self.origin + Vec2::new(col as f32 * self.cell.x, row as f32 * self.cell.y);
        Rect::from_min_size(pos, Vec2::new(width as f32 * self.cell.x, self.cell.y))
    }
    pub fn row(&mut self, row: u16, cells: &[Cell], visible_cols: u16,
        selection: Option<std::ops::Range<u16>>, focused: bool)
    {
        let palette = &self.palette;
        let cache=&mut *self.contrast;
        let mut styled = |data: &Cell, index: usize| display_style(data,palette,cache,
            selection.as_ref().is_some_and(|r|r.contains(&(index as u16))),focused);
        let count = cells.len().min(visible_cols as usize);
        let mut col = 0;
        while col < count {
            let data = &cells[col];
            if data.continuation { col += 1; continue; }
            let current_style = styled(data, col);
            let (fg, bg, underline) = current_style;
            let start = col;
            let mut text = String::new();
            if single_ascii(data) {
                // The first cell's display style is already resolved.
                // Do not look it up a second time for each ASCII run.
                text.push(if data.text.is_empty() { ' ' } else { data.text.as_bytes()[0] as char });
                col += 1;
                while col < count && single_ascii(&cells[col]) && styled(&cells[col], col) == current_style {
                    text.push(if cells[col].text.is_empty() { ' ' } else { cells[col].text.as_bytes()[0] as char });
                    col += 1;
                }
            } else {
                text.push_str(&data.text);
                col += if data.wide && col + 1 < count { 2 } else { 1 };
            }
            let pos=self.origin+Vec2::new(start as f32*self.cell.x,row as f32*self.cell.y);
            let rect=Rect::from_min_size(pos,Vec2::new((col-start) as f32*self.cell.x,self.cell.y));
            if bg != palette.terminal_bg { self.painter.rect_filled(rect, 0., bg); }
            if !text.trim().is_empty() {
                self.painter.text(rect.left_top(), Align2::LEFT_TOP, text, self.font.clone(), fg);
            }
            if underline {
                self.painter.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1., fg));
            }
        }
    }

    /// Paint the source's default active block with cursorAccent (glyph
    /// color), or inactive outline leaving the underlying glyph untouched.
    /// Caller checks running session; hidden/out-of-grid cursor is inert.
    pub fn cursor(&self, view: &Viewport, visible_rows: u16, visible_cols: u16, focused: bool) {
        let Some((row, col)) = view.cursor else { return; };
        if row >= visible_rows || col >= visible_cols { return; }
        let Some(cells) = view.row(row) else { return; };
        let mut col = col as usize;
        let Some(data) = cells.get(col) else { return; };
        if data.continuation && col > 0 { col -= 1; }
        let data = &cells[col];
        let width = if data.wide && col + 1 < visible_cols as usize { 2 } else { 1 };
        let rect = self.bounds(row, col, width);
        if !focused {
            self.painter.rect_stroke(rect.shrink(0.5), 0., Stroke::new(1., self.palette.terminal_cursor));
            return;
        }
        let blink = matches!(view.cursor_style, CursorStyle::BlinkBlock | CursorStyle::BlinkUnderline | CursorStyle::BlinkVerticalBar);
        if blink {
            // Wake at an actual blink transition; do not keep painting a
            // steady cursor continuously. Default upstream cursorBlink=false.
            const PHASE: f64 = 0.6;
            let time = self.painter.ctx().input(|i| i.time).max(0.);
            let phase = time.rem_euclid(PHASE * 2.);
            let until = if phase < PHASE { PHASE - phase } else { PHASE * 2. - phase };
            self.painter.ctx().request_repaint_after(std::time::Duration::from_secs_f64(until.max(0.001)));
            if phase >= PHASE { return; }
        }
        match view.cursor_style {
            CursorStyle::SteadyUnderline | CursorStyle::BlinkUnderline => {
                self.painter.rect_filled(Rect::from_min_max(egui::pos2(rect.left(),rect.bottom()-1.),rect.right_bottom()),0.,self.palette.terminal_cursor);
            }
            CursorStyle::SteadyVerticalBar | CursorStyle::BlinkVerticalBar => {
                self.painter.rect_filled(Rect::from_min_size(rect.min,egui::vec2(1.,rect.height())),0.,self.palette.terminal_cursor);
            }
            CursorStyle::Default | CursorStyle::SteadyBlock | CursorStyle::BlinkBlock => {
                self.painter.rect_filled(rect, 0., self.palette.terminal_cursor);
                if !data.text.trim().is_empty() {
                    self.painter.text(rect.left_top(), Align2::LEFT_TOP, &data.text,
                        self.font.clone(), self.palette.terminal_cursor_bg);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fe_terminal::{TerminalModel, TerminalSize};
    use fe_theme::Builtin;

    fn rgb(r: u8, g: u8, b: u8) -> Color32 { Color32::from_rgb(r, g, b) }
    #[test]
    fn literal_xterm_cube_and_truecolor_are_theme_independent() {
        let p = PaintPalette::from_theme(&Builtin::Dark2026.load().unwrap());
        let color = |v| color(v, p.terminal_fg, &p.terminal_ansi);
        assert_eq!(color(Color::Idx(16)), Color32::BLACK);
        assert_eq!(color(Color::Idx(231)), Color32::WHITE);
        assert_eq!(color(Color::Idx(255)), rgb(238,238,238));
        assert_eq!(color(Color::Rgb(5,17,38)), rgb(5,17,38));
    }

    #[test]
    fn real_ansi_cells_use_selected_theme_foreground_background_and_bold_color() {
        let mut model = TerminalModel::new(TerminalSize::new(4, 16).unwrap());
        model.process(b"\x1b[32;44mA\x1b[1mB\x1b[0;7mC\x1b[0mD\x1b[1;7;31;44mE").unwrap();
        let view = model.viewport();
        let row = view.row(0).unwrap();
        let cases = [
            (Builtin::Dark2026, rgb(13,188,121), rgb(36,114,200), rgb(35,209,139)),
            (Builtin::Light2026, rgb(16,124,16), rgb(4,81,165), rgb(20,206,20)),
            (Builtin::HighContrastDark, rgb(0,205,0), rgb(0,0,238), rgb(0,255,0)),
            (Builtin::HighContrastLight, rgb(19,108,19), rgb(4,81,165), rgb(0,188,0)),
        ];
        for (theme, green, blue, bright) in cases {
            let p = PaintPalette::from_theme(&theme.load().unwrap());
            assert_eq!(raw_style(&row[0], &p,true), (green, blue, false), "{theme:?}");
            assert_eq!(raw_style(&row[1], &p,true), (bright, blue, false), "{theme:?}");
            assert_eq!(raw_style(&row[2], &p,true), (p.terminal_bg,p.terminal_fg,false));
            assert_eq!(raw_style(&row[3], &p,true), (p.terminal_fg,p.terminal_bg,false));
            assert_eq!(raw_style(&row[4], &p,true), (p.terminal_ansi[12],p.terminal_ansi[1],false));
        }
    }

    #[test]
    fn actual_native_glyphs_match_xterm_contrast_dim_selection_and_decorative_colors() {
        let mut model=TerminalModel::new(TerminalSize::new(4,16).unwrap());
        model.process("\x1b[34mA\x1b[30mB\x1b[2mC\x1b[22m─\x1b[0;2mD\x1b[0;30;41mE".as_bytes()).unwrap();
        let view=model.viewport();
        let palette=PaintPalette::from_theme(&Builtin::Dark2026.load().unwrap());
        let ctx=egui::Context::default();
        let origin=egui::pos2(20.,30.);let cell=egui::vec2(10.,18.);
        let mut cache=ContrastCache::default();
        let output=ctx.run(egui::RawInput::default(),|ctx| {
            egui::CentralPanel::default().show(ctx,|ui| {
                let font=FontId::monospace(12.);
                let mut grid=GridPainter::new(ui.painter(),origin,cell,&font,palette,&mut cache);
                grid.row(0,view.row(0).unwrap(),16,Some(5..6),true);
            });
        });
        // Independent reference vectors from the integrity-verified
        // upstream Color.ts and CellColorResolver.ts formula.
        for (text,expected) in [("A",rgb(0x4e,0x8e,0xd3)),("B",rgb(0x87,0x87,0x87)),
            ("C",rgb(0x59,0x59,0x59)),("─",Color32::BLACK),("D",rgb(0x73,0x73,0x74)),
            ("E",rgb(0xb9,0xb9,0xb9))]
        {
            assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t)
                if t.galley.text()==text && t.fallback_color==expected)),"glyph {text} / {expected:?}");
        }
        let selected=Rect::from_min_size(origin+egui::vec2(50.,0.),cell);
        assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r)
            if r.rect==selected && r.fill==rgb(0x76,0x32,0x36))));
        // Dim selected cells become non-dim; background-like glyphs are
        // blended as decoration, never brightened by minimum contrast.
        let row=view.row(0).unwrap();
        assert_eq!(display_style(&row[2],&palette,&mut cache,true,true).0,rgb(0x9e,0x9e,0x9e));
        assert_eq!(display_style(&row[3],&palette,&mut cache,true,true).0,rgb(0x10,0x19,0x1e));
        assert_eq!(row[0].foreground,Color::Idx(4));
        assert_eq!(row[2].foreground,Color::Idx(0));
        assert!(row[2].dim);
    }

    #[test]
    fn child_decscusr_cursor_shapes_and_blink_are_real_native_cell_paints() {
        let mut model=TerminalModel::new(TerminalSize::new(4,16).unwrap());
        model.process(b"abc\x1b[1;2H").unwrap();
        let palette=PaintPalette::from_theme(&Builtin::Dark2026.load().unwrap());
        let ctx=egui::Context::default();
        let origin=egui::pos2(20.,30.);
        let cell=egui::vec2(10.,18.);
        let want=Rect::from_min_size(origin+egui::vec2(10.,0.),cell);
        let run=|view:&Viewport,time:f64|ctx.run(egui::RawInput{time:Some(time),..Default::default()},|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{
                let font=FontId::monospace(12.);
                let mut cache=ContrastCache::default();
                GridPainter::new(ui.painter(),origin,cell,&font,palette,&mut cache).cursor(view,4,16,true);
            });
        });
        let marker=|out:egui::FullOutput|out.shapes.into_iter().find_map(|s|match s.shape {
            egui::Shape::Rect(r) if r.fill==palette.terminal_cursor=>Some(r.rect), _=>None,
        });
        model.process(b"\x1b[4 q").unwrap();
        assert_eq!(model.viewport().cursor_style,CursorStyle::SteadyUnderline);
        assert_eq!(marker(run(&model.viewport(),0.1)),Some(Rect::from_min_size(egui::pos2(want.left(),want.bottom()-1.),egui::vec2(want.width(),1.))));
        model.process(b"\x1b[6 q").unwrap();
        assert_eq!(marker(run(&model.viewport(),0.2)),Some(Rect::from_min_size(want.min,egui::vec2(1.,want.height()))));
        model.process(b"\x1b[1 q").unwrap();
        assert_eq!(marker(run(&model.viewport(),0.3)),Some(want));
        assert_eq!(marker(run(&model.viewport(),0.7)),None);
        assert_eq!(marker(run(&model.viewport(),1.3)),Some(want));
        model.process(b"\x1b[0 q").unwrap();
        assert_eq!(model.viewport().cursor_style,CursorStyle::Default);
        assert_eq!(marker(run(&model.viewport(),1.9)),Some(want));
    }

    #[test]
    fn actual_native_cursor_and_selection_paint_exact_cell_geometry() {
        let mut model = TerminalModel::new(TerminalSize::new(4, 16).unwrap());
        model.process("a犬x\x1b[1;2H".as_bytes()).unwrap();
        let mut view = model.viewport();
        let palette = PaintPalette::from_theme(&Builtin::Dark2026.load().unwrap());
        let ctx = egui::Context::default();
        let origin = egui::pos2(20., 30.);
        let cell = egui::vec2(10., 18.);
        let want = Rect::from_min_size(origin + egui::vec2(10., 0.), egui::vec2(20.,18.));
        let run = |view: &Viewport, focused: bool| ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let font = FontId::monospace(13.);
                let mut cache=ContrastCache::default();
                let mut grid = GridPainter::new(ui.painter(), origin, cell, &font, palette,&mut cache);
                grid.row(0, view.row(0).unwrap(), 16, Some(0..1), focused);
                grid.cursor(view, 4, 16, focused);
            });
        });
        let focused = run(&view, true);
        assert!(focused.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect == want && r.fill == palette.terminal_cursor)));
        // The original normal glyph is overpainted by the accent glyph.
        assert!(focused.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "犬" && t.fallback_color == palette.terminal_cursor_bg)));
        let selected = Rect::from_min_size(origin, cell);
        assert!(focused.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect == selected && r.fill == palette.terminal_selection_for(palette.terminal_bg,true))));
        let inactive = run(&view, false);
        assert!(inactive.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect == want.shrink(0.5) && r.fill == Color32::TRANSPARENT && r.stroke.color == palette.terminal_cursor)));
        assert!(inactive.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect == selected && r.fill == palette.terminal_selection_for(palette.terminal_bg,false))));
        view.cursor = None;
        let hidden = run(&view, true);
        assert!(!hidden.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == palette.terminal_cursor || r.stroke.color == palette.terminal_cursor)));
    }
}
