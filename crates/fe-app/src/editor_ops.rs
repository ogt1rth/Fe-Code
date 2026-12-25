//! Shared selection and validated editor-side action application.
use super::*;
pub fn selection(c: &egui::Context, t: &Tab) -> (usize, usize) {
    let range = raw_selection(c, t);
    if t.model.is_virtualized() {
        range
    } else {
        small_input::snap_selection_with_mirror(&t.model.doc, &t.model.text, range)
    }
}
/// The raw widget endpoints are needed only for repairing a native cursor
/// inside CRLF; semantic commands always use the normalized selection.
pub fn raw_selection(c: &egui::Context, t: &Tab) -> (usize, usize) {
    if let Some(v) = &t.viewport {
        return v.endpoints(&t.model.doc);
    }
    egui::TextEdit::load_state(c, egui::Id::new(("editor", t.id)))
        .and_then(|s| s.cursor.char_range())
        .map(|r| (r.secondary.index, r.primary.index))
        .unwrap_or((0, 0))
}
/// Convert the explicitly selected active view's scalar caret to a checked
/// byte coordinate. Group renderers never consult detached legacy viewport
/// or stale TextEdit widget state for outgoing language requests.
pub fn language_input_at(t: &Tab, head: usize) -> Option<(&Path, &fe_buffer::Document, usize)> {
    let doc = &t.model.doc;
    let byte = doc.char_to_byte(head).ok()?;
    doc.byte_to_position(byte).ok()?;
    Some((t.path.as_deref()?, doc, byte))
}
impl App {
    pub fn apply_language(&mut self, c: &egui::Context, action: language_panel::PanelAction) {
        let index = match self.checked_focused_copy() {
            Ok(Some(i)) => i,
            Ok(None) => return,
            Err(reason) => {
                self.status = reason;
                return;
            }
        };
        if self.small_ime.active() || self.active_virtual_composing() {
            self.status =
                "Finish the current input composition before applying a language suggestion."
                    .into();
            return;
        }
        let before = self
            .select
            .unwrap_or_else(|| self.active_input_selection(c, false));
        let tab = &mut self.tabs[index];
        let Some((path, doc, caret)) = language_input_at(tab, before.1) else {
            return;
        };
        if !action.is_current(path, doc, caret) {
            self.status = "Language suggestion no longer matches this editor.".into();
            return;
        }
        let copy = tab.id;
        let before_revision = tab.model.doc.revision();
        let reviewed_head=match &action.kind{language_panel::PanelActionKind::ReviewedEdit{caret_after,..}=>Some(*caret_after),_=>None};
        let result = match action.kind {
            language_panel::PanelActionKind::Navigate { range } => {
                let doc = &tab.model.doc;
                if range.start > range.end
                    || doc.byte_to_position(range.start).is_err()
                    || doc.byte_to_position(range.end).is_err()
                {
                    None
                } else {
                    doc.byte_to_char(range.start)
                        .ok()
                        .zip(doc.byte_to_char(range.end).ok())
                }
            }
            language_panel::PanelActionKind::Edit { range, text } | language_panel::PanelActionKind::ReviewedEdit{range,text,..}=> {
                let doc = &mut tab.model.doc;
                if range.start > range.end
                    || doc.byte_to_position(range.start).is_err()
                    || doc.byte_to_position(range.end).is_err()
                    || text.contains('\0')
                {
                    self.status =
                        "Language edit does not target a valid logical text range.".into();
                    return;
                }
                if text.len() > model::MAX {
                    self.status = "Language edit exceeds the document size limit.".into();
                    return;
                }
                // The approved atomic rename contains untouched source between
                // occurrences. Do not normalize those original CRLF/LF bytes.
                let normalized=if let Some(head)=reviewed_head{
                    let valid=if head<range.start{doc.byte_to_position(head).is_ok()}else{
                        let offset=head-range.start;
                        if offset<=text.len(){text.is_char_boundary(offset)}
                        else{range.end.checked_add(offset-text.len()).is_some_and(|b|doc.byte_to_position(b).is_ok())}
                    };
                    if !valid{self.status="Reviewed edit caret is not a valid post-edit position.".into();return;}
                    std::borrow::Cow::Owned(text)
                }else{small_input::normalize_insert(&text,doc.preferred_eol())};
                if range
                    .len()
                    .checked_add(normalized.len())
                    .is_none_or(|n| n > model::MAX)
                    || doc
                        .len_bytes()
                        .checked_sub(range.len())
                        .and_then(|n| n.checked_add(normalized.len()))
                        .is_none_or(|n| n > model::MAX)
                {
                    self.status = "Language edit exceeds the document or undo limit.".into();
                    return;
                }
                let start = range.start;
                if let Err(e) = doc.replace_bytes(range, &normalized) {
                    self.status = format!("Language edit: {e}");
                    return;
                }
                let end = doc
                    .byte_to_char(reviewed_head.unwrap_or(start+normalized.len()))
                    .unwrap_or(doc.len_chars());
                let selected = small_input::snap_selection(doc, (end, end));
                if !tab.model.is_virtualized()
                    && tab.model.doc.len_bytes() < model::VIRTUAL_THRESHOLD
                {
                    tab.model.sync_small_mirror();
                }
                Some(selected)
            }
        };
        let Some(after) = result else {
            self.status = "Language result no longer maps to a valid editor position.".into();
            return;
        };
        let after_revision = tab.model.doc.revision();
        self.edits
            .note_external(copy, before_revision, after_revision, before, after);
        if let Err(reason) = self.finish_focused_selection(after) {
            self.status = reason;
        }
        self.select = Some(after);
        self.focus_editor = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn language_requests_use_exact_supplied_active_scalar_and_refuse_crlf_midpoint() {
        let t = Tab::from_opened(5, "/synthetic/file.rs".into(), "a🦀\r\nb".into()).unwrap();
        assert_eq!(language_input_at(&t, 2).unwrap().2, 5);
        assert!(language_input_at(&t, 3).is_none());
        assert_eq!(language_input_at(&t, 4).unwrap().2, 7);
        assert!(language_input_at(&t, 999).is_none());
    }
}
