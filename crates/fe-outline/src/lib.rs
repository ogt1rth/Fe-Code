//! Native document-symbol presentation model. The containment and selection
//! contract is adapted from Code-OSS (Copyright (c) Microsoft Corporation.
//! Licensed under the MIT License; see docs/parity/CODE-OSS-LICENSE.txt).
//! This is a local lexical provider, not language-server semantic symbols.
#![forbid(unsafe_code)]
use fe_buffer::{Document, Position};
use fe_syntax::Language;
use std::{
    borrow::Cow,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tree_sitter::{Node, ParseOptions, Parser};

pub const MAX_BYTES: usize = fe_syntax::MAX_BYTES;
pub const MAX_SYMBOLS: usize = 1_024;
pub const MAX_NODES: usize = 32_768;
pub const MAX_DEPTH: usize = 256;
pub const MAX_NAME_BYTES: usize = 512;
pub const MAX_PARSE_TIME: Duration = Duration::from_millis(120);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Limit {
    DocumentBytes,
    ParseTime,
    Nodes,
    Depth,
    Symbols,
    NameBytes,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Complete,
    RecoveredSyntax,
    Unsupported,
    Limited(Limit),
    Cancelled,
    Unavailable,
}
/// Bounded, exact selected-buffer revision capture. It performs no disk access,
/// shares immutable text with a background worker, and never copies oversized
/// documents. Paths are identity keys, not filesystem instructions.
#[derive(Clone)]
pub struct Input {
    path: PathBuf,
    language: Language,
    instance: u64,
    revision: u64,
    epoch: u64,
    len: usize,
    text: Option<Arc<str>>,
    status: Option<Status>,
}
impl Input {
    pub fn capture(path: &Path, language: Language, doc: &Document) -> Self {
        let len = doc.len_bytes();
        let status = if language == Language::Plain {
            Some(Status::Unsupported)
        } else if len > MAX_BYTES {
            Some(Status::Limited(Limit::DocumentBytes))
        } else {
            None
        };
        let text = status.is_none().then(|| Arc::from(doc.to_string()));
        Self {
            path: path.to_owned(),
            language,
            instance: doc.instance_id(),
            revision: doc.revision(),
            epoch: doc.change_epoch(),
            len,
            text,
            status,
        }
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn language(&self) -> Language {
        self.language
    }
    /// Exact process-unique document identity plus mutation epoch. A reload
    /// with identical bytes/revision is still a different instance. Do not
    /// flatten or compare a bounded rope prefix on every picker repaint.
    pub fn is_current(&self, path: &Path, language: Language, doc: &Document) -> bool {
        self.path == path
            && self.language == language
            && self.instance == doc.instance_id()
            && self.revision == doc.revision()
            && self.epoch == doc.change_epoch()
            && self.len == doc.len_bytes()
    }
}

/// Identity is unique to one parse, even for symbols sharing the same name.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct SymbolId {
    generation: u64,
    index: usize,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SymbolKind {
    Module,
    Namespace,
    Class,
    Struct,
    Enum,
    Interface,
    Implementation,
    Method,
    Constructor,
    Function,
    Field,
    Property,
    Constant,
    Variable,
    EnumMember,
    TypeAlias,
    Macro,
    Object,
    Key,
}
impl SymbolKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Module => "Module",
            Self::Namespace => "Namespace",
            Self::Class => "Class",
            Self::Struct => "Struct",
            Self::Enum => "Enum",
            Self::Interface => "Interface / trait",
            Self::Implementation => "Implementation",
            Self::Method => "Method",
            Self::Constructor => "Constructor",
            Self::Function => "Function",
            Self::Field => "Field",
            Self::Property => "Property",
            Self::Constant => "Constant",
            Self::Variable => "Variable",
            Self::EnumMember => "Enum member",
            Self::TypeAlias => "Type alias",
            Self::Macro => "Macro",
            Self::Object => "Object",
            Self::Key => "Key",
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Symbol {
    pub id: SymbolId,
    pub parent: Option<SymbolId>,
    pub depth: usize,
    pub kind: SymbolKind,
    /// Literal, single-line source label (controls escaped for presentation).
    pub name: String,
    /// Entire declaration, half-open UTF-8 byte range.
    pub range: Range<usize>,
    pub range_positions: Range<Position>,
    /// The identifier/key span to reveal, distinct from the enclosing range.
    pub selection: Range<usize>,
    pub position: Position,
    pub selection_positions: Range<Position>,
}

static GENERATION: AtomicU64 = AtomicU64::new(1);
pub struct Outline {
    input: Input,
    generation: u64,
    status: Status,
    symbols: Vec<Symbol>,
}
impl Outline {
    pub fn parse(input: Input) -> Self {
        Self::parse_with_cancel(input, &AtomicBool::new(false))
    }
    /// Run off the UI paint thread. Cancellation discards all rows rather
    /// than publishing a partially stale reply.
    pub fn parse_with_cancel(input: Input, cancelled: &AtomicBool) -> Self {
        let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
        let (status, symbols) = build(&input, generation, cancelled);
        Self {
            input,
            generation,
            status,
            symbols,
        }
    }
    pub fn status(&self) -> Status {
        self.status
    }
    pub fn symbols(&self) -> &[Symbol] {
        &self.symbols
    }
    pub fn is_current(&self, path: &Path, language: Language, doc: &Document) -> bool {
        self.status != Status::Cancelled && self.input.is_current(path, language, doc)
    }
    pub fn symbol(&self, id: SymbolId) -> Option<&Symbol> {
        if id.generation != self.generation {
            return None;
        }
        self.symbols.get(id.index)
    }
    /// Deepest enclosing declaration (half-open byte intervals), source order
    /// breaks ties. Caller must itself be using this current outline.
    pub fn enclosing(&self, byte: usize) -> Option<SymbolId> {
        self.symbols
            .iter()
            .filter(|row| row.range.contains(&byte))
            .max_by_key(|row| (row.depth, std::cmp::Reverse(row.id.index)))
            .map(|row| row.id)
    }
    /// A navigation request succeeds only for this parse, selected path,
    /// language, exact bytes and unchanged mutation epoch. Never opens files.
    pub fn navigation(
        &self,
        id: SymbolId,
        path: &Path,
        language: Language,
        doc: &Document,
    ) -> Option<Range<usize>> {
        if !self.is_current(path, language, doc) {
            return None;
        }
        let row = self.symbol(id)?;
        // Only actual navigation pays for the exact source-byte check.
        // A no-content/unsupported/oversized input cannot become a target.
        if !self
            .input
            .text
            .as_ref()
            .is_some_and(|text| doc.snapshot().matches(text))
        {
            return None;
        }
        doc.byte_to_position(row.selection.start).ok()?;
        doc.byte_to_position(row.selection.end).ok()?;
        Some(row.selection.clone())
    }
}
fn grammar(lang: Language) -> Option<tree_sitter::Language> {
    Some(match lang {
        Language::Rust => tree_sitter_rust::LANGUAGE.into(),
        Language::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        Language::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        Language::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        Language::Python => tree_sitter_python::LANGUAGE.into(),
        Language::Json => tree_sitter_json::LANGUAGE.into(),
        Language::Plain => return None,
    })
}
/// Preserve original offsets while converting standalone CR to a logical LF.
fn logical_lines(text: &str) -> Cow<'_, str> {
    if !text
        .as_bytes()
        .iter()
        .enumerate()
        .any(|(i, b)| *b == b'\r' && text.as_bytes().get(i + 1) != Some(&b'\n'))
    {
        return Cow::Borrowed(text);
    }
    let mut chars = text.chars().peekable();
    let mut result = String::with_capacity(text.len());
    while let Some(c) = chars.next() {
        result.push(if c == '\r' && chars.peek() != Some(&'\n') {
            '\n'
        } else {
            c
        });
    }
    Cow::Owned(result)
}
fn build(input: &Input, generation: u64, cancelled: &AtomicBool) -> (Status, Vec<Symbol>) {
    if cancelled.load(Ordering::Relaxed) {
        return (Status::Cancelled, vec![]);
    }
    if let Some(status) = input.status {
        return (status, vec![]);
    }
    let (Some(text), Some(grammar)) = (input.text.as_ref(), grammar(input.language)) else {
        return (Status::Unavailable, vec![]);
    };
    let start = Instant::now();
    let normalized = logical_lines(text);
    let mut parser = Parser::new();
    if parser.set_language(&grammar).is_err() {
        return (Status::Unavailable, vec![]);
    }
    let mut abort = |_: &tree_sitter::ParseState| {
        cancelled.load(Ordering::Relaxed) || start.elapsed() >= MAX_PARSE_TIME
    };
    let tree = parser.parse_with_options(
        &mut |offset, _| normalized.as_bytes().get(offset..).unwrap_or(&[]),
        None,
        Some(ParseOptions::new().progress_callback(&mut abort)),
    );
    if cancelled.load(Ordering::Relaxed) {
        return (Status::Cancelled, vec![]);
    }
    let Some(tree) = tree else {
        return (Status::Limited(Limit::ParseTime), vec![]);
    };
    // Same checked UTF-16 line conventions as the actual buffer, including CR.
    // Only the bounded input is duplicated here, on the background worker.
    let doc = Document::from(text.as_ref());
    let mut status = if tree.root_node().has_error() {
        Status::RecoveredSyntax
    } else {
        Status::Complete
    };
    let mut rows: Vec<Symbol> = Vec::new();
    let mut visits = 0usize;
    let mut parent_at_depth: Vec<Option<usize>> = Vec::new();
    let mut cursor = tree.walk();
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return (Status::Cancelled, vec![]);
        }
        if start.elapsed() >= MAX_PARSE_TIME {
            status = Status::Limited(Limit::ParseTime);
            break;
        }
        if visits == MAX_NODES {
            status = Status::Limited(Limit::Nodes);
            break;
        }
        visits += 1;
        let node = cursor.node();
        let parent = parent_at_depth.last().copied().flatten();
        let parent_kind = parent.map(|i| rows[i].kind);
        let mut child_parent = parent;
        if node.is_named() && !node.is_missing() && !node.is_error() {
            if let Some((kind, name)) = candidate(input.language, node, parent_kind) {
                if name.byte_range().len() > MAX_NAME_BYTES {
                    status = Status::Limited(Limit::NameBytes);
                } else if let Some(row) =
                    make_symbol(&doc, text, node, name, kind, generation, &rows, parent)
                {
                    if rows.len() == MAX_SYMBOLS {
                        status = Status::Limited(Limit::Symbols);
                        break;
                    }
                    child_parent = Some(rows.len());
                    rows.push(row);
                }
            }
        }
        if parent_at_depth.len() < MAX_DEPTH {
            if cursor.goto_first_child() {
                parent_at_depth.push(child_parent);
                continue;
            }
        } else if node.child_count() > 0 {
            status = Status::Limited(Limit::Depth);
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return (status, rows);
            }
            parent_at_depth.pop();
        }
    }
    (status, rows)
}
#[allow(clippy::too_many_arguments)]
fn make_symbol(
    doc: &Document,
    text: &str,
    node: Node<'_>,
    name_node: Node<'_>,
    kind: SymbolKind,
    generation: u64,
    rows: &[Symbol],
    parent: Option<usize>,
) -> Option<Symbol> {
    let selection = name_node.byte_range();
    let mut range = node.byte_range();
    // A decorated Python definition includes its decorators as part of its range.
    if let Some(decorated) = node.parent().filter(|n| n.kind() == "decorated_definition") {
        range = decorated.byte_range();
    }
    if selection.is_empty()
        || selection.start < range.start
        || selection.end > range.end
        || parent
            .is_some_and(|i| rows[i].range.start > range.start || rows[i].range.end < range.end)
        || name_node.is_missing()
        || name_node.has_error()
    {
        return None;
    }
    let source = text.get(selection.clone())?;
    // Preserve ordinary Unicode names literally, but no control characters
    // can become fake rows or affect the visual direction of surrounding UI.
    let mut name = String::with_capacity(source.len());
    for c in source.chars() {
        if c.is_control()
            || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            name.extend(c.escape_unicode());
        } else {
            name.push(c);
        }
    }
    let kind = if kind == SymbolKind::Method
        && parent.is_some_and(|i| rows[i].kind == SymbolKind::Class)
        && matches!(name.as_str(), "constructor" | "__init__")
    {
        SymbolKind::Constructor
    } else {
        kind
    };
    let position = doc.byte_to_position(selection.start).ok()?;
    Some(Symbol {
        id: SymbolId {
            generation,
            index: rows.len(),
        },
        parent: parent.map(|i| rows[i].id),
        depth: parent.map_or(0, |i| rows[i].depth + 1),
        kind,
        name,
        range_positions: doc.byte_to_position(range.start).ok()?
            ..doc.byte_to_position(range.end).ok()?,
        range,
        selection_positions: position..doc.byte_to_position(selection.end).ok()?,
        selection,
        position,
    })
}
fn candidate<'a>(
    language: Language,
    node: Node<'a>,
    parent: Option<SymbolKind>,
) -> Option<(SymbolKind, Node<'a>)> {
    use SymbolKind::*;
    let name = || node.child_by_field_name("name");
    match language {
        Language::Rust => {
            let kind = match node.kind() {
                "function_item" | "function_signature_item" => {
                    if matches!(parent, Some(Implementation | Interface)) {
                        Method
                    } else {
                        Function
                    }
                }
                "struct_item" | "union_item" => Struct,
                "enum_item" => Enum,
                "enum_variant" => EnumMember,
                "field_declaration" => Field,
                "trait_item" => Interface,
                "impl_item" => return Some((Implementation, node.child_by_field_name("type")?)),
                "mod_item" => Module,
                "const_item" => Constant,
                "static_item" => Variable,
                "type_item" | "associated_type" => TypeAlias,
                "macro_definition" => Macro,
                _ => return None,
            };
            Some((kind, name()?))
        }
        Language::JavaScript | Language::TypeScript | Language::Tsx => {
            let kind = match node.kind() {
                "function_declaration"
                | "generator_function_declaration"
                | "function_signature" => Function,
                "class_declaration" | "abstract_class_declaration" => Class,
                "interface_declaration" => Interface,
                "type_alias_declaration" => TypeAlias,
                "enum_declaration" => Enum,
                "enum_assignment" => EnumMember,
                "method_definition" | "method_signature" | "abstract_method_signature" => {
                    let n = name()?;
                    if n.kind() == "computed_property_name" {
                        return None;
                    }
                    return Some((Method, n));
                }
                "public_field_definition" | "property_signature" | "field_definition" => {
                    let n = name().or_else(|| node.child_by_field_name("property"))?;
                    if n.kind() == "computed_property_name" {
                        return None;
                    }
                    return Some((Field, n));
                }
                "internal_module" | "module" => Namespace,
                "variable_declarator" => {
                    let n = name()?;
                    if n.kind() != "identifier" {
                        return None;
                    }
                    let value_kind = node.child_by_field_name("value").map(|v| v.kind());
                    let k = match value_kind {
                        Some("arrow_function" | "function_expression" | "generator_function") => {
                            Function
                        }
                        Some("class") => Class,
                        Some("object") => Object,
                        _ if matches!(parent, None | Some(Namespace)) => {
                            if node
                                .parent()
                                .and_then(|p| p.child(0))
                                .is_some_and(|c| c.kind() == "const")
                            {
                                Constant
                            } else {
                                Variable
                            }
                        }
                        _ => return None,
                    };
                    return Some((k, n));
                }
                "pair" if matches!(parent, Some(Object | Property)) => {
                    let n = node.child_by_field_name("key")?;
                    if n.kind() == "computed_property_name" {
                        return None;
                    }
                    let k = match node.child_by_field_name("value").map(|v| v.kind()) {
                        Some("arrow_function" | "function_expression" | "generator_function") => {
                            Method
                        }
                        Some("object") => Object,
                        _ => Property,
                    };
                    return Some((k, n));
                }
                "property_identifier" | "string" | "number"
                    if node.parent().is_some_and(|p| p.kind() == "enum_body") =>
                {
                    return Some((EnumMember, node))
                }
                _ => return None,
            };
            Some((kind, name()?))
        }
        Language::Python => match node.kind() {
            "class_definition" => Some((Class, name()?)),
            "function_definition" => Some((
                if parent == Some(Class) {
                    Method
                } else {
                    Function
                },
                name()?,
            )),
            "assignment" if matches!(parent, None | Some(Class)) => {
                let n = node.child_by_field_name("left")?;
                (n.kind() == "identifier").then_some((
                    if parent == Some(Class) {
                        Field
                    } else {
                        Variable
                    },
                    n,
                ))
            }
            "type_alias_statement" => {
                let n = node.child_by_field_name("left")?;
                Some((TypeAlias, n))
            }
            _ => None,
        },
        Language::Json => (node.kind() == "pair")
            .then(|| Some((Key, node.child_by_field_name("key")?)))
            .flatten(),
        Language::Plain => None,
    }
}
