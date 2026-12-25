//! Paint resolved upstream TextMate scope colors over an exact UTF-8 fragment.
//! Unsupported/uncovered spans remain normal editor text: rendering must never
//! drop characters or use an old grammar response against an updated buffer.
use crate::{textmate_ui::StyledHighlight, theme_ui};
use eframe::egui::{self, text::LayoutJob, Color32, FontId, TextFormat};

pub fn job(
    source: &str,
    start: usize,
    hit: &StyledHighlight,
    font: FontId,
    plain: Color32,
    line_height: Option<f32>,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    let ordinary = || {
        let mut f = TextFormat::simple(font.clone(), plain);
        f.line_height = line_height;
        f
    };
    let end = start.saturating_add(source.len());
    let first = hit.tokens.partition_point(|x| x.range.end <= start);
    let mut cursor = 0;
    for token in &hit.tokens[first..] {
        if token.range.start >= end {
            break;
        }
        let a = token.range.start.max(start) - start;
        let b = token.range.end.min(end) - start;
        if b <= a || a < cursor || !source.is_char_boundary(a) || !source.is_char_boundary(b) {
            continue;
        }
        if cursor < a {
            job.append(&source[cursor..a], 0., ordinary());
        }
        let style = token.style;
        let mut f = ordinary();
        if let Some(color) = style.foreground {
            f.color = theme_ui::color(color);
        }
        if let Some(color) = style.background {
            f.background = theme_ui::color(color);
        }
        f.italics = style.italic == Some(true);
        if style.underline == Some(true) {
            f.underline = egui::Stroke::new(1., f.color);
        }
        if style.strikethrough == Some(true) {
            f.strikethrough = egui::Stroke::new(1., f.color);
        }
        job.append(&source[a..b], 0., f);
        cursor = b;
    }
    if cursor < source.len() || job.sections.is_empty() {
        job.append(&source[cursor..], 0., ordinary());
    }
    job
}
