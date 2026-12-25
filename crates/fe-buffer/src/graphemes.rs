//! Extended grapheme boundaries for interactive commands. Byte- and scalar-
//! exact APIs used by protocols and explicit edits deliberately stay separate.
use super::{Document, EditError};
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete};

impl Document {
    /// Strictly previous Unicode extended grapheme boundary in scalar
    /// coordinates, or zero at the start. A position inside a grapheme moves
    /// to its start. The operation borrows rope leaves and does not flatten
    /// the document or a whole logical line.
    pub fn previous_grapheme(&self, scalar: usize) -> Result<usize, EditError> {
        self.step_grapheme(scalar, false)
    }

    /// Strictly next Unicode extended grapheme boundary in scalar coordinates,
    /// or the document length at EOF. CRLF is one extended grapheme.
    pub fn next_grapheme(&self, scalar: usize) -> Result<usize, EditError> {
        self.step_grapheme(scalar, true)
    }

    fn step_grapheme(&self, scalar: usize, forward: bool) -> Result<usize, EditError> {
        let byte = self.char_to_byte(scalar)?;
        let total = self.len_bytes();
        if (forward && byte == total) || (!forward && byte == 0) {
            return Ok(scalar);
        }
        let mut cursor = GraphemeCursor::new(byte, total, true);
        let (mut leaf, mut start, _, _) = self.text.chunk_at_byte(byte);
        loop {
            let result = if forward {
                cursor.next_boundary(leaf, start)
            } else {
                cursor.prev_boundary(leaf, start)
            };
            let seek = match result {
                Ok(Some(end)) => return self.byte_to_char(end),
                Ok(None) => return Ok(if forward { self.len_chars() } else { 0 }),
                Err(GraphemeIncomplete::PreContext(end)) => {
                    // A grapheme can begin multiple leaves away, e.g. a
                    // regional-indicator run or long combining sequence.
                    let (prefix, base, _, _) = self.text.chunk_at_byte(end - 1);
                    cursor.provide_context(&prefix[..end - base], base);
                    continue;
                }
                Err(GraphemeIncomplete::PrevChunk) if start > 0 => start - 1,
                Err(GraphemeIncomplete::NextChunk) if start + leaf.len() < total => {
                    start + leaf.len()
                }
                _ => return Err(EditError::OutOfBounds),
            };
            (leaf, start, _, _) = self.text.chunk_at_byte(seek);
        }
    }
}
