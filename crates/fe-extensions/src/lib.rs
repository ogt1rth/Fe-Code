//! Explicit Code-OSS manifest inspection and opt-in declarative theme/snippet reads. No extension host.
//! Copyright (c) Microsoft Corporation. All rights reserved.
//! Source contracts adapted from pinned Code-OSS (see README/ LICENSE-CODE-OSS.txt).
pub mod host;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const MAX_MANIFEST_BYTES: usize = 512 * 1024;
pub const MAX_INVENTORY_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_PACKAGES: usize = 64;
pub const MAX_CONTRIBUTIONS: usize = 1024;
const MAX_STR: usize = 4096;
const MAX_ARRAY: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// Stable field path; no extension-origin data embedded in diagnostic text.
    pub field: String,
    pub reason: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub id: String,
    pub publisher: String,
    pub name: String,
    pub version: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    /// The manifest's declared engine constraint, NOT a compatibility result.
    pub vscode_engine: String,
    pub has_main: bool,
    pub has_browser: bool,
    pub activation_events: Vec<String>,
    pub dependencies: Vec<String>,
    pub extension_pack: Vec<String>,
    pub declares_scripts: bool,
    pub themes: Vec<Theme>,
    pub languages: Vec<Language>,
    pub keybindings: Vec<Keybinding>,
    pub snippets: Vec<Snippet>,
    pub unsupported_points: Vec<String>,
    pub issues: Vec<Issue>,
}
impl Manifest {
    pub fn declares_executable_extension(&self) -> bool {
        self.has_main || self.has_browser || !self.activation_events.is_empty()
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaseTheme {
    Vs,
    VsDark,
    HcBlack,
    HcLight,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    pub id: Option<String>,
    pub label: Option<String>,
    pub base: BaseTheme,
    /// Lexically validated package-relative reference. Only a separately selected ThemeSource can resolve it.
    pub path: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Language {
    pub id: String,
    pub aliases: Vec<String>,
    pub extensions: Vec<String>,
    pub filenames: Vec<String>,
    pub filename_patterns: Vec<String>,
    pub first_line: Option<String>,
    pub mime_types: Vec<String>,
    pub configuration: Option<String>,
    pub icon: Option<LanguageIcon>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageIcon {
    pub light: String,
    pub dark: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keybinding {
    pub command: String,
    pub key: Option<String>,
    pub mac: Option<String>,
    pub linux: Option<String>,
    pub win: Option<String>,
    /// Unparsed context expression; calling software must not execute it.
    pub when: Option<String>,
    /// Args are intentionally not retained or forwarded to a command dispatcher.
    pub has_args: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Linux,
    Windows,
}
impl Keybinding {
    /// Resolve only the manifest's platform metadata fallback, not key dispatch.
    pub fn key_for(&self, platform: Platform) -> Option<&str> {
        let specific = match platform {
            Platform::Mac => &self.mac,
            Platform::Linux => &self.linux,
            Platform::Windows => &self.win,
        };
        specific
            .as_deref()
            .or(self.key.as_deref())
            .filter(|s| !s.trim().is_empty())
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    pub language: Option<String>,
    pub path: String,
}

#[derive(Debug, Clone)]
pub struct SelectedManifest {
    pub manifest_path: PathBuf,
    pub manifest: Manifest,
    pub byte_len: usize,
    directory: Arc<File>,
}
#[derive(Debug, Default, Clone)]
pub struct Registry {
    packages: BTreeMap<String, SelectedManifest>,
}
impl Registry {
    /// Read only the explicitly named, absolute package.json paths.
    /// No directory scan, profile discovery, package installation or activation.
    /// Duplicate package IDs (case-insensitive) are rejected, not overridden.
    pub fn load(paths: &[PathBuf]) -> io::Result<Self> {
        if paths.len() > MAX_PACKAGES {
            return Err(invalid("Too many selected manifests"));
        }
        let mut packages = BTreeMap::new();
        let mut total = 0usize;
        for path in paths {
            let (directory, bytes) = read_manifest(path)?;
            total = total.saturating_add(bytes.len());
            if total > MAX_INVENTORY_BYTES {
                return Err(invalid("Selected manifest byte budget exceeded"));
            }
            let manifest = parse_manifest(&bytes)?;
            let id = manifest.id.clone();
            if packages.contains_key(&id) {
                return Err(invalid("Duplicate case-insensitive package identity"));
            }
            packages.insert(
                id,
                SelectedManifest {
                    manifest_path: path.clone(),
                    directory: Arc::new(directory),
                    manifest,
                    byte_len: bytes.len(),
                },
            );
        }
        Ok(Self { packages })
    }
    pub fn packages(&self) -> impl Iterator<Item = &SelectedManifest> {
        self.packages.values()
    }
    pub fn get(&self, id: &str) -> Option<&SelectedManifest> {
        self.packages.get(&id.to_ascii_lowercase())
    }
    pub fn themes(&self) -> impl Iterator<Item = (&SelectedManifest, &Theme)> {
        self.packages()
            .flat_map(|p| p.manifest.themes.iter().map(move |c| (p, c)))
    }
    pub fn languages(&self) -> impl Iterator<Item = (&SelectedManifest, &Language)> {
        self.packages()
            .flat_map(|p| p.manifest.languages.iter().map(move |c| (p, c)))
    }
    pub fn keybindings(&self) -> impl Iterator<Item = (&SelectedManifest, &Keybinding)> {
        self.packages()
            .flat_map(|p| p.manifest.keybindings.iter().map(move |c| (p, c)))
    }
    pub fn snippets(&self) -> impl Iterator<Item = (&SelectedManifest, &Snippet)> {
        self.packages()
            .flat_map(|p| p.manifest.snippets.iter().map(move |c| (p, c)))
    }
    /// Mint a read capability for one inspected contribution; no lookup by arbitrary asset path.
    /// Constructing the capability performs no filesystem access.
    pub fn snippet_source(&self, package: &str, index: usize) -> Option<SnippetSource> {
        let selected = self.get(package)?;
        let decl = selected.manifest.snippets.get(index)?;
        Some(SnippetSource {
            directory: selected.directory.clone(),
            root_path: selected.manifest_path.parent()?.to_owned(),
            declaration: decl.clone(),
        })
    }
    /// Mint one capability for a reviewed color-theme contribution. Merely
    /// inspecting a package or listing its metadata performs no asset reads.
    pub fn theme_source(&self, package: &str, index: usize) -> Option<ThemeSource> {
        let selected = self.get(package)?;
        let declaration = selected.manifest.themes.get(index)?.clone();
        Some(ThemeSource {
            directory: selected.directory.clone(),
            root_path: selected.manifest_path.parent()?.to_owned(),
            package_id: selected.manifest.id.clone(),
            declaration,
        })
    }
    /// Code-OSS requires registered language IDs for scoped snippets. Built-in
    /// IDs must be supplied by caller; this crate does not infer editor support.
    pub fn unresolved_snippet_languages<'a>(
        &'a self,
        known: &BTreeSet<String>,
    ) -> Vec<(&'a SelectedManifest, &'a Snippet)> {
        let declared: BTreeSet<&str> = self.languages().map(|(_, l)| l.id.as_str()).collect();
        self.snippets()
            .filter(|(_, s)| {
                s.language
                    .as_deref()
                    .is_some_and(|l| !declared.contains(l) && !known.contains(l))
            })
            .collect()
    }
}
fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
fn root_object(value: &Value) -> Result<&Map<String, Value>, &'static str> {
    value.as_object().ok_or("Expected an object")
}
fn text(value: &Value) -> Result<String, &'static str> {
    let s = value.as_str().ok_or("Expected a string")?;
    if s.len() > MAX_STR || s.chars().any(char::is_control) {
        return Err("String exceeds limit or contains control characters");
    }
    Ok(s.to_owned())
}
fn req(o: &Map<String, Value>, key: &str) -> Result<String, &'static str> {
    let s = text(o.get(key).ok_or("Required field missing")?)?;
    if s.trim().is_empty() {
        return Err("Required string is blank");
    }
    Ok(s)
}
fn opt(o: &Map<String, Value>, key: &str) -> Result<Option<String>, &'static str> {
    o.get(key).map(text).transpose()
}
fn strings(o: &Map<String, Value>, key: &str) -> Result<Vec<String>, &'static str> {
    let Some(v) = o.get(key) else {
        return Ok(vec![]);
    };
    let a = v.as_array().ok_or("Expected string array")?;
    if a.len() > MAX_ARRAY {
        return Err("String array exceeds limit");
    }
    a.iter().map(text).collect()
}
fn req_identity(s: String) -> Result<String, &'static str> {
    if s.len() > 128
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err("Invalid package identity component");
    }
    Ok(s)
}
/// Deliberately stricter than upstream: disallow parent components (even if
/// they would normalize inside root), absolute, drive, URL, encoded, backslash
/// and control-character paths. No dereference of any contributed path.
fn relative_path(s: String) -> Result<String, &'static str> {
    if s.starts_with('/') || s.ends_with("/.") || s.contains(['\\', ':', '%', '?', '#']) {
        return Err("Contribution path must be relative and portable");
    }
    let mut parts = Vec::new();
    for part in s.split('/') {
        match part {
            "." => {}
            ".." | "" => return Err("Contribution path contains traversal or empty component"),
            _ if part.ends_with([' ', '.']) => {
                return Err("Contribution path has ambiguous trailing character")
            }
            _ => parts.push(part),
        }
    }
    if parts.is_empty() {
        return Err("Contribution path must name a file");
    }
    Ok(parts.join("/"))
}
fn path_field(o: &Map<String, Value>, key: &str) -> Result<String, &'static str> {
    relative_path(req(o, key)?)
}
fn optional_path(o: &Map<String, Value>, key: &str) -> Result<Option<String>, &'static str> {
    opt(o, key)?.map(relative_path).transpose()
}
fn theme(v: &Value) -> Result<Theme, &'static str> {
    let o = root_object(v)?;
    let base = match req(o, "uiTheme")?.as_str() {
        "vs" => BaseTheme::Vs,
        "vs-dark" => BaseTheme::VsDark,
        "hc-black" => BaseTheme::HcBlack,
        "hc-light" => BaseTheme::HcLight,
        _ => return Err("Unrecognized uiTheme base"),
    };
    Ok(Theme {
        id: opt(o, "id")?,
        label: opt(o, "label")?,
        base,
        path: path_field(o, "path")?,
    })
}
fn language(v: &Value) -> Result<Language, &'static str> {
    let o = root_object(v)?;
    let icon = o
        .get("icon")
        .map(|v| {
            let ico = root_object(v)?;
            Ok(LanguageIcon {
                light: path_field(ico, "light")?,
                dark: path_field(ico, "dark")?,
            })
        })
        .transpose()?;
    Ok(Language {
        id: req(o, "id")?,
        aliases: strings(o, "aliases")?,
        extensions: strings(o, "extensions")?,
        filenames: strings(o, "filenames")?,
        filename_patterns: strings(o, "filenamePatterns")?,
        first_line: opt(o, "firstLine")?,
        mime_types: strings(o, "mimetypes")?,
        configuration: optional_path(o, "configuration")?,
        icon,
    })
}
fn keybinding(v: &Value) -> Result<Keybinding, &'static str> {
    let o = root_object(v)?;
    let binding = Keybinding {
        command: req(o, "command")?,
        key: opt(o, "key")?,
        mac: opt(o, "mac")?,
        linux: opt(o, "linux")?,
        win: opt(o, "win")?,
        when: opt(o, "when")?,
        has_args: o.contains_key("args"),
    };
    if [&binding.key, &binding.mac, &binding.linux, &binding.win]
        .iter()
        .all(|s| s.is_none())
    {
        return Err("No key or platform-specific key field");
    }
    Ok(binding)
}
fn snippet(v: &Value) -> Result<Snippet, &'static str> {
    let o = root_object(v)?;
    let language = opt(o, "language")?.filter(|s| !s.trim().is_empty());
    let path = path_field(o, "path")?;
    if language.is_none() && !path.ends_with(".code-snippets") {
        return Err("Unscoped snippet requires a .code-snippets file");
    }
    Ok(Snippet { language, path })
}
fn entrypoints(o: &Map<String, Value>, key: &str) -> Result<bool, &'static str> {
    // Never store, resolve, load or execute an entry point, including outside paths.
    opt(o, key).map(|s| s.is_some())
}
fn push_items<T>(
    val: &Value,
    name: &str,
    singleton: bool,
    out: &mut Vec<T>,
    issues: &mut Vec<Issue>,
    parse: fn(&Value) -> Result<T, &'static str>,
) -> Result<(), &'static str> {
    let items = if let Some(a) = val.as_array() {
        a.as_slice()
    } else if singleton && val.is_object() {
        std::slice::from_ref(val)
    } else {
        issues.push(Issue {
            field: format!("contributes.{name}"),
            reason: "Expected contribution array",
        });
        return Ok(());
    };
    if items.len() > MAX_CONTRIBUTIONS {
        return Err("Contribution count exceeds limit");
    }
    for (i, v) in items.iter().enumerate() {
        match parse(v) {
            Ok(item) => out.push(item),
            Err(reason) => issues.push(Issue {
                field: format!("contributes.{name}[{i}]"),
                reason,
            }),
        }
    }
    Ok(())
}
/// Parse a bounded strict JSON manifest. Unknown extension points are listed but
/// not processed, malformed recognized entries are skipped with diagnostics.
/// Invalid package metadata/size/count rejects the entire selected manifest.
pub fn parse_manifest(bytes: &[u8]) -> io::Result<Manifest> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(invalid("Manifest byte limit exceeded"));
    }
    // serde_json's default recursion limit remains enabled.
    let value: Value =
        serde_json::from_slice(bytes).map_err(|_| invalid("Invalid strict JSON manifest"))?;
    parse_value(&value).map_err(invalid)
}
fn parse_value(v: &Value) -> Result<Manifest, &'static str> {
    let o = root_object(v)?;
    let name = req_identity(req(o, "name")?)?;
    let publisher =
        req_identity(opt(o, "publisher")?.unwrap_or_else(|| "undefined_publisher".into()))?;
    if publisher.is_empty() {
        return Err("Empty publisher");
    }
    let version = req(o, "version")?;
    semver::Version::parse(&version).map_err(|_| "Invalid semantic extension version")?;
    let vscode_engine = req(
        root_object(o.get("engines").ok_or("Missing engines")?)?,
        "vscode",
    )?;
    let id = format!("{publisher}.{name}").to_ascii_lowercase();
    let has_main = entrypoints(o, "main")?;
    let has_browser = entrypoints(o, "browser")?;
    let activation_events = strings(o, "activationEvents")?;
    let mut m = Manifest {
        id,
        publisher,
        name,
        version,
        vscode_engine,
        display_name: opt(o, "displayName")?,
        description: opt(o, "description")?,
        has_main,
        has_browser,
        activation_events,
        dependencies: strings(o, "extensionDependencies")?,
        extension_pack: strings(o, "extensionPack")?,
        declares_scripts: o.contains_key("scripts"),
        themes: vec![],
        keybindings: vec![],
        languages: vec![],
        snippets: vec![],
        unsupported_points: vec![],
        issues: vec![],
    };
    if !m.activation_events.is_empty() && !m.has_main && !m.has_browser {
        m.issues.push(Issue {
            field: "activationEvents".into(),
            reason: "Activation events without executable entry point",
        });
    }
    if let Some(contributes) = o.get("contributes") {
        let c = root_object(contributes)?;
        let total = c
            .values()
            .map(|v| v.as_array().map_or(1, Vec::len))
            .fold(0usize, usize::saturating_add);
        if c.len() > MAX_ARRAY || total > MAX_CONTRIBUTIONS {
            return Err("Manifest contribution budget exceeded");
        }
        for (name, val) in c {
            if name.len() > MAX_STR || name.chars().any(char::is_control) {
                return Err("Invalid extension-point label");
            }
            match name.as_str() {
                "themes" => push_items(val, name, false, &mut m.themes, &mut m.issues, theme)?,
                "languages" => {
                    push_items(val, name, false, &mut m.languages, &mut m.issues, language)?
                }
                "keybindings" => push_items(
                    val,
                    name,
                    true,
                    &mut m.keybindings,
                    &mut m.issues,
                    keybinding,
                )?,
                "snippets" => {
                    push_items(val, name, false, &mut m.snippets, &mut m.issues, snippet)?
                }
                _ => m.unsupported_points.push(name.to_owned()),
            }
        }
        m.unsupported_points.sort_unstable();
    }
    Ok(m)
}

/// Only Registry::snippet_source can construct this token. A previously inspected
/// manifest does not authorize reading assets on its own: the UI must expose the
/// specific declaration and request a read only after a separate selection.
#[derive(Debug, Clone)]
pub struct SnippetSource {
    directory: Arc<File>,
    root_path: PathBuf,
    declaration: Snippet,
}
impl SnippetSource {
    pub fn display_path(&self) -> PathBuf {
        self.root_path.join(&self.declaration.path)
    }
    pub fn language(&self) -> Option<&str> {
        self.declaration.language.as_deref()
    }
    /// Read UTF-8 data through the original package directory, never through
    /// the display path. Changing a symlink or replacing a directory cannot
    /// redirect the open outside the selected package.
    pub fn read_text(&self) -> io::Result<String> {
        let bytes = read_snippet(self)?;
        String::from_utf8(bytes).map_err(|_| invalid("Snippet catalog must be UTF-8"))
    }
}
/// A selected local extension theme. No public arbitrary-path reader:
/// resolution visits only the selected declaration and validated transitive
/// JSON includes. Every source is bounded and read through the held package
/// directory; code, external token files and unrelated assets stay inert.
#[derive(Debug, Clone)]
pub struct ThemeSource {
    directory: Arc<File>,
    root_path: PathBuf,
    package_id: String,
    declaration: Theme,
}
pub const MAX_THEME_FILE_BYTES: usize = 512 * 1024;

impl ThemeSource {
    pub fn package_id(&self) -> &str { &self.package_id }
    pub fn display_path(&self) -> PathBuf { self.root_path.join(&self.declaration.path) }
    pub fn label(&self) -> &str {
        self.declaration.label.as_deref().or(self.declaration.id.as_deref()).unwrap_or(&self.declaration.path)
    }
    /// Return an immutable-in-practice resolved theme snapshot. The caller
    /// mints a distinct selection generation even when the label/path agree.
    pub fn resolve(&self) -> Result<fe_theme::Theme, fe_theme::Error> {
        let kind = match self.declaration.base {
            BaseTheme::Vs => fe_theme::Kind::Light,
            BaseTheme::VsDark => fe_theme::Kind::Dark,
            BaseTheme::HcBlack => fe_theme::Kind::HighContrastDark,
            BaseTheme::HcLight => fe_theme::Kind::HighContrastLight,
        };
        let mut remaining = fe_theme::MAX_TOTAL_SOURCE_BYTES;
        let mut theme = fe_theme::resolve_owned_sources(&self.declaration.path, kind, |path| {
            if remaining == 0 {
                return Err(invalid("Theme source byte budget exhausted"));
            }
            let bytes = read_anchored_asset(&self.directory, &self.root_path, path, MAX_THEME_FILE_BYTES.min(remaining))?;
            remaining = remaining.saturating_sub(bytes.len());
            String::from_utf8(bytes).map_err(|_| invalid("Theme must be UTF-8 JSON"))
        })?;
        verify_directory(&self.directory, &self.root_path).map_err(|error| fe_theme::Error::SourceRead {
            source: self.declaration.path.clone(), reason: error.to_string(),
        })?;
        // Namespace the stable source ID to the actual package/path, not a
        // spoofable manifest label. The app's generation is still required to
        // distinguish repeated imports of changed bytes from this same path.
        theme.id = format!("{}:{}", self.package_id, self.declaration.path);
        theme.label = self.declaration.label.as_deref()
            .or(self.declaration.id.as_deref())
            .filter(|value| !value.trim().is_empty())
            .or_else(|| (!theme.source_name.trim().is_empty()).then_some(theme.source_name.as_str()))
            .unwrap_or(&self.declaration.path)
            .chars().filter(|c| !c.is_control()).take(160).collect();
        if theme.label.trim().is_empty() {
            theme.label = self.declaration.path.chars().take(160).collect();
        }
        Ok(theme)
    }
}
#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
fn dir_flags() -> rustix::fs::OFlags {
    use rustix::fs::OFlags;
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}
#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
fn open_directory(path: &Path) -> io::Result<File> {
    use rustix::fs::{open, openat, Mode};
    use std::path::Component;
    let mut parts = path.components();
    if parts.next() != Some(Component::RootDir) {
        return Err(invalid("Path must start at local filesystem root"));
    }
    let mut dir = open("/", dir_flags(), Mode::empty())?;
    for part in parts {
        let Component::Normal(name) = part else {
            return Err(invalid("Noncanonical or traversing selected path"));
        };
        dir = openat(&dir, name, dir_flags(), Mode::empty())?;
    }
    Ok(dir.into())
}
#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
fn read_regular_at(dir: &File, name: &std::ffi::OsStr, limit: usize) -> io::Result<Vec<u8>> {
    use rustix::fs::{openat, Mode, OFlags};
    use std::io::Read;
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let file = File::from(openat(dir, name, flags, Mode::empty())?);
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(invalid("Expected a bounded regular file"));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    (&file).take((limit + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(invalid("File byte limit exceeded"));
    }
    // A concurrently rewritten regular file may still parse successfully;
    // never claim an exact snapshot if its metadata changed mid-read.
    use std::os::unix::fs::MetadataExt;
    let after = file.metadata()?;
    if (metadata.dev(), metadata.ino(), metadata.len(), metadata.mtime(), metadata.mtime_nsec(), metadata.ctime(), metadata.ctime_nsec())
        != (after.dev(), after.ino(), after.len(), after.mtime(), after.mtime_nsec(), after.ctime(), after.ctime_nsec()) {
        return Err(invalid("Selected file changed while reading"));
    }
    Ok(bytes)
}
#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
fn read_manifest(path: &Path) -> io::Result<(File, Vec<u8>)> {
    if !path.is_absolute() || path.file_name().and_then(|n| n.to_str()) != Some("package.json") {
        return Err(invalid("Select an absolute package.json path"));
    }
    let dir = open_directory(path.parent().ok_or_else(|| invalid("Missing package directory"))?)?;
    let bytes = read_regular_at(&dir, "package.json".as_ref(), MAX_MANIFEST_BYTES)?;
    Ok((dir, bytes))
}
pub const MAX_SNIPPET_BYTES: usize = 512 * 1024;
fn read_snippet(source: &SnippetSource) -> io::Result<Vec<u8>> {
    if !matches!(Path::new(&source.declaration.path).extension().and_then(|s| s.to_str()),
        Some("code-snippets" | "jsonc" | "json")) {
        return Err(invalid("Select a declared JSON, JSONC or .code-snippets catalog"));
    }
    read_anchored_asset(&source.directory, &source.root_path, &source.declaration.path, MAX_SNIPPET_BYTES)
}
#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
fn verify_directory(directory: &File, root_path: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let held = directory.metadata()?;
    let named = open_directory(root_path)?.metadata()?;
    if (named.dev(), named.ino()) != (held.dev(), held.ino()) {
        return Err(invalid("Selected package directory changed; inspect the manifest again"));
    }
    Ok(())
}
#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
fn read_anchored_asset(directory: &File, root_path: &Path, path: &str, limit: usize) -> io::Result<Vec<u8>> {
    use rustix::fs::{openat, Mode};
    use std::path::Component;
    if relative_path(path.to_owned()).as_deref() != Ok(path) {
        return Err(invalid("Noncanonical relative asset path"));
    }
    verify_directory(directory, root_path)?;
    let mut dir = directory.try_clone()?;
    let mut parts = Path::new(path).components().peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else { return Err(invalid("Invalid asset path")); };
        if parts.peek().is_none() {
            let data = read_regular_at(&dir, name, limit)?;
            verify_directory(directory, root_path)?;
            return Ok(data);
        }
        dir = openat(&dir, name, dir_flags(), Mode::empty())?.into();
    }
    Err(invalid("Missing asset path"))
}
#[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
fn read_manifest(_path: &Path) -> io::Result<(File, Vec<u8>)> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "Anchored manifest reading is not supported on this platform"))
}
#[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
fn read_anchored_asset(_directory: &File, _root: &Path, _path: &str, _limit: usize) -> io::Result<Vec<u8>> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "Anchored extension asset reading is not supported on this platform"))
}
#[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
fn verify_directory(_directory: &File, _root: &Path) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "Anchored directory verification is not supported on this platform"))
}
