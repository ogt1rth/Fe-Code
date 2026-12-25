//! Adapted visual decisions from the pinned Code-OSS whitespace and
//! indentGuides view parts (Microsoft, MIT; docs/parity/CODE-OSS-LICENSE.txt).
//! Real glyph positions and selected document offsets, not painted placeholders.
use eframe::egui::{self, Color32, Pos2, Stroke};
use fe_settings::RenderWhitespace;
use std::ops::Range;
pub struct Decoration<'a> {
    pub mode: RenderWhitespace,
    pub selection: Range<usize>,
    pub base: usize,
    pub prefix: bool,
    pub suffix: bool,
    pub tab: usize,
    pub guides: bool,
    pub color: Color32,
    pub guide: Color32,
    pub glyphs: &'a [egui::epaint::text::Glyph],
    pub origin: Pos2,
    pub y: Range<f32>,
}
pub fn paint(p: &egui::Painter, d: Decoration<'_>) {
    if d.glyphs.is_empty() || d.y.end <= p.clip_rect().top() || d.y.start >= p.clip_rect().bottom()
    {
        return;
    }
    let ws = |c: char| matches!(c, ' ' | '\t');
    let clip = p.clip_rect();
    let g = d.glyphs;
    let tab = d.tab.max(1);
    let usable_selection = d.selection.start < d.selection.end
        && d.selection.start < d.base.saturating_add(g.len())
        && d.selection.end > d.base;
    let guides_only = d.mode == RenderWhitespace::None
        || (d.mode == RenderWhitespace::Selection && !usable_selection)
        || (d.mode == RenderWhitespace::Trailing && !d.suffix);
    if guides_only && (!d.guides || !d.prefix || !ws(g[0].chr)) {
        return;
    }

    let start = g.partition_point(|x| d.origin.x + x.pos.x + x.advance_width < clip.left());
    let end = g
        .partition_point(|x| d.origin.x + x.pos.x <= clip.right())
        .min(start + 2048);
    if start >= end {
        return;
    }
    let trailing = if d.mode == RenderWhitespace::Trailing && d.suffix {
        g.iter().rposition(|ch| !ws(ch.chr)).map_or(0, |i| i + 1)
    } else {
        usize::MAX
    };
    let mut indent = d.prefix;
    let mut col: usize = 0;
    for (i, x) in g.iter().take(end).enumerate() {
        if !ws(x.chr) {
            if guides_only {
                break;
            }
            indent = false;
            if i < start {
                continue;
            }
        }
        let left = d.origin.x + x.pos.x;
        let right = left + x.advance_width;
        if indent {
            let next = if x.chr == '\t' {
                col + tab - col % tab
            } else {
                col + 1
            };
            if d.guides && col.is_multiple_of(tab) && i >= start {
                p.line_segment(
                    [egui::pos2(left, d.y.start), egui::pos2(left, d.y.end)],
                    Stroke::new(1., d.guide),
                );
            }
            col = next;
        }
        if i < start || !ws(x.chr) {
            continue;
        }
        let should = match d.mode {
            RenderWhitespace::None => false,
            RenderWhitespace::All => true,
            RenderWhitespace::Selection => d.selection.contains(&(d.base + i)),
            RenderWhitespace::Trailing => i >= trailing,
            RenderWhitespace::Boundary => {
                x.chr == '\t'
                    || indent
                    || (d.suffix && i + 1 == g.len())
                    || (i > 0 && g[i - 1].chr == ' ')
                    || g.get(i + 1).is_some_and(|c| c.chr == ' ')
            }
        };
        if !should {
            continue;
        }
        let y = (d.y.end + d.y.start) * 0.5;
        if x.chr == ' ' {
            p.circle_filled(egui::pos2((left + right) * 0.5, y), 0.85, d.color);
        } else if right - left >= 3. {
            let l = left + 1.;
            let r = right - 1.;
            let pen = Stroke::new(1., d.color);
            p.line_segment([egui::pos2(l, y), egui::pos2(r, y)], pen);
            p.line_segment([egui::pos2(r - 2., y - 2.), egui::pos2(r, y)], pen);
            p.line_segment([egui::pos2(r - 2., y + 2.), egui::pos2(r, y)], pen);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_and_trailing_space_marks_are_matched_to_real_glyphs() {
        fn inspect(mode: RenderWhitespace, selection: Range<usize>) -> (usize, usize) {
            let ctx = egui::Context::default();
            let ink = Color32::from_rgb(11, 90, 174);
            let guideline = Color32::from_rgb(189, 99, 74);
            let out = ctx.run(Default::default(), |c| {
                egui::CentralPanel::default()
                    .show(c, |ui| {
                        let at = ui.min_rect().min;
                        let g = ui.fonts(|f| {
                            f.layout_no_wrap(
                                "    one two  ".into(),
                                egui::FontId::monospace(12.),
                                Color32::WHITE,
                            )
                        });
                        paint(
                            ui.painter(),
                            Decoration {
                                mode,
                                selection: selection.clone(),
                                base: 7,
                                prefix: true,
                                suffix: true,
                                tab: 4,
                                guides: true,
                                color: ink,
                                guide: guideline,
                                glyphs: &g.rows[0].glyphs,
                                origin: at,
                                y: at.y..at.y + 18.,
                            },
                        );
                    })
                    .inner
            });
            let dots = out
                .shapes
                .iter()
                .filter(|s| matches!(&s.shape,egui::Shape::Circle(c) if c.fill==ink))
                .count();
            let lines=out.shapes.iter().filter(|s|matches!(&s.shape,egui::Shape::LineSegment{stroke,..} if stroke.color==egui::epaint::ColorMode::Solid(guideline))).count();
            (dots, lines)
        }
        assert_eq!(inspect(RenderWhitespace::None, 0..0), (0, 1));
        assert_eq!(inspect(RenderWhitespace::All, 0..0), (7, 1));
        assert_eq!(inspect(RenderWhitespace::Selection, 8..10), (2, 1));
        assert_eq!(inspect(RenderWhitespace::Trailing, 0..0), (2, 1));
        assert_eq!(inspect(RenderWhitespace::Boundary, 0..0), (6, 1));
    }
}
