//! Read-only Code-OSS theme resolution from explicit bounded sources.
//! See README and exact upstream sources/license in this crate.

mod snapshot;
pub use snapshot::{ThemeKey, ThemeSnapshot};

use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt;

const MAX_INCLUDE_DEPTH: usize = 16;
pub const MAX_TOTAL_SOURCE_BYTES: usize = 1024 * 1024;
const MAX_RULES: usize = 20_000;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Kind { Dark, Light, HighContrastDark, HighContrastLight }

impl Kind {
    pub fn is_dark(self) -> bool {
        matches!(self, Self::Dark | Self::HighContrastDark)
    }
}

#[derive(Debug, Default, Clone, Copy, Eq, PartialEq)]
pub enum Builtin {
    #[default]
    Dark2026,
    Light2026,
    DarkModern,
    LightModern,
    DarkPlus,
    LightPlus,
    VisualStudioDark,
    VisualStudioLight,
    HighContrastDark,
    HighContrastLight,
}

impl Builtin {
    pub const ALL: [Self; 10] = [
        Self::Dark2026, Self::Light2026, Self::DarkModern, Self::LightModern,
        Self::DarkPlus, Self::LightPlus, Self::VisualStudioDark, Self::VisualStudioLight,
        Self::HighContrastDark, Self::HighContrastLight,
    ];

    /// Stable IDs from theme-defaults/package.json.
    pub fn id(self) -> &'static str {
        match self {
            Self::Dark2026 => "Dark 2026",
            Self::Light2026 => "Light 2026",
            Self::DarkModern => "Dark Modern",
            Self::LightModern => "Light Modern",
            Self::DarkPlus => "Dark+",
            Self::LightPlus => "Light+",
            Self::VisualStudioDark => "Visual Studio Dark",
            Self::VisualStudioLight => "Visual Studio Light",
            Self::HighContrastDark => "Default High Contrast",
            Self::HighContrastLight => "Default High Contrast Light",
        }
    }

    /// Display labels from theme-defaults/package.nls.json.
    pub fn label(self) -> &'static str {
        match self {
            Self::VisualStudioDark => "Dark (Visual Studio)",
            Self::VisualStudioLight => "Light (Visual Studio)",
            Self::HighContrastDark => "Dark High Contrast",
            Self::HighContrastLight => "Light High Contrast",
            _ => self.id(),
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|theme| theme.id() == id || theme.label() == id)
    }

    pub fn kind(self) -> Kind {
        match self {
            Self::Dark2026 | Self::DarkModern | Self::DarkPlus | Self::VisualStudioDark => Kind::Dark,
            Self::Light2026 | Self::LightModern | Self::LightPlus | Self::VisualStudioLight => Kind::Light,
            Self::HighContrastDark => Kind::HighContrastDark,
            Self::HighContrastLight => Kind::HighContrastLight,
        }
    }

    pub fn source_file(self) -> &'static str {
        match self {
            Self::Dark2026 => "2026-dark.json",
            Self::Light2026 => "2026-light.json",
            Self::DarkModern => "dark_modern.json",
            Self::LightModern => "light_modern.json",
            Self::DarkPlus => "dark_plus.json",
            Self::LightPlus => "light_plus.json",
            Self::VisualStudioDark => "dark_vs.json",
            Self::VisualStudioLight => "light_vs.json",
            Self::HighContrastDark => "hc_black.json",
            Self::HighContrastLight => "hc_light.json",
        }
    }

    /// The source map contains only the pinned, redistributed local definitions.
    pub fn load(self) -> Result<Theme, Error> {
        let mut theme = resolve_sources(self.source_file(), self.kind(), |name| match name {
            "2026-dark.json" => Some(include_str!("../upstream/themes/2026-dark.json")),
            "2026-light.json" => Some(include_str!("../upstream/themes/2026-light.json")),
            "dark_modern.json" => Some(include_str!("../upstream/themes/dark_modern.json")),
            "dark_plus.json" => Some(include_str!("../upstream/themes/dark_plus.json")),
            "dark_vs.json" => Some(include_str!("../upstream/themes/dark_vs.json")),
            "light_modern.json" => Some(include_str!("../upstream/themes/light_modern.json")),
            "light_plus.json" => Some(include_str!("../upstream/themes/light_plus.json")),
            "light_vs.json" => Some(include_str!("../upstream/themes/light_vs.json")),
            "hc_black.json" => Some(include_str!("../upstream/themes/hc_black.json")),
            "hc_light.json" => Some(include_str!("../upstream/themes/hc_light.json")),
            _ => None,
        })?;
        theme.id = self.id().to_owned();
        theme.label = self.label().to_owned();
        Ok(theme)
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const fn rgba(self) -> [u8; 4] { [self.r, self.g, self.b, self.a] }

    pub fn from_hex(s: &str) -> Option<Self> {
        let bytes = s.strip_prefix('#')?.as_bytes();
        fn nibble(b: u8) -> Option<u8> {
            match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                b'A'..=b'F' => Some(b - b'A' + 10),
                _ => None,
            }
        }
        let short = |i: usize| nibble(bytes[i]).map(|v| v * 17);
        let pair = |i: usize| Some(nibble(bytes[i])? * 16 + nibble(bytes[i + 1])?);
        let (r, g, b, a) = match bytes.len() {
            3 => (short(0)?, short(1)?, short(2)?, 255),
            4 => (short(0)?, short(1)?, short(2)?, short(3)?),
            6 => (pair(0)?, pair(2)?, pair(4)?, 255),
            8 => (pair(0)?, pair(2)?, pair(4)?, pair(6)?),
            _ => return None,
        };
        Some(Self { r, g, b, a })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    pub foreground: Option<Color>,
    pub background: Option<Color>,
    /// None means absent; Some(false) means an explicit style reset.
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strikethrough: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct TokenRule {
    pub name: Option<String>,
    /// Raw upstream selectors, preserving order and original spelling.
    pub scopes: Vec<String>,
    pub style: Style,
    pub source: String,
    selectors: Vec<Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct SemanticRule {
    pub selector: String,
    pub style: Style,
    pub source: String,
    token_type: String,
    modifiers: Vec<String>,
    language: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Theme {
    pub id: String,
    pub label: String,
    /// Name embedded in the root theme file (sometimes differs from the ID).
    pub source_name: String,
    pub kind: Kind,
    pub colors: BTreeMap<String, Color>,
    pub token_rules: Vec<TokenRule>,
    pub semantic_rules: Vec<SemanticRule>,
    pub semantic_highlighting: bool,
    /// Include order, base first and specific root last.
    pub sources: Vec<String>,
    /// Complex selectors outside the supported probe subset remain in raw rules
    /// but are not matched. Callers can distinguish that from a complete port.
    pub unsupported_selectors: Vec<String>,
    pub unsupported_semantic: Vec<String>,
    color_origins: BTreeMap<String, String>,
}

impl Theme {
    fn empty(entry: &str, kind: Kind) -> Self {
        Self {
            id: entry.to_owned(), label: entry.to_owned(), source_name: entry.to_owned(), kind,
            colors: BTreeMap::new(), token_rules: Vec::new(), semantic_rules: Vec::new(),
            semantic_highlighting: false, sources: Vec::new(), unsupported_selectors: Vec::new(),
            unsupported_semantic: Vec::new(), color_origins: BTreeMap::new(),
        }
    }

    pub fn color(&self, key: &str) -> Option<Color> { self.colors.get(key).copied() }

    /// The Code OSS editor color registry provides defaults for themes that
    /// do not declare these two values (notably Light High Contrast).
    pub fn editor_background(&self) -> Color {
        self.color("editor.background").unwrap_or_else(|| Color::from_hex(match self.kind {
            Kind::Dark => "#1E1E1E",
            Kind::Light | Kind::HighContrastLight => "#FFFFFF",
            Kind::HighContrastDark => "#000000",
        }).expect("literal color"))
    }

    pub fn editor_foreground(&self) -> Color {
        self.color("editor.foreground").unwrap_or_else(|| {
            if self.kind == Kind::HighContrastLight {
                if let Some(foreground) = self.color("foreground") { return foreground; }
            }
            Color::from_hex(match self.kind {
                Kind::Dark => "#BBBBBB",
                Kind::Light => "#333333",
                Kind::HighContrastDark => "#FFFFFF",
                Kind::HighContrastLight => "#292929",
            }).expect("literal color")
        })
    }

    pub fn color_source(&self, key: &str) -> Option<&str> {
        self.color_origins.get(key).map(String::as_str)
    }

    /// Resolve a simple TextMate probe stack using the Code OSS nameMatcher
    /// specificity rule and later-equal-priority overrides. This is NOT a
    /// full TextMate grammar/selector engine: unsupported selectors are listed.
    pub fn resolve_scope(&self, scopes: &[&str]) -> Style {
        let mut resolved = ScoredStyle::default();
        for rule in &self.token_rules {
            if let Some(score) = rule.selectors.iter().filter_map(|s| scope_score(s, scopes)).max() {
                resolved.merge(score, rule.style);
            }
        }
        resolved.style
    }

    /// Small Tree-sitter-to-theme probe map for the currently implemented
    /// native syntax categories. Not a claim of TextMate grammar equivalence.
    pub fn syntax_style(&self, category: &str) -> Style {
        let scope = match category {
            "Comment" | "comment" => "comment",
            "String" | "string" => "string",
            "Number" | "number" => "constant.numeric",
            "Keyword" | "keyword" => "keyword",
            "Type" | "type" => "entity.name.type",
            "Function" | "function" => "entity.name.function",
            "Variable" | "variable" => "variable.other",
            "Constant" | "constant" => "constant",
            "Operator" | "operator" => "keyword.operator",
            "Punctuation" | "punctuation" => "punctuation",
            "Tag" | "tag" => "entity.name.tag",
            "Property" | "property" => "variable.other.property",
            "Invalid" | "invalid" => "invalid.illegal",
            _ => "",
        };
        let mut style = if scope.is_empty() { Style::default() } else { self.resolve_scope(&[scope]) };
        if style.foreground.is_none() { style.foreground = Some(self.editor_foreground()); }
        style
    }

    /// Resolve only the explicit semantic selector metadata in the included
    /// theme files. No language-server tokens, registry type hierarchy or
    /// default semantic styling rules are supplied by this crate.
    pub fn resolve_semantic(&self, token_type: &str, modifiers: &[&str], language: &str) -> Style {
        let mut resolved = ScoredStyle::default();
        for rule in &self.semantic_rules {
            if let Some(score) = semantic_score(rule, token_type, modifiers, language) {
                resolved.merge(score, rule.style);
            }
        }
        resolved.style
    }
}

#[derive(Default)]
struct ScoredStyle {
    style: Style,
    scores: [Option<usize>; 6],
}

impl ScoredStyle {
    fn merge(&mut self, score: usize, value: Style) {
        macro_rules! merge {
            ($field:ident,$index:literal) => {
                if value.$field.is_some() && self.scores[$index].is_none_or(|s| s <= score) {
                    self.scores[$index] = Some(score);
                    self.style.$field = value.$field;
                }
            };
        }
        merge!(foreground,0);
        merge!(background,1);
        merge!(bold,2);
        merge!(italic,3);
        merge!(underline,4);
        merge!(strikethrough,5);
    }
}

#[derive(Debug)]
pub enum Error {
    InvalidPath(String),
    MissingSource(String),
    SourceRead { source: String, reason: String },
    IncludeCycle(String),
    IncludeDepth,
    SourceLimit,
    RuleLimit,
    InvalidDocument { source: String, reason: String },
    InvalidColor { source: String, key: String },
    UnsupportedFormat { source: String, reason: String },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath(path) => write!(f,"Invalid theme include path: {path}"),
            Self::MissingSource(path) => write!(f,"Theme source not bundled: {path}"),
            Self::SourceRead{source,reason} => write!(f,"Could not read theme {source}: {reason}"),
            Self::IncludeCycle(path) => write!(f,"Theme include cycle: {path}"),
            Self::IncludeDepth => write!(f,"Theme include depth exceeds {MAX_INCLUDE_DEPTH}"),
            Self::SourceLimit => write!(f,"Theme definitions exceed {MAX_TOTAL_SOURCE_BYTES} bytes"),
            Self::RuleLimit => write!(f,"Theme rules exceed {MAX_RULES}"),
            Self::InvalidDocument{source,reason} => write!(f,"Invalid theme {source}: {reason}"),
            Self::InvalidColor{source,key} => write!(f,"Invalid color {key} in {source}"),
            Self::UnsupportedFormat{source,reason} => write!(f,"Unsupported theme format in {source}: {reason}"),
        }
    }
}
impl std::error::Error for Error {}

/// Resolve JSONC definitions supplied by the caller in memory. Include names
/// are validated before asking the source lookup; no disk/network loader is
/// provided and the application embeds an allowlist of known files.
pub fn resolve_sources<'a>(
    entry: &str,
    kind: Kind,
    mut source: impl FnMut(&str) -> Option<&'a str>,
) -> Result<Theme, Error> {
    resolve_with(entry, kind, |name| source(name).ok_or_else(|| Error::MissingSource(name.to_owned())))
}

/// Resolve a separately approved declarative theme using a caller-owned
/// loader. Only validated package-relative JSON entry/include paths are
/// requested. This function itself has no filesystem, network or activation
/// capability. Owned source text is discarded after parsing; the same
/// include ordering, cycle, depth, aggregate byte and rule limits apply.
pub fn resolve_owned_sources(
    entry: &str,
    kind: Kind,
    mut source: impl FnMut(&str) -> std::io::Result<String>,
) -> Result<Theme, Error> {
    resolve_with(entry, kind, |name| source(name).map_err(|e| Error::SourceRead {
        source: name.to_owned(), reason: e.to_string(),
    }))
}

fn resolve_with<T: AsRef<str>>(
    entry: &str,
    kind: Kind,
    mut source: impl FnMut(&str) -> Result<T, Error>,
) -> Result<Theme, Error> {
    let entry = validated_path("", entry)?;
    let mut theme=Theme::empty(&entry,kind);
    let mut stack=Vec::new();
    let mut total_bytes=0usize;
    load_recursive(&entry,&mut source,&mut stack,&mut total_bytes,&mut theme)?;
    Ok(theme)
}

fn validated_path(parent: &str, reference: &str) -> Result<String, Error> {
    if reference.is_empty() || reference.len()>256 || reference.starts_with('/')
        || reference.contains(['\\', ':', '%', '?', '#']) || reference.chars().any(char::is_control)
        || !reference.ends_with(".json")
    {
        return Err(Error::InvalidPath(reference.chars().take(160).collect()));
    }
    let mut parts: Vec<&str> = if parent.is_empty() { Vec::new() } else { parent.split('/').collect() };
    for part in reference.split('/') {
        match part {
            "." => {}
            "" | ".." => return Err(Error::InvalidPath(reference.to_owned())),
            p if p.ends_with([' ', '.']) => return Err(Error::InvalidPath(reference.to_owned())),
            p => parts.push(p),
        }
    }
    let path=parts.join("/");
    if path.is_empty() || path.len()>256 { return Err(Error::InvalidPath(path)); }
    Ok(path)
}

fn load_recursive<T: AsRef<str>>(
    file: &str,
    source: &mut impl FnMut(&str)->Result<T, Error>,
    stack: &mut Vec<String>,
    total_bytes: &mut usize,
    theme: &mut Theme,
)->Result<(),Error> {
    if stack.len()>=MAX_INCLUDE_DEPTH { return Err(Error::IncludeDepth); }
    if stack.iter().any(|s|s==file) { return Err(Error::IncludeCycle(file.to_owned())); }
    let owned = source(file)?;
    let text = owned.as_ref();
    *total_bytes=total_bytes.saturating_add(text.len());
    if *total_bytes>MAX_TOTAL_SOURCE_BYTES {return Err(Error::SourceLimit);}
    let json=fe_settings::parse_jsonc(text).map_err(|reason|Error::InvalidDocument{source:file.into(),reason})?;
    let obj=json.as_object().ok_or_else(||invalid(file,"expected a JSON object"))?;
    stack.push(file.to_owned());
    // Code OSS loads the included definition before applying child settings.
    if let Some(include)=obj.get("include") {
        let include=include.as_str().ok_or_else(||invalid(file,"include must be one JSON path"))?;
        let parent=file.rsplit_once('/').map_or("",|(dir,_)|dir);
        let included=validated_path(parent,include)?;
        load_recursive(&included,source,stack,total_bytes,theme)?;
    }
    if obj.get("settings").is_some() {
        return Err(Error::UnsupportedFormat{source:file.into(),reason:"legacy TextMate settings/plist are not supported".into()});
    }
    if let Some(name)=obj.get("name") {
        theme.source_name=name.as_str().ok_or_else(||invalid(file,"name must be a string"))?.to_owned();
    }
    if let Some(enabled)=obj.get("semanticHighlighting") {
        theme.semantic_highlighting|=enabled.as_bool().ok_or_else(||invalid(file,"semanticHighlighting must be boolean"))?;
    }
    if let Some(colors)=obj.get("colors") {
        let colors=colors.as_object().ok_or_else(||invalid(file,"colors must be an object"))?;
        for (key,val) in colors {
            let Some(value)=val.as_str() else {continue}; // Code OSS ignores non-string color entries.
            if value=="default" {
                theme.colors.remove(key);
                theme.color_origins.remove(key);
            } else {
                let color=Color::from_hex(value).ok_or_else(||Error::InvalidColor{source:file.into(),key:key.clone()})?;
                theme.colors.insert(key.clone(),color);
                theme.color_origins.insert(key.clone(),file.into());
            }
        }
    }
    if let Some(rules)=obj.get("tokenColors") {
        let rules=rules.as_array().ok_or_else(||Error::UnsupportedFormat{source:file.into(),reason:"only inline tokenColors arrays supported (no external TextMate file)".into()})?;
        for raw in rules {
            if theme.token_rules.len()>=MAX_RULES {return Err(Error::RuleLimit);}
            let rule=raw.as_object().ok_or_else(||invalid(file,"token rule must be an object"))?;
            let scopes=match rule.get("scope") {
                None=>Vec::new(),
                Some(Value::String(scope))=>vec![scope.clone()],
                Some(Value::Array(items))=>items.iter().map(|item|item.as_str().map(str::to_owned).ok_or_else(||invalid(file,"token scope array must contain strings"))).collect::<Result<Vec<_>,_>>()?,
                _=>return Err(invalid(file,"token scope must be a string or string array")),
            };
            let settings=rule.get("settings").and_then(Value::as_object).ok_or_else(||invalid(file,"token settings must be an object"))?;
            let style=parse_style(file,settings,false)?;
            let mut selectors=Vec::new();
            for selector in scopes.iter().flat_map(|s|s.split(',')) {
                match parse_scope(selector) {
                    Some(parsed)=>selectors.push(parsed),
                    None=>theme.unsupported_selectors.push(selector.trim().to_owned()),
                }
            }
            theme.token_rules.push(TokenRule{
                name:rule.get("name").and_then(Value::as_str).map(str::to_owned),
                scopes,style,source:file.into(),selectors,
            });
        }
    }
    if let Some(rules)=obj.get("semanticTokenColors") {
        let rules=rules.as_object().ok_or_else(||invalid(file,"semanticTokenColors must be an object"))?;
        for (selector,val) in rules {
            if theme.semantic_rules.len()>=MAX_RULES {return Err(Error::RuleLimit);}
            let Some((token_type,modifiers,language))=parse_semantic(selector) else {
                theme.unsupported_semantic.push(selector.clone());
                continue;
            };
            let style=match val {
                Value::String(hex)=>Style{foreground:Some(Color::from_hex(hex).ok_or_else(|| Error::InvalidColor{source:file.into(),key:selector.clone()})?),..Style::default()},
                Value::Object(settings)=>parse_style(file,settings,true)?,
                _=>{theme.unsupported_semantic.push(selector.clone());continue;}
            };
            theme.semantic_rules.push(SemanticRule{selector:selector.clone(),style,source:file.into(),token_type,modifiers,language});
        }
    }
    stack.pop();
    theme.sources.push(file.to_owned());
    Ok(())
}

fn invalid(file:&str,reason:&str)->Error {
    Error::InvalidDocument{source:file.into(),reason:reason.into()}
}

fn parse_style(file:&str,settings:&Map<String,Value>,semantic:bool)->Result<Style,Error> {
    let parse_color=|key:&str|->Result<Option<Color>,Error> {
        settings.get(key).map(|v|v.as_str().and_then(Color::from_hex).ok_or_else(||Error::InvalidColor{source:file.into(),key:key.into()})).transpose()
    };
    let mut style=Style {foreground:parse_color("foreground")?,background:parse_color("background")?,..Style::default()};
    if let Some(font_style)=settings.get("fontStyle") {
        let text=font_style.as_str().ok_or_else(||invalid(file,"fontStyle must be a string"))?;
        style.bold=Some(false);
        style.italic=Some(false);
        style.underline=Some(false);
        style.strikethrough=Some(false);
        for property in text.split_whitespace() {
            match property {
                "bold"=>style.bold=Some(true),
                "italic"=>style.italic=Some(true),
                "underline"=>style.underline=Some(true),
                "strikethrough"=>style.strikethrough=Some(true),
                _=>return Err(invalid(file,"unsupported fontStyle value")),
            }
        }
    }
    if semantic {
        macro_rules! explicit {
            ($field:ident) => {
                if let Some(value)=settings.get(stringify!($field)) {
                    style.$field=Some(value.as_bool().ok_or_else(||invalid(file,"semantic style flag must be boolean"))?);
                }
            };
        }
        explicit!(bold);
        explicit!(italic);
        explicit!(underline);
        explicit!(strikethrough);
    }
    Ok(style)
}

fn parse_scope(selector:&str)->Option<Vec<String>> {
    let names:Vec<_>=selector.split_whitespace().map(str::to_owned).collect();
    if names.is_empty() || !names.iter().all(|n| !n.is_empty() && n!="-" && n.bytes().all(|b|b.is_ascii_alphanumeric() || matches!(b,b'.'|b'_'|b'-'))) {
        return None;
    }
    Some(names)
}

/// Adapted Code OSS scopesAreMatching / nameMatcher. Exact match or a dotted
/// scope prefix; the deepest matching scope and last name length set score.
fn scope_score(names:&[String],scopes:&[&str])->Option<usize> {
    if scopes.len()<names.len() {return None;}
    let mut score=None;
    for name in names {
        let index=scopes.iter().rposition(|actual|*actual==name.as_str() || actual.strip_prefix(name.as_str()).is_some_and(|rest|rest.starts_with('.')))?;
        score=Some((index+1)*0x10000+name.len());
    }
    score
}

fn identifier(s:&str)->bool {
    !s.is_empty() && s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-'))
}

fn parse_semantic(selector:&str)->Option<(String,Vec<String>,Option<String>)> {
    let (body,language)=match selector.split_once(':') {
        Some((body,lang)) if identifier(lang)=>(body,Some(lang.to_owned())),
        Some(_)=>return None,
        None=>(selector,None),
    };
    let mut pieces=body.split('.');
    let token=pieces.next()?;
    if token!="*" && !identifier(token) {return None;}
    let modifiers:Vec<String>=pieces.map(str::to_owned).collect();
    if !modifiers.iter().all(|m|identifier(m)) {return None;}
    Some((token.into(),modifiers,language))
}

/// Explicit semantic selector scoring from tokenClassificationRegistry.ts,
/// restricted to exact token types (no registry-supplied type hierarchy).
fn semantic_score(rule:&SemanticRule,token_type:&str,modifiers:&[&str],lang:&str)->Option<usize> {
    let mut score=0;
    if let Some(rule_lang)=&rule.language {if rule_lang!=lang {return None;} score+=10;}
    if rule.token_type!="*" {if rule.token_type!=token_type {return None;}score+=100;}
    if !rule.modifiers.iter().all(|m|modifiers.contains(&m.as_str())) {return None;}
    Some(score+100*rule.modifiers.len())
}
