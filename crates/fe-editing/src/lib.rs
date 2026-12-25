//! Single-selection line commands and pairing for Fe Code. Public selection
//! and bracket offsets are checked UTF-8 bytes. Related mutations are committed
//! as one document replacement so a single undo reverses the whole command.
#![forbid(unsafe_code)]
mod line_actions;
mod line_operations;
mod lines;
mod pairs;
use fe_buffer::{Document, EditError as BufferError};
pub use fe_syntax::Language;
pub use line_operations::{
    copy_lines, delete_duplicate_lines, delete_lines, join_lines, move_lines, reverse_lines,
    trim_trailing_whitespace, LineDirection, LineEditResult,
};
pub use lines::{
    indent, line_comment, outdent, toggle_line_comment, CommentMode, CommentOptions, CommentSpec,
    IndentOptions,
};
pub use pairs::{
    matching_bracket, syntax_region, AutoCloseState, BracketMatch, SyntaxRegion, MAX_BRACKET_BYTES,
};
use std::{fmt, ops::Range};

pub const MAX_COMMAND_BYTES: usize = 1024 * 1024;
pub const MAX_DOCUMENT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_COMMAND_LINES: usize = 8_192;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Buffer(BufferError),
    Limit,
    InvalidOptions,
    UnsupportedLanguage,
    SyntaxUnavailable,
    MixedLineEndings,
}
impl From<BufferError> for Error {
    fn from(e: BufferError) -> Self {
        Self::Buffer(e)
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Buffer(e) => e.fmt(f),
            Self::Limit => f.write_str("edit or bracket scan exceeds pilot bounds"),
            Self::InvalidOptions => {
                f.write_str("invalid indentation or line-comment configuration")
            }
            Self::UnsupportedLanguage => f.write_str("line comments unavailable for this language"),
            Self::MixedLineEndings => f.write_str("mixed line endings would change; this line command was not applied"),
            Self::SyntaxUnavailable => {
                f.write_str("complete syntax data unavailable for bracket matching")
            }
        }
    }
}
impl std::error::Error for Error {}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub cursor: usize,
}
impl Selection {
    pub fn caret(byte: usize) -> Self {
        Self {
            anchor: byte,
            cursor: byte,
        }
    }
    pub fn range(self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }
    pub fn is_empty(self) -> bool {
        self.anchor == self.cursor
    }
    pub fn from_chars(doc: &Document, anchor: usize, cursor: usize) -> Result<Self, Error> {
        let selection = Self {
            anchor: doc.char_to_byte(anchor)?,
            cursor: doc.char_to_byte(cursor)?,
        };
        selection.validate(doc)?;
        Ok(selection)
    }
    pub fn to_chars(self, doc: &Document) -> Result<(usize, usize), Error> {
        self.validate(doc)?;
        Ok((
            doc.byte_to_char(self.anchor)?,
            doc.byte_to_char(self.cursor)?,
        ))
    }
    fn validate(self, doc: &Document) -> Result<(), Error> {
        // byte_to_position rejects both code-point splits and CRLF interior carets.
        doc.byte_to_position(self.anchor)?;
        doc.byte_to_position(self.cursor)?;
        Ok(())
    }
    fn with_ordered(self, start: usize, end: usize) -> Self {
        if self.anchor <= self.cursor {
            Self {
                anchor: start,
                cursor: end,
            }
        } else {
            Self {
                anchor: end,
                cursor: start,
            }
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditResult {
    pub selection: Selection,
    pub changed: bool,
}
