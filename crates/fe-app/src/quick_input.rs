//! Source-derived Quick Input for the native workbench.
//! Code-OSS MIT reference: quickInput.css, quickInputController.ts,
//! quickInputDelegate.ts, keybindingLabel.css, Modern UI roundedCorners.css,
//! baseSizes.ts and workbench/browser/media/style.css. See docs/ui-contract.md.
//! Native shapes preserve real egui TextEdit/focus/click input; this is not a
//! browser container, a modal window, or a pretend command inventory.
use super::{theme_ui::QuickPalette, workbench_icons};
use eframe::egui::{self, Color32, FontId, Id, Pos2, Rect, Response, RichText, Sense, Stroke, Ui, Vec2};
use std::{hash::Hash, ops::Range};

const MAX_WIDTH: f32 = 600.;
const HEADER_INSET: f32 = 6.;
const INPUT_HEIGHT: f32 = 26.;
const HEADER_BOTTOM: f32 = 4.;
const ROW_HEIGHT: f32 = 22.;
const LIST_INSET: f32 = 6.;
const LIST_BOTTOM: f32 = 7.;
const ROW_INSET: f32 = 6.;
const POPUP_RADIUS: f32 = 8.;
const CONTROL_RADIUS: f32 = 4.;

fn bounds(screen: Rect) -> (Pos2, f32) {
    let w = (screen.width() * 0.62).clamp(1., MAX_WIDTH);
    (Pos2::new(screen.center().x - w / 2., screen.top() + 35.), w)
}

pub fn popup<R>(
    ctx: &egui::Context,
    palette: QuickPalette,
    body: impl FnOnce(&mut Ui) -> R,
) -> R {
    popup_with_id(ctx, Id::new("workbench-quick-input"), palette, body)
}

pub fn popup_with_id<R>(
    ctx: &egui::Context,
    id: Id,
    palette: QuickPalette,
    body: impl FnOnce(&mut Ui) -> R,
) -> R {
    let (position, width) = bounds(ctx.screen_rect());
    // CSS border is present only when widget.border is supplied.
    let stroke = if palette.border == Color32::TRANSPARENT {
        Stroke::NONE
    } else {
        Stroke::new(1., palette.border)
    };
    egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(position)
        .movable(false)
        .fade_in(false)
        .constrain(false)
        .default_width(width)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            egui::Frame::none()
                .fill(palette.surface)
                .stroke(stroke)
                .rounding(POPUP_RADIUS)
                .shadow(egui::epaint::Shadow {
                    offset: Vec2::ZERO,
                    blur: 20.,
                    spread: 0.,
                    color: Color32::from_black_alpha(38),
                })
                .show(ui, |ui| {
                    ui.set_width((width - 2. * stroke.width).max(1.));
                    ui.visuals_mut().override_text_color = Some(palette.foreground);
                    body(ui)
                })
                .inner
        })
        .inner
}

pub fn input(
    ui: &mut Ui,
    text: &mut String,
    hint: &str,
    palette: QuickPalette,
    focus: &mut bool,
) -> Response {
    input_with_id(ui, Id::new("quick-input-field"), text, hint, palette, focus, 4096)
}

pub fn input_with_id(
    ui: &mut Ui,
    id: Id,
    text: &mut String,
    hint: &str,
    palette: QuickPalette,
    focus: &mut bool,
    max_chars: usize,
) -> Response {
    ui.add_space(HEADER_INSET);
    let width = (ui.available_width() - 2. * HEADER_INSET).max(1.);
    let result = ui.horizontal(|ui| {
        ui.add_space(HEADER_INSET);
        ui.visuals_mut().text_cursor.stroke = Stroke::new(1., palette.input_fg);
        let background = ui.painter().add(egui::Shape::Noop);
        let mut response = ui.add_sized(
            [width, INPUT_HEIGHT],
            egui::TextEdit::singleline(text)
                .id(id)
                .char_limit(max_chars)
                .font(FontId::proportional(13.))
                .text_color(palette.input_fg)
                .hint_text(RichText::new(hint).color(palette.placeholder))
                .margin(egui::Margin::symmetric(6., 4.))
                .desired_width(width)
                .clip_text(true)
                .frame(false),
        );
        // egui 0.29 returns the text-only inner response rect, even when
        // a margin is allocated. Recover the real field box for background.
        response.rect = response.rect.expand2(Vec2::new(6., 4.));
        if std::mem::take(focus) {
            response.request_focus();
        }
        let edge = if response.has_focus() {
            palette.focus_border
        } else {
            palette.input_border
        };
        ui.painter().set(
            background,
            egui::Shape::rect_filled(response.rect, CONTROL_RADIUS, palette.input),
        );
        ui.painter().rect_stroke(response.rect, CONTROL_RADIUS, Stroke::new(1., edge));
        response
    }).inner;
    ui.add_space(HEADER_BOTTOM);
    result
}

/// The platform source caps the scrollable list both at 40% workbench height
/// and 20 logical rows. Keep 6 px outside the list rows and 7 px bottom.
pub fn list<R>(ui: &mut Ui, id: impl Hash, body: impl FnOnce(&mut Ui) -> R) -> R {
    let max_height = (ui.ctx().screen_rect().height() * 0.4).clamp(ROW_HEIGHT, 20. * ROW_HEIGHT);
    egui::Frame::none()
        .inner_margin(egui::Margin {
            left: LIST_INSET,
            right: LIST_INSET,
            top: 0.,
            bottom: LIST_BOTTOM,
        })
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(id)
                .max_height(max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    body(ui)
                })
                .inner
        })
        .inner
}

/// Same surface as list(), but virtualize very large symbol inventories.
pub fn virtual_list<R>(
    ui: &mut Ui,
    id: impl Hash,
    count: usize,
    reveal: Option<usize>,
    body: impl FnOnce(&mut Ui, Range<usize>) -> R,
) -> R {
    let height = (ui.ctx().screen_rect().height() * 0.4).clamp(ROW_HEIGHT, 20. * ROW_HEIGHT);
    egui::Frame::none()
        .inner_margin(egui::Margin { left: LIST_INSET, right: LIST_INSET, top: 0., bottom: LIST_BOTTOM })
        .show(ui, |ui| {
            let mut scroll = egui::ScrollArea::vertical()
                .id_salt(id)
                .max_height(height)
                .auto_shrink([false, true]);
            if let Some(row) = reveal {
                scroll = scroll.vertical_scroll_offset((row as f32 * ROW_HEIGHT - height / 2.).max(0.));
            }
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            scroll.show_rows(ui, ROW_HEIGHT, count, body).inner
        })
        .inner
}

pub struct Row<'a> {
    pub label: &'a str,
    pub detail: &'a str,
    /// Empty icon name reserves an aligned icon slot without painting.
    pub icon: Option<&'a str>,
    pub icon_color: Option<Color32>,
    pub file: Option<(&'a str, super::theme_ui::PaintPalette)>,
    pub shortcut: &'a str,
    /// Original UTF-8 match ranges returned by the real file/command matcher.
    pub matches: &'a [Range<usize>],
}
impl<'a> Row<'a> {
    pub fn plain(label: &'a str) -> Self {
        Self { label, detail: "", icon: None, icon_color: None, file: None, shortcut: "", matches: &[] }
    }
}

/// Render one full-width, 22 logical-pixel result. The native accessible
/// response remains a clickable selected item even though we paint it
/// ourselves. Shortcuts are real bindings supplied by the command resolver.
pub fn row(ui: &mut Ui, data: Row<'_>, p: QuickPalette, selected: bool) -> Response {
    row_with_detail_matches(ui, data, p, selected, &[])
}

/// File providers can keep both basename and directory fuzzy match spans
/// directly from their ranked worker result, without UI-thread rescoring.
pub fn row_with_detail_matches(
    ui: &mut Ui,
    data: Row<'_>,
    p: QuickPalette,
    selected: bool,
    detail_matches: &[Range<usize>],
) -> Response {
    let width = ui.available_width().max(1.);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, ROW_HEIGHT), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(
        egui::WidgetType::SelectableLabel,
        true,
        selected,
        data.label,
    ));
    let row_surface = if selected { p.active } else if response.hovered() { p.hover } else { p.surface };
    if selected || response.hovered() {
        ui.painter().rect_filled(rect, CONTROL_RADIUS, row_surface);
    }
    let mut x = rect.left() + ROW_INSET;
    let foreground = if selected { p.active_fg } else { p.foreground };
    let highlight = if selected { p.active_highlight } else { p.highlight };
    if let Some((filename, palette)) = data.file {
        super::chrome::seti::paint(ui, Pos2::new(x + 8., rect.center().y), filename, palette);
        x += 22.;
    } else if let Some(icon) = data.icon {
        if !icon.is_empty() {
            workbench_icons::paint(
                ui,
                Pos2::new(x + 8., rect.center().y),
                icon,
                16.,
                if selected { p.active_icon } else { data.icon_color.unwrap_or(p.foreground) },
            );
        }
        x += 22.;
    }
    let keys = key_pieces(data.shortcut);
    let key_font = FontId::proportional(11.);
    let key_galleys: Vec<_> = keys.iter().map(|(label, gap)| {
        let g = ui.painter().layout_no_wrap((*label).into(), key_font.clone(), p.key_fg);
        let w = (g.size().x + 12.).max(12.);
        (g, w, *gap)
    }).collect();
    let key_width = key_galleys.iter().map(|(_, w, gap)| w + gap).sum::<f32>();
    // Source reserves an extra 8px right of keybinding labels.
    let label_right = if keys.is_empty() { rect.right() - ROW_INSET } else {
        rect.right() - ROW_INSET - 8. - key_width - 6.
    };
    let mut job = egui::text::LayoutJob::default();
    let base = egui::TextFormat { font_id: FontId::proportional(13.), color: foreground, ..Default::default() };
    let match_format = egui::TextFormat { color: highlight, ..base.clone() };
    append_highlighted(&mut job, data.label, data.matches, 0., base, match_format);
    if !data.detail.is_empty() {
        let detail = egui::TextFormat {
            font_id: FontId::proportional(11.),
            color: if selected { p.active_fg } else { p.dim },
            ..Default::default()
        };
        let matched = egui::TextFormat { color: highlight, ..detail.clone() };
        append_highlighted(&mut job, data.detail, detail_matches, 6., detail, matched);
    }
    job.wrap.max_width = (label_right - x).max(1.);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(job);
    let clip = Rect::from_min_max(
        Pos2::new(x, rect.top()),
        Pos2::new(label_right.max(x), rect.bottom()),
    ).intersect(ui.clip_rect());
    ui.painter().with_clip_rect(clip).galley(
        Pos2::new(x, rect.center().y - galley.size().y * 0.5),
        galley,
        foreground,
    );
    let mut x = rect.right() - ROW_INSET - 8. - key_width;
    let key_painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    for (galley, width, gap) in key_galleys {
        x += gap;
        let r = Rect::from_min_size(Pos2::new(x, rect.center().y - 9.), Vec2::new(width, 18.));
        let key_fill = super::theme_ui::css_over(p.key_bg, row_surface);
        let key_border = super::theme_ui::css_over(p.key_border, key_fill);
        let key_bottom = super::theme_ui::css_over(p.key_bottom, key_fill);
        key_painter.rect(r, 3., key_fill, Stroke::new(1., key_border));
        key_painter.line_segment(
            [Pos2::new(r.left()+3., r.bottom()-0.5), Pos2::new(r.right()-3., r.bottom()-0.5)],
            Stroke::new(1., key_bottom),
        );
        key_painter.galley(r.center() - galley.size() * 0.5, galley, p.key_fg);
        x += width;
    }
    response
}

/// Ranges are byte offsets in the original displayed UTF-8 text. Ignore
/// malformed/overlapping ranges rather than letting an invalid provider
/// response panic or slice a multibyte grapheme.
fn append_highlighted(
    job: &mut egui::text::LayoutJob,
    text: &str,
    ranges: &[Range<usize>],
    mut gap: f32,
    normal: egui::TextFormat,
    highlighted: egui::TextFormat,
) {
    let mut at = 0;
    for span in ranges {
        if span.start < at || span.end <= span.start || text.get(span.clone()).is_none() {
            continue;
        }
        if span.start > at {
            job.append(&text[at..span.start], std::mem::take(&mut gap), normal.clone());
        }
        job.append(&text[span.clone()], std::mem::take(&mut gap), highlighted.clone());
        at = span.end;
    }
    if at < text.len() {
        job.append(&text[at..], gap, normal);
    }
}

// Display strings already resolved by the platform bindings. Preserve chords;
// split modifier glyphs rather than simulating guessed shortcuts.
fn key_pieces(binding: &str) -> Vec<(&str, f32)> {
    let mut items = Vec::new();
    for chord in binding.split_whitespace() {
        let chord_gap = if items.is_empty() { 0. } else { 6. };
        let before = items.len();
        let mut start = 0;
        for (i, ch) in chord.char_indices() {
            if "⌃⇧⌥⌘".contains(ch) {
                let end = i + ch.len_utf8();
                items.push((&chord[i..end], if items.len() == before { chord_gap } else { 4. }));
                start = end;
            } else {
                break;
            }
        }
        if start > 0 {
            if start < chord.len() {
                items.push((&chord[start..], 4.));
            }
        } else {
            for key in chord.split('+').filter(|k| !k.is_empty()) {
                items.push((key, if items.len() == before { chord_gap } else { 4. }));
            }
            if chord.ends_with('+') {
                items.push(("+", if items.len() == before { chord_gap } else { 4. }));
            }
        }
    }
    items
}

pub fn placeholder(mode: &str) -> &'static str {
    match mode {
        "commands" => "Type the name of a command to run.",
        "symbols" => "Type the name of a symbol to go to.",
        "line" => "Type a line number and optional column to go to.",
        _ => "Search files by name (append : to go to line)",
    }
}

pub fn empty(ui: &mut Ui, text: &str, p: QuickPalette) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), ROW_HEIGHT),
        Sense::hover(),
    );
    let mut job = egui::text::LayoutJob::simple(
        text.to_owned(),
        FontId::proportional(13.),
        p.dim,
        (rect.width() - 2. * ROW_INSET).max(1.),
    );
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(job);
    ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())).galley(
        Pos2::new(rect.left() + ROW_INSET, rect.center().y - galley.size().y * 0.5),
        galley,
        p.dim,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme_ui::{Builtin, PaintPalette};

    #[test]
    fn source_dark_2026_tokens_and_actual_headless_overlay_geometry() {
        let p = PaintPalette::from_theme(&Builtin::Dark2026.load().unwrap()).quick;
        assert_eq!(p.surface, Color32::from_rgb(0x20, 0x21, 0x22));
        assert_eq!(p.input, Color32::from_rgb(0x19, 0x1a, 0x1b));
        assert_eq!(p.active, Color32::from_rgb(0x29, 0x7a, 0xa0));
        assert_eq!(p.active_fg, Color32::WHITE);
        let ctx = egui::Context::default();
        workbench_icons::install(&ctx, egui::FontDefinitions::default());
        let mut r = None;
        let mut q = String::new();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1200., 800.));
        let frame = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        let run = |ctx: &egui::Context, r: &mut Option<(Rect, Rect)>, q: &mut String| {
            popup(ctx, p, |ui| {
                let field = input(ui, q, placeholder("files"), p, &mut true);
                let item = list(ui, "fixture-results", |ui| {
                    row(ui, Row { label: "main.rs", detail: "src", icon: Some("file-code"), icon_color: None, file: None, shortcut: "⌘P", matches: std::slice::from_ref(&(0..4)) }, p, true)
                });
                *r = Some((field.rect, item.rect));
            });
        };
        let _ = ctx.run(frame.clone(), |ctx| run(ctx, &mut r, &mut q));
        let out = ctx.run(frame, |ctx| run(ctx, &mut r, &mut q));
        let (field, item) = r.unwrap();
        // Outer width 600 and screen-center x 600; border + 6 inset.
        assert!((field.left() - 307.).abs() <= 1., "{field:?}");
        assert!((field.width() - 586.).abs() <= 1., "{field:?}");
        assert!((field.height() - INPUT_HEIGHT).abs() <= 1., "{field:?}");
        assert!((item.height() - ROW_HEIGHT).abs() <= 1., "{item:?}");
        assert!(item.width() > 570., "{item:?}");
        assert!(item.top() >= field.bottom());
        fn contains(shape: &egui::Shape, color: Color32, width: f32) -> bool {
            match shape {
                egui::Shape::Rect(r) => r.fill == color && r.rect.width() >= width,
                egui::Shape::Vec(shapes) => shapes.iter().any(|s| contains(s, color, width)),
                _ => false,
            }
        }
        assert!(out.shapes.iter().any(|s| contains(&s.shape, p.surface, 598.)));
        assert!(out.shapes.iter().any(|s| contains(&s.shape, p.input, 580.)));
        assert!(out.shapes.iter().any(|s| contains(&s.shape, p.active, 570.)));
    }

    #[test]
    fn actual_file_match_highlight_preserves_both_utf8_label_and_parent_spans() {
        let normal = egui::TextFormat { color: Color32::GRAY, ..Default::default() };
        let highlight = egui::TextFormat { color: Color32::LIGHT_BLUE, ..normal.clone() };
        let mut job = egui::text::LayoutJob::default();
        append_highlighted(&mut job, "🦀main.rs", &[1..3, 4..8], 0., normal.clone(), highlight.clone());
        append_highlighted(&mut job, "src/éx", std::slice::from_ref(&(4..6)), 6., normal.clone(), highlight.clone());
        let emphasized: Vec<_> = job.sections.iter()
            .filter(|section| section.format.color == highlight.color)
            .map(|section| &job.text[section.byte_range.clone()])
            .collect();
        assert_eq!(emphasized, ["main", "é"]);
        assert_eq!(job.text, "🦀main.rssrc/éx");
        assert_eq!(job.sections.iter().filter(|s| s.leading_space == 6.).count(), 1);
    }

    #[test]
    fn real_keycaps_preserve_mac_modifiers_and_chords() {
        assert_eq!(key_pieces("⌘K ⌘S"), vec![("⌘",0.),("K",4.),("⌘",6.),("S",4.)]);
        assert_eq!(key_pieces("Ctrl+Shift+P"), vec![("Ctrl",0.),("Shift",4.),("P",4.)]);
        assert_eq!(key_pieces("F1"), vec![("F1",0.)]);
        assert!(key_pieces("").is_empty());
    }
}
