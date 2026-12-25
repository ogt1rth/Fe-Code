use eframe::egui::{self, FontId, TextFormat};
use fe_syntax::{Highlighter, Language};
use std::sync::Arc;
/// Retains the last native layout. Cursor blink/repaint never rebuilds a
/// complete syntax layout when source, font scale and wrap width are unchanged.
#[derive(Default)]
pub struct LayoutCache {
    syntax: Highlighter,
    // Bare-CR source is the only case where galley text is not canonical.
    // Retain the small input then: two byte-distinct files may display alike
    // but use different real language grammar/token input.
    projection_source: Option<Box<str>>,
    external_key: Option<(u64, u64, String)>,
    tab_size: u8,
    last: Option<CachedLayout>,
}
struct CachedLayout {
    language: Language,
    wrap_width: f32,
    scale: f32,
    font: FontId,
    line_height: f32,
    galley: Arc<egui::Galley>,
}
impl LayoutCache {
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)] // compatibility fixture for the default font
    pub fn layout(
        &mut self,
        ui: &egui::Ui,
        lang: Language,
        s: &str,
        width: f32,
        fontsize: f32,
        line_height: f32,
        tab_size: u8,
        external: Option<(u64, u64, &crate::textmate_ui::StyledHighlight)>,
    ) -> Arc<egui::Galley> {
        self.layout_with_font(ui,lang,s,width,FontId::monospace(fontsize),line_height,tab_size,external)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn layout_with_font(
        &mut self, ui: &egui::Ui, lang: Language, s: &str, width: f32, font: FontId,
        line_height: f32, tab_size: u8,
        external: Option<(u64, u64, &crate::textmate_ui::StyledHighlight)>,
    ) -> Arc<egui::Galley> {
        let external = external.filter(|(_, _, v)| v.matches_text(s));
        let same = match (&self.external_key, &external) {
            (None, None) => true,
            (Some((id, revision, language)), Some((t, e, h))) => {
                id == t && revision == e && language == &h.language
            }
            _ => false,
        };
        let scale = ui.ctx().pixels_per_point();
        if let Some(last) = &self.last {
            if same
                && last.language == lang
                && last.wrap_width == width
                && last.scale == scale
                && last.font == font
                && last.line_height == line_height
                && self.tab_size == tab_size
                && self
                    .projection_source
                    .as_deref()
                    .unwrap_or(&last.galley.job.text)
                    == s
            {
                return last.galley.clone();
            }
        }
        self.external_key = external.map(|(t, e, h)| (t, e, h.language.clone()));
        let mut j = egui::text::LayoutJob::default();
        j.wrap.max_width = width;
        let palette = super::chrome::paint_palette(ui.ctx());
        if let Some((_, _, hit)) = external {
            j = crate::grammar_paint::job(
                s,
                0,
                hit,
                font.clone(),
                palette.editor_fg,
                Some(line_height),
            );
            j.wrap.max_width = width;
        } else {
            for tok in self.syntax.highlight(lang, s) {
                let col = palette.syntax.color(tok.kind);
                let mut fmt = TextFormat::simple(font.clone(), col);
                fmt.line_height = Some(line_height);
                j.append(&s[tok.range.clone()], 0., fmt);
            }
        }
        if j.sections.is_empty() {
            // Empty editors (and defensively an unavailable syntax stream)
            // still need a real configured-height first paragraph for IME,
            // cursor, scroll and line-number geometry.
            let mut format = TextFormat::simple(font.clone(), palette.editor_fg);
            format.line_height = Some(line_height);
            j.append(s, 0., format);
        }
        self.tab_size = tab_size;
        j.tab_width_overrides = crate::tab_geometry::widths(s, tab_size);
        self.projection_source = crate::line_projection::project_job(&mut j).then(|| s.into());
        let g = ui.fonts(|f| f.layout_job(j));
        self.last = Some(CachedLayout {
            language: lang,
            wrap_width: width,
            scale,
            font,
            line_height,
            galley: g.clone(),
        });
        g
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_layout_cache_height_and_empty_mixed_eol_rows() {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(1.5);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut cache = LayoutCache::default();
                let mut prefs = fe_settings::Settings {
                    font_size: 14.,
                    ..Default::default()
                };
                let initial = prefs.native_line_height(ui.ctx().pixels_per_point());
                let source = "a\r\nb\r\nc\r";
                let font_size = prefs.font_size;
                let layout = |cache: &mut LayoutCache, height| {
                    cache.layout(
                        ui,
                        Language::Plain,
                        source,
                        f32::INFINITY,
                        font_size,
                        height,
                        4,
                        None,
                    )
                };
                let first = layout(&mut cache, initial);
                assert_eq!(first.rows.len(), 4);
                assert!(first
                    .rows
                    .iter()
                    .all(|row| (row.rect.height() - initial).abs() < 0.001));
                assert!(Arc::ptr_eq(&first, &layout(&mut cache, initial)));
                prefs.line_height = 24.;
                let configured = prefs.native_line_height(ui.ctx().pixels_per_point());
                let resized = layout(&mut cache, configured);
                assert!(!Arc::ptr_eq(&first, &resized));
                assert!(resized
                    .rows
                    .iter()
                    .all(|row| (row.rect.height() - 24.).abs() < 0.001));
                assert_eq!(resized.rows[3].rect.top(), 72.);
                assert!(Arc::ptr_eq(&resized, &layout(&mut cache, configured)));
                let empty = cache.layout(
                    ui,
                    Language::Plain,
                    "",
                    f32::INFINITY,
                    prefs.font_size,
                    configured,
                    4,
                    None,
                );
                assert_eq!(empty.rows.len(), 1);
                assert!((empty.rows[0].rect.height() - 24.).abs() < 0.001);
            });
        });
    }
}
