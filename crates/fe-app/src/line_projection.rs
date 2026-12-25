//! Display-only projection for native contiguous text layout.
//!
//! Egui/epaint 0.29.1 makes '\n' a paragraph break but treats '\r' as
//! an invisible scalar (epaint text_layout.rs and font.rs). The source
//! model supports LF, CRLF and bare CR without changing loaded bytes.
//! Lay out lone CR as LF at exactly the same byte and scalar offset,
//! preserving CRLF pairs. No document, clipboard, style, or selection
//! coordinates are rewritten.
//!
//! TextEdit 0.29.1's Copy/Cut implementation selects from raw
//! TextBuffer::as_str (widgets/text_edit/builder.rs), not the projected
//! galley. Its galley-based hit testing/paragraph motions use scalar
//! indices. Do not use a display Galley's text as raw saved or copied
//! content in workbench code outside that editor widget.

use eframe::egui::text::LayoutJob;

#[inline]
fn has_lone_cr(source: &str) -> bool {
    source
        .match_indices('\r')
        .any(|(at, _)| source.as_bytes().get(at + 1) != Some(&b'\n'))
}

/// Project a raw-source layout job after its syntax/style sections have
/// already been assembled. Each changed byte is ASCII CR -> LF, so UTF-8
/// validity, length, scalar offsets and all section/style ranges are
/// unchanged. The backing allocation is reused when projection is needed;
/// a normal LF/CRLF job is untouched. Returns whether a change was made.
pub fn project_job(job: &mut LayoutJob) -> bool {
    if !has_lone_cr(&job.text) {
        return false;
    }
    let mut bytes = std::mem::take(&mut job.text).into_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\r' && bytes.get(index + 1) != Some(&b'\n') {
            bytes[index] = b'\n';
        }
        index += 1;
    }
    // Reuse the owned allocation. Only an ASCII byte was replaced with
    // another ASCII byte; a valid UTF-8 string cannot become invalid.
    job.text = String::from_utf8(bytes).expect("ASCII EOL projection preserves UTF-8");
    true
}

/// Exact comparison between original source and a cached display projection.
/// Compare unchanged spans directly and inspect only CR positions; do not
/// allocate a fresh projected source on every idle paint. Raw equality is
/// only a successful hit when no lone CR still requires projection.
pub fn matches_display(source: &str, display: &str) -> bool {
    if source.len() != display.len() {
        return false;
    }
    if source == display {
        return !has_lone_cr(source);
    }
    let raw = source.as_bytes();
    let shown = display.as_bytes();
    let mut start = 0;
    for (at, _) in source.match_indices('\r') {
        if raw.get(at + 1) == Some(&b'\n') {
            continue;
        }
        if raw[start..at] != shown[start..at] || shown[at] != b'\n' {
            return false;
        }
        start = at + 1;
    }
    raw[start..] == shown[start..]
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{
        self, Color32, Context, Event, FontId, Id, RawInput, TextFormat,
    };

    fn job(text: &str) -> LayoutJob {
        LayoutJob::simple(
            text.to_owned(),
            FontId::monospace(14.),
            Color32::WHITE,
            10000.,
        )
    }

    #[test]
    fn only_lone_cr_projects_with_exact_unicode_offsets_and_formats() {
        let source = "é\r\n🐈\rlast\r\r\ntail\r";
        let projected = "é\r\n🐈\nlast\n\r\ntail\n";
        let mut styled = LayoutJob::default();
        let mut first = TextFormat::simple(FontId::monospace(14.), Color32::RED);
        first.italics = true;
        let mut second = TextFormat::simple(FontId::monospace(16.), Color32::BLUE);
        second.underline = egui::Stroke::new(1.25, Color32::BLUE);
        // Intentionally split a CRLF across style sections. Projection
        // examines the complete source, not per-section context.
        styled.append("é\r", 2., first.clone());
        styled.append("\n🐈\r", 1., second.clone());
        styled.append("last\r\r", 0., first);
        styled.append("\ntail\r", 0., second);
        assert_eq!(styled.text, source);
        let sections = styled.sections.clone();
        let ptr = styled.text.as_ptr();
        let capacity = styled.text.capacity();

        assert!(project_job(&mut styled));
        assert_eq!(styled.text, projected);
        assert_eq!(styled.text.as_ptr(), ptr);
        assert_eq!(styled.text.capacity(), capacity);
        assert_eq!(styled.sections, sections);
        assert_eq!(source.len(), styled.text.len());
        assert_eq!(source.chars().count(), styled.text.chars().count());
        for ((a, from), (b, to)) in source.char_indices().zip(styled.text.char_indices()) {
            assert_eq!(a,b);
            assert!(from == to || (from == '\r' && to == '\n'));
        }
        assert!(matches_display(source, &styled.text));
        assert!(!project_job(&mut styled), "idempotent projection");
    }

    #[test]
    fn unchanged_lf_crlf_jobs_are_untouched_and_cache_never_matches_wrong_source() {
        for source in ["", "plain text", "é\n🦀\n", "a\r\nb\r\n"] {
            let mut original = job(source);
            let ptr = original.text.as_ptr();
            let sections = original.sections.clone();
            assert!(!project_job(&mut original));
            assert_eq!(original.text, source);
            assert_eq!(original.text.as_ptr(), ptr);
            assert_eq!(original.sections, sections);
            assert!(matches_display(source, &original.text));
        }
        assert!(matches_display("\r\r\n\ra\r", "\n\r\n\na\n"));
        assert!(!matches_display("a\rb", "a\rb"));
        assert!(!matches_display("a\rb", "x\nb"));
        assert!(!matches_display("a\rb", "a\nx"));
        assert!(!matches_display("a\r\nb", "a\n\nb"));
        assert!(!matches_display("a\r\nb", "a\nb"));
        assert!(!matches_display("abc", "abx"));
        assert!(!matches_display("é\r", "ê\n"));
    }

    #[test]
    fn projected_galley_has_real_logical_line_boundaries_at_original_scalars() {
        use egui::epaint::text::cursor::PCursor;
        let source = "α\rb\r\n🦀\rc";
        let ctx = Context::default();
        let _ = ctx.run(RawInput::default(), |c| {
            egui::CentralPanel::default().show(c, |ui| {
                let mut layout = job(source);
                assert!(project_job(&mut layout));
                let galley = ui.fonts(|fonts| fonts.layout_job(layout));
                assert_eq!(galley.job.text, "α\nb\r\n🦀\nc");
                assert_eq!(galley.rows.len(), 4);
                for (paragraph, scalar) in [0, 2, 5, 7].into_iter().enumerate() {
                    let cursor = galley.from_pcursor(PCursor {
                        paragraph,
                        offset: 0,
                        prefer_next_row: true,
                    });
                    assert_eq!(cursor.ccursor.index, scalar);
                    assert_eq!(cursor.pcursor.paragraph, paragraph);
                    assert_eq!(
                        galley.from_ccursor(egui::text::CCursor::new(scalar)).pcursor.paragraph,
                        paragraph
                    );
                }
                assert_eq!(galley.end().ccursor.index, source.chars().count());
                assert!(matches_display(source, &galley.job.text));
            });
        });
    }

    #[test]
    fn actual_textedit_copy_cut_and_paste_keep_original_eol_bytes() {
        // Only use a synthetic in-memory TextBuffer and synthetic egui input.
        // Clipboard output is inspected in FullOutput, not system clipboard.
        let original = "é\r🦀\r\nlast\r";
        let wanted_display = "é\n🦀\r\nlast\n";
        let mut raw = original.to_owned();
        let ctx = Context::default();
        let id = Id::new("line-projection-test");
        let frame = |raw: &mut String, events: Vec<Event>, select_all: bool| {
            ctx.run(RawInput { events, ..Default::default() }, |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    c.memory_mut(|m| m.request_focus(id));
                    if select_all {
                        let mut state = egui::TextEdit::load_state(c, id).unwrap_or_default();
                        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(raw.chars().count()),
                        )));
                        egui::TextEdit::store_state(c, id, state);
                    }
                    let mut layouter = |ui: &egui::Ui, source: &str, width: f32| {
                        let mut job = LayoutJob::simple(
                            source.to_owned(),
                            FontId::monospace(14.),
                            Color32::WHITE,
                            width,
                        );
                        project_job(&mut job);
                        ui.fonts(|fonts| fonts.layout_job(job))
                    };
                    let result = egui::TextEdit::multiline(&mut *raw)
                        .id(id)
                        .layouter(&mut layouter)
                        .show(ui);
                    assert!(matches_display(raw, &result.galley.job.text));
                    assert!(result.response.has_focus());
                    if !raw.is_empty() {
                        assert_eq!(result.galley.job.text, wanted_display);
                        assert_eq!(result.galley.end().ccursor.index, raw.chars().count());
                    }
                });
            })
        };

        let _ = frame(&mut raw, vec![], false);
        assert_eq!(raw, original);
        let copied = frame(&mut raw, vec![Event::Copy], true);
        assert_eq!(copied.platform_output.copied_text, original);
        assert_eq!(raw, original);

        let cut = frame(&mut raw, vec![Event::Cut], true);
        assert_eq!(cut.platform_output.copied_text, original);
        assert!(raw.is_empty());

        // The TextEdit itself passes original clipboard bytes through;
        // Fe Code's WidgetEdit separately normalizes intentionally inserted
        // EOLs according to model preference (not layout projection).
        let _ = frame(&mut raw, vec![Event::Paste(original.into())], false);
        assert_eq!(raw, original);
    }
}
