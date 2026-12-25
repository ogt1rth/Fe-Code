//! Bounded, cached syntax highlighting using published Tree-sitter grammars.
//! Every byte is covered exactly once by a UTF-8-aligned token, including any
//! unhighlighted suffix after a budget limit. These are syntax captures, not LSP
//! semantic tokens or VS Code's TextMate scope stacks.
#![forbid(unsafe_code)]
use std::{ops::Range, path::Path, sync::OnceLock};
use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent};

pub const MAX_BYTES: usize = 64 * 1024;
pub const MAX_LINE_BYTES: usize = 8 * 1024;
pub const MAX_LINES: usize = 2_048;
pub const MAX_TOKENS: usize = 32_768;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Language {
    #[default]
    Plain,
    Rust,
    TypeScript,
    Tsx,
    JavaScript,
    Python,
    Json,
}
impl Language {
    /// Initial file association subset follows the local Code-OSS built-in language
    /// extension manifests; see README.md for unsupported association kinds.
    pub fn from_path(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        let file = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        match ext.as_str() {
            "rs" => Self::Rust,
            "ts" | "mts" | "cts" => Self::TypeScript,
            "tsx" => Self::Tsx,
            "js" | "jsx" | "mjs" | "cjs" | "es6" | "pac" => Self::JavaScript,
            "py" | "pyi" | "pyw" | "rpy" | "cpy" | "gyp" | "gypi" | "ipy" | "pyt" => Self::Python,
            "json" | "jsonc" | "webmanifest" | "jsonld" | "geojson" | "har" | "ipynb"
            | "tsbuildinfo" | "code-snippets" => Self::Json,
            _ => match file {
                "jakefile" => Self::JavaScript,
                "SConstruct" | "SConscript" => Self::Python,
                "composer.lock" | "bun.lock" | ".babelrc" | ".bowerrc" | ".eslintrc"
                | ".jshintrc" | ".swcrc" | ".watchmanconfig" => Self::Json,
                _ if [".js.map", ".css.map", ".ts.map"]
                    .iter()
                    .any(|s| file.ends_with(s)) =>
                {
                    Self::Json
                }
                _ => Self::Plain,
            },
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Plain => "Plain Text",
            Self::Rust => "Rust",
            Self::TypeScript => "TypeScript",
            Self::Tsx => "TypeScript JSX",
            Self::JavaScript => "JavaScript",
            Self::Python => "Python",
            Self::Json => "JSON",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TokenKind {
    Plain,
    Comment,
    String,
    Number,
    Keyword,
    Type,
    Function,
    Variable,
    Constant,
    Operator,
    Punctuation,
    Tag,
    Property,
    Invalid,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Token {
    pub range: Range<usize>,
    pub kind: TokenKind,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LimitReason {
    DocumentBytes,
    LineBytes,
    Lines,
    Tokens,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    Disabled,
    Complete,
    Limited {
        from_byte: usize,
        reason: LimitReason,
    },
    Unavailable(String),
}

const CAPTURES: &[(&str, TokenKind)] = &[
    ("comment", TokenKind::Comment),
    ("string", TokenKind::String),
    ("string.special.key", TokenKind::Property),
    ("escape", TokenKind::String),
    ("number", TokenKind::Number),
    ("keyword", TokenKind::Keyword),
    ("type", TokenKind::Type),
    ("constructor", TokenKind::Type),
    ("function", TokenKind::Function),
    ("variable", TokenKind::Variable),
    ("constant", TokenKind::Constant),
    ("operator", TokenKind::Operator),
    ("punctuation", TokenKind::Punctuation),
    ("tag", TokenKind::Tag),
    ("property", TokenKind::Property),
    ("attribute", TokenKind::Property),
    ("error", TokenKind::Invalid),
];

// Extend upstream capture sets with unambiguous categories where the original
// uses a broader category (numbers) or separates optional JSX highlight queries.
const RUST_EXTRA: &str = "\n[(integer_literal) (float_literal)] @number\n";
const JSX_EXTRA:&str="\n(jsx_opening_element name: (identifier) @tag)\n(jsx_closing_element name: (identifier) @tag)\n(jsx_self_closing_element name: (identifier) @tag)\n(jsx_attribute (property_identifier) @attribute)\n";
fn config(lang: Language) -> Result<&'static HighlightConfiguration, String> {
    type Config = OnceLock<Result<HighlightConfiguration, String>>;
    static RUST: Config = OnceLock::new();
    static TS: Config = OnceLock::new();
    static TSX: Config = OnceLock::new();
    static JS: Config = OnceLock::new();
    static PY: Config = OnceLock::new();
    static JSON: Config = OnceLock::new();
    // Build each query only once, even with several open tabs.
    let slot = match lang {
        Language::Rust => &RUST,
        Language::TypeScript => &TS,
        Language::Tsx => &TSX,
        Language::JavaScript => &JS,
        Language::Python => &PY,
        Language::Json => &JSON,
        Language::Plain => return Err("plain text has no grammar".into()),
    };
    slot.get_or_init(|| {
        let (grammar, queries, locals): (tree_sitter::Language, String, String) = match lang {
            Language::Rust => (
                tree_sitter_rust::LANGUAGE.into(),
                [tree_sitter_rust::HIGHLIGHTS_QUERY, RUST_EXTRA].join("\n"),
                String::new(),
            ),
            Language::TypeScript | Language::Tsx => {
                let grammar = if lang == Language::Tsx {
                    tree_sitter_typescript::LANGUAGE_TSX
                } else {
                    tree_sitter_typescript::LANGUAGE_TYPESCRIPT
                };
                (
                    grammar.into(),
                    [
                        tree_sitter_javascript::HIGHLIGHT_QUERY,
                        tree_sitter_typescript::HIGHLIGHTS_QUERY,
                        if lang == Language::Tsx { JSX_EXTRA } else { "" },
                    ]
                    .join("\n"),
                    [
                        tree_sitter_javascript::LOCALS_QUERY,
                        tree_sitter_typescript::LOCALS_QUERY,
                    ]
                    .join("\n"),
                )
            }
            Language::JavaScript => (
                tree_sitter_javascript::LANGUAGE.into(),
                [tree_sitter_javascript::HIGHLIGHT_QUERY, JSX_EXTRA].join("\n"),
                tree_sitter_javascript::LOCALS_QUERY.into(),
            ),
            Language::Python => (
                tree_sitter_python::LANGUAGE.into(),
                tree_sitter_python::HIGHLIGHTS_QUERY.into(),
                String::new(),
            ),
            Language::Json => (
                tree_sitter_json::LANGUAGE.into(),
                tree_sitter_json::HIGHLIGHTS_QUERY.into(),
                String::new(),
            ),
            Language::Plain => unreachable!(),
        };
        let mut config = HighlightConfiguration::new(grammar, lang.name(), &queries, "", &locals)
            .map_err(|e| e.to_string())?;
        config.configure(&CAPTURES.iter().map(|(s, _)| *s).collect::<Vec<_>>());
        Ok(config)
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Cache is per open document. No global text cache retains closed document
/// content. A changed input is parsed afresh, never reusing stale byte offsets.
pub struct Highlighter {
    engine: tree_sitter_highlight::Highlighter,
    key: Option<(Language, usize, Option<LimitReason>)>,
    prefix: String,
    tokens: Vec<Token>,
    outcome: Outcome,
}
impl Default for Highlighter {
    fn default() -> Self {
        Self {
            engine: Default::default(),
            key: None,
            prefix: String::new(),
            tokens: vec![],
            outcome: Outcome::Disabled,
        }
    }
}
impl Highlighter {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn outcome(&self) -> &Outcome {
        &self.outcome
    }
    /// For inputs above the parser budget, retain a complete-line prefix only;
    /// every omitted byte is rendered as Plain. The cache compares exactly the
    /// bytes parsed, language, and complete visible length, not hash-only keys.
    pub fn highlight(&mut self, language: Language, text: &str) -> &[Token] {
        let (limit, reason) = if language == Language::Plain {
            (0, None)
        } else {
            prefix_limit(text)
        };
        let prefix = &text[..limit];
        if self.key == Some((language, text.len(), reason)) && self.prefix == prefix {
            return &self.tokens;
        }
        self.key = Some((language, text.len(), reason));
        self.prefix.clear();
        self.prefix.push_str(prefix);
        self.tokens.clear();
        if language == Language::Plain {
            self.outcome = Outcome::Disabled;
            push(&mut self.tokens, 0..text.len(), TokenKind::Plain);
            return &self.tokens;
        }
        self.outcome = reason
            .map(|reason| Outcome::Limited {
                from_byte: limit,
                reason,
            })
            .unwrap_or(Outcome::Complete);
        if !prefix.is_empty() {
            let input = grammar_input(prefix);
            match config(language)
                .and_then(|c| parse(&mut self.engine, c, &input, &mut self.tokens))
            {
                Ok(None) => {}
                Ok(Some(pos)) => {
                    self.outcome = Outcome::Limited {
                        from_byte: pos,
                        reason: LimitReason::Tokens,
                    };
                    push(&mut self.tokens, pos..limit, TokenKind::Plain);
                }
                Err(e) => {
                    self.tokens.clear();
                    self.outcome = Outcome::Unavailable(e);
                    push(&mut self.tokens, 0..limit, TokenKind::Plain);
                }
            }
        }
        push(&mut self.tokens, limit..text.len(), TokenKind::Plain);
        &self.tokens
    }
}
fn prefix_limit(text: &str) -> (usize, Option<LimitReason>) {
    // Bound the scan, without splitting a scalar or a CRLF line ending.
    let mut bytes = MAX_BYTES.min(text.len());
    while !text.is_char_boundary(bytes) {
        bytes -= 1;
    }
    let source = text.as_bytes();
    let mut start = 0;
    let mut i = 0;
    let mut lines = 0;
    while i < bytes {
        if lines == MAX_LINES {
            return (start, Some(LimitReason::Lines));
        }
        let c = source[i];
        let end = if c == b'\r' && source.get(i + 1) == Some(&b'\n') {
            i + 2
        } else {
            i + 1
        };
        if end > bytes {
            return (start, Some(LimitReason::DocumentBytes));
        }
        if end - start > MAX_LINE_BYTES {
            return (start, Some(LimitReason::LineBytes));
        }
        i = end;
        if c == b'\n' || c == b'\r' {
            lines += 1;
            start = end;
        }
    }
    if bytes < text.len() {
        (start, Some(LimitReason::DocumentBytes))
    } else {
        (bytes, None)
    }
}
/// Tree-sitter grammars normally expect LF logical line endings. Substituting a
/// standalone CR with a single LF preserves all original byte offsets.
fn grammar_input(text: &str) -> std::borrow::Cow<'_, str> {
    let bytes = text.as_bytes();
    if !bytes
        .iter()
        .enumerate()
        .any(|(i, c)| *c == b'\r' && bytes.get(i + 1) != Some(&b'\n'))
    {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        output.push(if c == '\r' && chars.peek() != Some(&'\n') {
            '\n'
        } else {
            c
        });
    }
    std::borrow::Cow::Owned(output)
}
fn push(out: &mut Vec<Token>, range: Range<usize>, kind: TokenKind) {
    if range.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.range.end == range.start && last.kind == kind {
            last.range.end = range.end;
            return;
        }
    }
    out.push(Token { range, kind });
}
fn parse(
    engine: &mut tree_sitter_highlight::Highlighter,
    c: &HighlightConfiguration,
    text: &str,
    out: &mut Vec<Token>,
) -> Result<Option<usize>, String> {
    let events = engine
        .highlight(c, text.as_bytes(), None, |_| None)
        .map_err(|e| e.to_string())?;
    let mut active = Vec::<TokenKind>::new();
    let mut cursor = 0;
    for event in events {
        match event.map_err(|e| e.to_string())? {
            HighlightEvent::HighlightStart(id) => {
                active.push(CAPTURES.get(id.0).ok_or("unknown capture")?.1)
            }
            HighlightEvent::HighlightEnd => {
                active.pop().ok_or("unbalanced captures")?;
            }
            HighlightEvent::Source { start, end } => {
                if start != cursor
                    || start > end
                    || end > text.len()
                    || !text.is_char_boundary(start)
                    || !text.is_char_boundary(end)
                {
                    return Err("invalid byte range from highlighter".into());
                }
                if out.len() >= MAX_TOKENS {
                    return Ok(Some(cursor));
                }
                push(
                    out,
                    start..end,
                    active.last().copied().unwrap_or(TokenKind::Plain),
                );
                cursor = end;
            }
        }
    }
    if cursor != text.len() || !active.is_empty() {
        return Err("incomplete highlight stream".into());
    }
    Ok(None)
}
