use fe_buffer::{Document, EditError};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

impl Position {
    /// Strict UTF-16 boundary conversion: refuse invalid columns and half
    /// surrogate pairs instead of applying a change at a guessed byte offset.
    pub fn to_byte(self, document: &Document) -> Result<usize, EditError> {
        document.position_to_byte(self.buffer_position()?)
    }
    fn buffer_position(self) -> Result<fe_buffer::Position, EditError> {
        Ok(fe_buffer::Position {
            line: usize::try_from(self.line).map_err(|_| EditError::OutOfBounds)?,
            utf16_column: usize::try_from(self.character).map_err(|_| EditError::OutOfBounds)?,
        })
    }
    pub fn from_byte(document: &Document, byte: usize) -> Result<Self, EditError> {
        let p = document.byte_to_position(byte)?;
        Ok(Self {
            line: u32::try_from(p.line).map_err(|_| EditError::OutOfBounds)?,
            character: u32::try_from(p.utf16_column).map_err(|_| EditError::OutOfBounds)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}
impl Range {
    pub fn to_bytes(self, doc: &Document) -> Result<std::ops::Range<usize>, EditError> {
        if self.end < self.start {
            return Err(EditError::ReversedRange);
        }
        doc.position_range_to_bytes(self.start.buffer_position()?, self.end.buffer_position()?)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DiagnosticCode {
    Integer(i32),
    String(String),
}

/// A display-only diagnostic. Server text and identifiers are untrusted data.
/// Unrecognized ancillary fields are ignored; no content is executed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub range: Range,
    /// Optional 1 (error), 2 (warning), 3 (information), 4 (hint).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<DiagnosticCode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub message: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishDiagnostics {
    pub uri: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<i32>,
    pub diagnostics: Vec<Diagnostic>,
}

const MAX_DOCS: usize = 128;
const MAX_URI: usize = 8192;
const MAX_DIAGNOSTICS: usize = 512;
const MAX_TEXT_BYTES_PER_DOC: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
    InvalidUri,
    AlreadyOpen,
    NotOpen,
    NonMonotonicVersion,
    LimitExceeded,
    InvalidDiagnostic,
}
impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidUri => "bad document URI",
            Self::AlreadyOpen => "document already open",
            Self::NotOpen => "document is not open",
            Self::NonMonotonicVersion => "document versions must be session-wide increasing",
            Self::LimitExceeded => "diagnostic storage limit exceeded",
            Self::InvalidDiagnostic => "invalid diagnostic range or severity",
        })
    }
}
impl std::error::Error for StoreError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishOutcome {
    Applied,
    IgnoredClosed,
    IgnoredStaleOrFuture,
    IgnoredUnversioned,
}
struct Entry {
    version: i32,
    generation: u64,
    diagnostics: Vec<Diagnostic>,
}

/// One store per server session. The caller assigns globally monotonic versions
/// for didOpen/didChange (including reopen and undo); this avoids accidentally
/// displaying a late diagnostic for a previous opening of the same URI.
/// Versionless notifications cannot be proved current; this conservative
/// initial subset ignores them. That is a known compatibility limitation.
#[derive(Default)]
pub struct DiagnosticStore {
    last_version: Option<i32>,
    open: BTreeMap<String, Entry>,
}

impl DiagnosticStore {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn open(&mut self, uri: String, version: i32) -> Result<(), StoreError> {
        let scheme = uri.split_once(':').map_or("", |(scheme, _)| scheme);
        if uri.len() > MAX_URI
            || scheme.is_empty()
            || !scheme.as_bytes()[0].is_ascii_alphabetic()
            || !scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
            || uri.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(StoreError::InvalidUri);
        }
        if self.open.contains_key(&uri) {
            return Err(StoreError::AlreadyOpen);
        }
        if self.open.len() >= MAX_DOCS {
            return Err(StoreError::LimitExceeded);
        }
        self.check_version(version)?;
        self.last_version = Some(version);
        self.open.insert(uri, Entry { version, generation:0, diagnostics: Vec::new() });
        Ok(())
    }
    fn check_version(&self, version: i32) -> Result<(), StoreError> {
        if version < 0 || self.last_version.is_some_and(|old| old >= version) {
            Err(StoreError::NonMonotonicVersion)
        } else {
            Ok(())
        }
    }
    pub fn change(&mut self, uri: &str, version: i32) -> Result<(), StoreError> {
        self.check_version(version)?;
        let entry = self.open.get_mut(uri).ok_or(StoreError::NotOpen)?;
        entry.version = version;
        entry.diagnostics.clear();
        self.last_version = Some(version);
        Ok(())
    }
    pub fn close(&mut self, uri: &str) -> bool {
        self.open.remove(uri).is_some()
    }
    /// Changes on each accepted publication, even in the same document version.
    pub fn generation(&self,uri:&str)->Option<u64>{self.open.get(uri).map(|e|e.generation)}
    pub fn diagnostics(&self, uri: &str) -> Option<&[Diagnostic]> {
        self.open.get(uri).map(|entry| entry.diagnostics.as_slice())
    }
    pub fn version(&self, uri: &str) -> Option<i32> {
        self.open.get(uri).map(|entry| entry.version)
    }
    pub fn publish(&mut self, update: PublishDiagnostics, doc: &Document) -> Result<PublishOutcome, StoreError> {
        let Some(entry) = self.open.get_mut(&update.uri) else {
            return Ok(PublishOutcome::IgnoredClosed);
        };
        let Some(version) = update.version else {
            return Ok(PublishOutcome::IgnoredUnversioned);
        };
        if version != entry.version {
            return Ok(PublishOutcome::IgnoredStaleOrFuture);
        }
        if update.diagnostics.len() > MAX_DIAGNOSTICS {
            return Err(StoreError::LimitExceeded);
        }
        let mut bytes = 0_usize;
        for d in &update.diagnostics {
            if d.range.to_bytes(doc).is_err() || d.severity.is_some_and(|n| !(1..=4).contains(&n)) {
                return Err(StoreError::InvalidDiagnostic);
            }
            let code_bytes = match &d.code {
                Some(DiagnosticCode::String(s)) => s.len(),
                _ => 0,
            };
            for n in [d.message.len(), d.source.as_ref().map_or(0, String::len), code_bytes] {
                bytes = bytes.checked_add(n).ok_or(StoreError::LimitExceeded)?;
                if bytes > MAX_TEXT_BYTES_PER_DOC {
                    return Err(StoreError::LimitExceeded);
                }
            }
        }
        // Replace, not append (an empty update clears diagnostics).
        entry.generation=entry.generation.checked_add(1).ok_or(StoreError::LimitExceeded)?;
        entry.diagnostics = update.diagnostics;
        Ok(PublishOutcome::Applied)
    }
}
