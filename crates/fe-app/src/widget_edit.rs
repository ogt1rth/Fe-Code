//! The native text widget may delete a selection, then insert the typed/pasted
//! text in a second callback. Treat that one delivered edit batch as a single
//! working-copy change. No idle copying, separate widget history or writes
//! to disk; the original rope remains unchanged until finish. Only used below
//! the small-document threshold (larger input is routed to the virtual editor).
use super::model::{Model, MAX};
use eframe::egui::TextBuffer;
use std::ops::Range;

pub struct WidgetEdit<'a> {
    model: &'a mut Model,
    old_len: usize,
    prefix: usize,
    suffix: usize,
    touched: bool,
    refused: bool,
}
impl<'a> WidgetEdit<'a> {
    pub fn new(model: &'a mut Model) -> Self {
        debug_assert!(!model.is_virtualized());
        let old_len = model.text.len();
        Self {
            model,
            old_len,
            prefix: old_len,
            suffix: old_len,
            touched: false,
            refused: false,
        }
    }
    fn at(&self, scalar: usize) -> usize {
        if !self.touched {
            return self.model.doc.char_to_byte(scalar).unwrap_or(self.old_len);
        }
        self.model
            .text
            .char_indices()
            .nth(scalar)
            .map_or(self.model.text.len(), |(b, _)| b)
    }
    fn change(&mut self, range: Range<usize>, s: &str) {
        if self.refused || (range.start == range.end && s.is_empty()) {
            return;
        }
        let len = self.model.text.len();
        if !super::small_input::is_valid_mutation_range(&self.model.text, &range)
            || len.saturating_sub(range.len()).saturating_add(s.len()) > MAX
        {
            self.refused = true;
            return;
        }
        // Every byte before `prefix` and after `suffix` is still identical
        // to the corresponding original rope. The union remains valid across
        // arbitrary insert/delete callbacks, including nonadjacent ranges.
        self.prefix = self.prefix.min(range.start);
        self.suffix = self.suffix.min(len - range.end);
        self.model.text.replace_range(range, s);
        self.touched = true;
    }
    pub fn finish(self) -> Result<bool, &'static str> {
        if !self.touched && !self.refused {
            return Ok(false);
        }
        if !self.refused {
            let replacement = &self.model.text[self.prefix..self.model.text.len() - self.suffix];
            if let Ok(changed) = self
                .model
                .doc
                .replace_bytes(self.prefix..self.old_len - self.suffix, replacement)
            {
                return Ok(changed);
            }
        }
        self.model.sync_small_mirror();
        Err("Edit exceeds the document limit or did not map to the original text")
    }
}

impl TextBuffer for WidgetEdit<'_> {
    fn is_mutable(&self) -> bool {
        true
    }
    fn as_str(&self) -> &str {
        &self.model.text
    }
    fn byte_index_from_char_index(&self, scalar: usize) -> usize {
        self.at(scalar)
    }
    fn insert_text(&mut self, s: &str, scalar: usize) -> usize {
        // Normalize new input only. Existing mixed EOL bytes are retained.
        if s.len() > MAX {
            self.refused = true;
            return 0;
        }
        let s = super::small_input::normalize_insert(s, self.model.doc.preferred_eol());
        let at = self.at(scalar);
        self.change(at..at, &s);
        if self.refused {
            0
        } else {
            s.chars().count()
        }
    }
    fn delete_char_range(&mut self, r: Range<usize>) {
        self.change(self.at(r.start)..self.at(r.end), "")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disjoint_replacements_and_unicode_commit_only_once_then_undo_to_saved() {
        let mut model = Model::new("a🙂bc🦀d\r\n".into());
        let initial = model.doc.revision();
        let mut edit = WidgetEdit::new(&mut model);
        edit.delete_char_range(1..2);
        edit.insert_text("🐈㐀", 1);
        edit.delete_char_range(4..6);
        edit.insert_text("end", 4);
        assert_eq!(edit.as_str(), "a🐈㐀bendd\r\n");
        assert!(edit.finish().unwrap());
        assert_eq!(model.doc.to_string(), model.text);
        assert_eq!(model.doc.last_edit().unwrap().before_revision, initial);
        model.history(false);
        assert_eq!(model.text, "a🙂bc🦀d\r\n");
        assert!(!model.doc.is_dirty());
    }
    #[test]
    fn rejected_batch_restores_earlier_selection_and_equal_replacement_keeps_revision() {
        let mut model = Model::new("👃Good".into());
        let initial = model.doc.revision();
        let mut edit = WidgetEdit::new(&mut model);
        edit.delete_char_range(0..1);
        edit.insert_text("👃", 0);
        assert!(!edit.finish().unwrap());
        let mut edit = WidgetEdit::new(&mut model);
        edit.delete_char_range(1..5);
        edit.delete_char_range(std::hint::black_box(4)..0);
        assert!(edit.finish().is_err());
        assert_eq!(model.doc.revision(), initial);
        assert_eq!(model.text, "👃Good");
    }
}
