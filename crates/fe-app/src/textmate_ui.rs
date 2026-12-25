//! Persistent background TextMate syntax worker. It does not inspect the
//! workspace filesystem, launch extensions, or hold a full contiguous rope.
use eframe::egui;
use fe_buffer::Document;
use fe_theme::{Style, Theme, ThemeKey, ThemeSnapshot};
use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    time::{Duration, Instant},
};

const QUIET: Duration = Duration::from_millis(120);
const MAX_ISSUES: usize = 16;
const MAX_STYLE_CACHE: usize = 4096;
// The actual editor-group model allows 16 visible leaves. A smaller LRU
// would perpetually evict visible distinct copies on every paint. One copy
// is shared by any number of its views, and at most one result/job per copy.
const MAX_COPY_CACHE: usize = fe_editor_groups::MAX_GROUPS;
// Limit the resolved style output, not the upstream grammar engine. Even a
// worst-case 16-copy cache retains at most 16 * 8192 StyledToken entries
// and 16 * 64 KiB source prefixes (plus one in-flight bounded job).
const MAX_UI_TOKENS: usize = 8192;
const POLL: Duration = Duration::from_millis(70);

#[derive(Clone, Debug, Eq, PartialEq)]
struct Key {
    tab: u64,
    instance: u64,
    epoch: u64,
    path: PathBuf,
    theme: ThemeKey,
}

impl Key {
    fn matches(&self, tab: u64, instance: u64, epoch: u64, path: &Path, theme: ThemeKey) -> bool {
        self.tab == tab
            && self.instance == instance
            && self.epoch == epoch
            && self.path == path
            && self.theme == theme
    }
}

#[derive(Clone, Debug)]
pub struct StyledToken {
    /// Original UTF-8 document byte coordinates, not scalar/UTF-16 offsets.
    pub range: Range<usize>,
    /// Resolved from actual pinned theme scope selectors on the syntax worker.
    pub style: Style,
}

#[derive(Clone, Debug)]
pub struct StyledHighlight {
    pub label: String,
    pub language: String,
    pub backend: &'static str,
    pub tokens: Vec<StyledToken>,
    pub issues: Vec<String>,
    pub limited: Option<String>,
    /// Tokens cover only this bounded source prefix. Render everything beyond
    /// the prefix with ordinary editor foreground; don't pretend it is parsed.
    pub covered_bytes: usize,
    source_prefix: String,
    source_len: usize,
}

impl StyledHighlight {
    /// Guard against same-frame TextEdit layout calls after a mutation.
    /// No pre-edit style spans are reused for changed source bytes.
    pub fn matches_text(&self, text: &str) -> bool {
        self.source_len == text.len() && text.as_bytes().starts_with(self.source_prefix.as_bytes())
    }
}

struct Job {
    key: Key,
    theme: ThemeSnapshot,
    // Retain only the bounded immutable prefix, never an entire persistent
    // rope root for a closed or rapidly edited document.
    source: String,
    bytes: usize,
}
struct Reply {
    key: Key,
    output: StyledHighlight,
}
struct Worker {
    tx: SyncSender<Job>,
    rx: Receiver<Reply>,
}

struct Queued {
    order: u64,
    job: Job,
}

struct CopyEntry {
    key: Key,
    touched: u64,
    // Reset only for this copy's new exact revision/path/theme.
    quiet_since: Instant,
    queued: Option<Queued>,
    ready: Option<StyledHighlight>,
}

#[derive(Default)]
pub struct TextMateUi {
    active_theme: Option<ThemeKey>,
    worker: Option<Worker>,
    running: Option<Key>,
    // One in-flight job may outlive explicit retirement. Keep its worker
    // permit until the reply arrives, but never publish that retired flight
    // even if an identical key is admitted again before it completes.
    running_retired: bool,
    copies: Vec<CopyEntry>,
    clock: u64,
    failure: Option<String>,
    #[cfg(test)]
    submissions: usize,
    #[cfg(test)]
    publications: usize,
}

fn prefix(doc: &Document) -> String {
    let mut result = String::with_capacity(fe_textmate::MAX_BYTES.min(doc.len_bytes()));
    for chunk in doc.chunks() {
        let mut count = (fe_textmate::MAX_BYTES - result.len()).min(chunk.len());
        while !chunk.is_char_boundary(count) {
            count -= 1;
        }
        result.push_str(&chunk[..count]);
        if count < chunk.len() || result.len() == fe_textmate::MAX_BYTES {
            break;
        }
    }
    result
}

fn unavailable(issue: String) -> StyledHighlight {
    StyledHighlight {
        label: "Plain Text".into(),
        language: "plaintext".into(),
        backend: fe_textmate::REGEX_BACKEND,
        tokens: Vec::new(),
        issues: vec![issue],
        limited: None,
        covered_bytes: 0,
        source_prefix: String::new(),
        source_len: 0,
    }
}

fn styled(
    engine: &mut fe_textmate::Engine,
    key: &Key,
    source: String,
    bytes: usize,
    theme: &Theme,
) -> StyledHighlight {
    let Some(language) = engine.language_for(
        &key.path,
        source
            .split_once('\n')
            .map(|(line, _)| line)
            .or(Some(source.as_str())),
    ) else {
        return StyledHighlight {
            label: "Plain Text".into(),
            language: "plaintext".into(),
            backend: fe_textmate::REGEX_BACKEND,
            tokens: Vec::new(),
            issues: Vec::new(),
            limited: None,
            covered_bytes: 0,
            source_prefix: source,
            source_len: bytes,
        };
    };
    let label = language.aliases.first().unwrap_or(&language.id).clone();
    let language = language.id.clone();
    let raw = engine.highlight_with_timeout(&language, &source, Duration::from_millis(1500));
    resolve_highlight(label, language, source, bytes, raw, theme)
}

fn resolve_highlight(
    label: String,
    language: String,
    source: String,
    bytes: usize,
    raw: fe_textmate::Highlight,
    theme: &Theme,
) -> StyledHighlight {
    let mut issues = raw
        .warnings
        .iter()
        .take(MAX_ISSUES)
        .map(|issue| issue.chars().take(240).collect())
        .collect::<Vec<_>>();
    if raw.warnings.len() > MAX_ISSUES {
        issues.push(format!(
            "{} more grammar diagnostics",
            raw.warnings.len() - MAX_ISSUES
        ));
    }
    let mut limited = raw
        .limited
        .or_else(|| (source.len() < bytes).then(|| "bounded document-prefix highlighting".into()));
    let mut covered_bytes = source.len();
    let mut styles = HashMap::<Vec<String>, Style>::new();
    let mut tokens = Vec::<StyledToken>::new();
    for token in raw.tokens {
        // Never forward malformed ranges to layout, even if a backend
        // regression produced them. This also covers synthetic end-newlines.
        if token.range.end > source.len()
            || token.range.start >= token.range.end
            || !source.is_char_boundary(token.range.start)
            || !source.is_char_boundary(token.range.end)
        {
            continue;
        }
        let style = match styles.get(&token.scopes) {
            Some(&style) => style,
            None => {
                let stack = token.scopes.iter().map(String::as_str).collect::<Vec<_>>();
                let mut style = theme.resolve_scope(&stack);
                style.foreground = Some(
                    style
                        .foreground
                        .unwrap_or_else(|| theme.editor_foreground()),
                );
                if styles.len() < MAX_STYLE_CACHE {
                    styles.insert(token.scopes, style);
                }
                style
            }
        };
        if let Some(last) = tokens.last_mut() {
            if last.range.end == token.range.start && last.style == style {
                last.range.end = token.range.end;
                continue;
            }
        }
        if tokens.len() == MAX_UI_TOKENS {
            covered_bytes = token.range.start;
            let reason = "resolved style span budget";
            limited = Some(match limited {
                Some(previous) => format!("{previous}; {reason}"),
                None => reason.into(),
            });
            break;
        }
        tokens.push(StyledToken {
            range: token.range,
            style,
        });
    }
    StyledHighlight {
        label,
        language,
        backend: fe_textmate::REGEX_BACKEND,
        tokens,
        issues,
        limited,
        covered_bytes,
        source_prefix: source,
        source_len: bytes,
    }
}

fn start(ctx: &egui::Context) -> std::io::Result<Worker> {
    let (tx, jobs) = mpsc::sync_channel::<Job>(1);
    let (results, rx) = mpsc::sync_channel::<Reply>(1);
    let ctx = ctx.clone();
    std::thread::Builder::new()
        .name("fe-textmate".into())
        .spawn(move || {
            // Engine owns thread-local regex state. No per-frame construction,
            // no Send assertion for the optional native bindings.
            let mut engine = fe_textmate::Engine::bundled();
            while let Ok(Job { key, theme, source, bytes }) = jobs.recv() {
                // The snapshot is immutable and shares the exact generation
                // used by the workbench. Never resolve a theme by its label
                // or reload theme assets here.
                debug_assert_eq!(theme.key(), key.theme);
                let output = match &mut engine {
                    Ok(engine) => styled(engine, &key, source, bytes, theme.resolved()),
                    Err(error) => unavailable(format!("TextMate catalog unavailable: {error}")),
                };
                if results.send(Reply { key, output }).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        })?;
    Ok(Worker { tx, rx })
}

impl TextMateUi {
    /// One active rendering generation for the whole workbench. Retire old
    /// cached/queued results before accepting any delayed reply, including
    /// passive copies not yet painted in the new theme's first frame.
    pub fn activate_theme(&mut self, theme: ThemeKey) {
        if self.active_theme == Some(theme) { return; }
        self.active_theme = Some(theme);
        self.copies.clear();
        if self.running.is_some() { self.running_retired = true; }
    }

    /// Immediately release cached output and pending prefix for a retired
    /// canonical working copy. The serial worker can finish its current
    /// bounded grammar call, but that retired reply will not be published.
    pub fn forget(&mut self, copy: u64) {
        self.copies.retain(|entry| entry.key.tab != copy);
        if self.running.as_ref().is_some_and(|key| key.tab == copy) {
            self.running_retired = true;
        }
    }

    /// Request the current state of one canonical working copy. All visible
    /// views of it use the same copy ID. Debounce clocks, pending prefixes
    /// and ready results are independent of other copies' repaint order.
    pub fn request(
        &mut self,
        ctx: &egui::Context,
        tab: u64,
        path: &Path,
        doc: &Document,
        theme: &ThemeSnapshot,
    ) {
        self.request_at(ctx, tab, path, doc, theme, Instant::now());
    }

    fn request_at(
        &mut self,
        ctx: &egui::Context,
        tab: u64,
        path: &Path,
        doc: &Document,
        theme: &ThemeSnapshot,
        now: Instant,
    ) {
        // Invalidate this copy's obsolete result/queue *before* considering
        // a reply. An older in-flight result may arrive in this exact frame.
        self.activate_theme(theme.key());
        let index = self.touch(tab, path, doc, theme.key(), now);
        self.receive();

        if self.failure.is_none() {
            let copy = &mut self.copies[index];
            let elapsed = now.saturating_duration_since(copy.quiet_since);
            if copy.ready.is_none()
                && copy.queued.is_none()
                && self.running.as_ref() != Some(&copy.key)
                && elapsed >= QUIET
            {
                // Capture once after the quiet period, not on each repaint
                // or intermediate keystroke. A prefix follows the exact key
                // and is dropped immediately if that copy changes or evicts.
                copy.queued = Some(Queued {
                    order: self.clock,
                    job: Job {
                        key: copy.key.clone(),
                        theme: theme.clone(),
                        source: prefix(doc),
                        bytes: doc.len_bytes(),
                    },
                });
            }
            // Any requesting view may drain completed work and schedule the
            // oldest queued copy. A cached active pane cannot starve a quiet
            // passive pane just because it is always drawn first.
            self.dispatch(ctx);
        }

        if let Some(issue) = &self.failure {
            let copy = &mut self.copies[index];
            if copy.ready.is_none() {
                copy.ready = Some(unavailable(issue.clone()));
            }
            return;
        }
        if self.running.is_some() || self.copies.iter().any(|copy| copy.queued.is_some()) {
            ctx.request_repaint_after(POLL);
        }
        let copy = &self.copies[index];
        if copy.ready.is_none() && self.running.as_ref() != Some(&copy.key) && copy.queued.is_none()
        {
            // Do not enqueue a copy that stopped being painted before its
            // quiet interval. No old snapshot is retained for that copy.
            let left = QUIET.saturating_sub(now.saturating_duration_since(copy.quiet_since));
            if !left.is_zero() {
                ctx.request_repaint_after(left);
            }
        }
    }

    fn touch(
        &mut self,
        tab: u64,
        path: &Path,
        doc: &Document,
        theme: ThemeKey,
        now: Instant,
    ) -> usize {
        self.clock = self.clock.saturating_add(1);
        let instance = doc.instance_id();
        let epoch = doc.change_epoch();
        let new_key = || Key {
            tab,
            instance,
            epoch,
            path: path.into(),
            theme,
        };
        if let Some(index) = self.copies.iter().position(|entry| entry.key.tab == tab) {
            let copy = &mut self.copies[index];
            copy.touched = self.clock;
            if !copy.key.matches(tab, instance, epoch, path, theme) {
                *copy = CopyEntry {
                    key: new_key(),
                    touched: self.clock,
                    quiet_since: now,
                    queued: None,
                    ready: None,
                };
            }
            return index;
        }
        if self.copies.len() == MAX_COPY_CACHE {
            let oldest = self
                .copies
                .iter()
                .enumerate()
                .min_by_key(|(_, c)| c.touched)
                .expect("nonempty copy cache")
                .0;
            let evicted = self.copies[oldest].key.tab;
            self.forget(evicted);
            // Finish an evicted in-flight copy once without publication;
            // never start a second worker to compensate for retirement.
        }
        self.copies.push(CopyEntry {
            key: new_key(),
            touched: self.clock,
            quiet_since: now,
            queued: None,
            ready: None,
        });
        self.copies.len() - 1
    }

    fn fail(&mut self, issue: String) {
        self.failure = Some(issue);
        self.worker = None;
        self.running = None;
        self.running_retired = false;
        for copy in &mut self.copies {
            copy.queued = None;
        }
    }

    fn receive(&mut self) {
        let Some(worker) = &self.worker else {
            return;
        };
        match worker.rx.try_recv() {
            Ok(reply) => {
                let retired = std::mem::take(&mut self.running_retired);
                if self.running.take().as_ref() == Some(&reply.key) && !retired {
                    if let Some(copy) = self.copies.iter_mut().find(|c| c.key == reply.key) {
                        copy.ready = Some(reply.output);
                        #[cfg(test)]
                        {
                            self.publications += 1;
                        }
                    }
                }
            }
            Err(TryRecvError::Disconnected) => {
                self.fail("TextMate background worker unavailable".into());
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    fn dispatch(&mut self, ctx: &egui::Context) {
        if self.running.is_some() || self.failure.is_some() {
            return;
        }
        let Some(index) = self
            .copies
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.queued.as_ref().map(|q| (i, q.order)))
            .min_by_key(|(_, order)| *order)
            .map(|(i, _)| i)
        else {
            return;
        };
        if self.worker.is_none() {
            match start(ctx) {
                Ok(worker) => self.worker = Some(worker),
                Err(error) => {
                    self.fail(format!("TextMate worker start: {error}"));
                    return;
                }
            }
        }
        let Queued { order, job } = self.copies[index]
            .queued
            .take()
            .expect("selected queued job");
        let key = job.key.clone();
        if let Some(worker) = &self.worker {
            match worker.tx.try_send(job) {
                Ok(()) => {
                    self.running = Some(key);
                    self.running_retired = false;
                    #[cfg(test)]
                    {
                        self.submissions += 1;
                    }
                }
                Err(TrySendError::Full(job)) => {
                    // Unexpected with one in-flight job, but don't lose the
                    // queue's FIFO position or mistake backpressure for loss.
                    self.copies[index].queued = Some(Queued { order, job });
                }
                Err(TrySendError::Disconnected(_)) => {
                    self.fail("TextMate worker submission failed".into());
                }
            }
        }
    }

    /// Full copy identity validation at paint time, including Save As and
    /// theme changes that need not increment the underlying edit epoch.
    pub fn for_revision(
        &self,
        tab: u64,
        instance: u64,
        epoch: u64,
        path: &Path,
        theme: ThemeKey,
    ) -> Option<&StyledHighlight> {
        if self.active_theme != Some(theme) { return None; }
        self.copies
            .iter()
            .find(|entry| entry.key.matches(tab, instance, epoch, path, theme))
            .and_then(|copy| copy.ready.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fe_theme::Builtin;

    fn key(tab: u64, doc: &Document, path: &str, theme: Builtin) -> Key {
        Key {
            tab,
            instance: doc.instance_id(),
            epoch: doc.change_epoch(),
            path: path.into(),
            theme: ThemeKey::Builtin(theme),
        }
    }
    fn get<'a>(ui: &'a TextMateUi, key: &Key) -> Option<&'a StyledHighlight> {
        ui.for_revision(key.tab, key.instance, key.epoch, &key.path, key.theme)
    }
    fn request(ui: &mut TextMateUi, ctx: &egui::Context, key: &Key, doc: &Document, at: Instant) {
        let ThemeKey::Builtin(theme) = key.theme else { panic!("fixture needs explicit local snapshot") };
        static BUILTINS: std::sync::OnceLock<[ThemeSnapshot; 10]> = std::sync::OnceLock::new();
        let catalog = BUILTINS.get_or_init(|| Builtin::ALL.map(|which| ThemeSnapshot::builtin(which).unwrap()));
        let snapshot = catalog.iter().find(|snapshot| snapshot.builtin_id() == Some(theme)).unwrap();
        ui.request_at(ctx, key.tab, &key.path, doc, snapshot, at);
    }
    // Deterministic worker-channel harness for exact delayed/stale results.
    // The separate integration test below also runs the real worker + engine.
    fn stub() -> (TextMateUi, Receiver<Job>, SyncSender<Reply>) {
        let (tx, jobs) = mpsc::sync_channel(1);
        let (replies, rx) = mpsc::sync_channel(1);
        (
            TextMateUi {
                worker: Some(Worker { tx, rx }),
                ..Default::default()
            },
            jobs,
            replies,
        )
    }

    #[test]
    fn bounded_prefix_and_actual_scope_style_without_gui() {
        let doc = Document::from(".demo { color: red; }\n");
        let theme_id = Builtin::Dark2026;
        let theme = theme_id.load().unwrap();
        let mut engine = fe_textmate::Engine::bundled().unwrap();
        let result = styled(
            &mut engine,
            &key(7, &doc, "main.css", theme_id),
            prefix(&doc),
            doc.len_bytes(),
            &theme,
        );
        assert_eq!(result.language, "css");
        assert_eq!(result.covered_bytes, doc.len_bytes());
        assert!(result.matches_text(&doc.to_string()));
        assert!(!result.matches_text(".demo { color: tan; }\n"));
        let expected = theme
            .resolve_scope(&["source.css", "support.type.property-name.css"])
            .foreground;
        if let Some(expected) = expected {
            let text = doc.to_string();
            assert!(result
                .tokens
                .iter()
                .any(|t| text[t.range.clone()].contains("color")
                    && t.style.foreground == Some(expected)));
        }
        let large =
            Document::from(format!("{}é🦀", "x".repeat(fe_textmate::MAX_BYTES - 1)).as_str());
        let sliced = prefix(&large);
        assert_eq!(sliced.len(), fe_textmate::MAX_BYTES - 1);
    }

    #[test]
    fn two_real_fallback_documents_survive_interleaved_repaint_and_shared_views() {
        let ctx = egui::Context::default();
        let mut ui = TextMateUi::default();
        let theme_id = Builtin::Dark2026;
        let css = ".demo { color: red; }\n";
        let markdown = "# Heading\n\n**bold**\n";
        let a = Document::from(css);
        let b = Document::from(markdown);
        let ka = key(19, &a, "one.css", theme_id);
        let kb = key(20, &b, "two.md", theme_id);
        let base = Instant::now();
        for i in 0..10 {
            let at = base + Duration::from_millis(i * 20);
            request(&mut ui, &ctx, &ka, &a, at);
            request(&mut ui, &ctx, &kb, &b, at);
            // Another view of the exact same working copy; no new job.
            request(&mut ui, &ctx, &ka, &a, at);
        }
        let begin = Instant::now();
        while get(&ui, &ka).is_none() || get(&ui, &kb).is_none() {
            assert!(
                begin.elapsed() < Duration::from_secs(12),
                "both real grammar replies must become ready"
            );
            let at = base + QUIET + Duration::from_millis(100) + begin.elapsed();
            request(&mut ui, &ctx, &ka, &a, at);
            request(&mut ui, &ctx, &kb, &b, at);
            std::thread::sleep(Duration::from_millis(5));
        }
        let theme = theme_id.load().unwrap();
        let mut engine = fe_textmate::Engine::bundled().unwrap();
        for (k, src, language, marker, scope) in [
            (&ka, css, "css", "color", "support.type.property-name.css"),
            (
                &kb,
                markdown,
                "markdown",
                "Heading",
                "entity.name.section.markdown",
            ),
        ] {
            let output = get(&ui, k).unwrap();
            assert_eq!(output.language, language);
            assert!(output.matches_text(src));
            let raw = engine.highlight(language, src);
            let token = raw
                .tokens
                .iter()
                .find(|t| {
                    src[t.range.clone()].contains(marker) && t.scopes.iter().any(|s| s == scope)
                })
                .unwrap_or_else(|| panic!("missing exact {language} {marker} {scope}"));
            let stack = token.scopes.iter().map(String::as_str).collect::<Vec<_>>();
            let mut expected = theme.resolve_scope(&stack);
            expected.foreground = Some(
                expected
                    .foreground
                    .unwrap_or_else(|| theme.editor_foreground()),
            );
            assert!(
                output
                    .tokens
                    .iter()
                    .any(|t| t.range.start <= token.range.start
                        && t.range.end >= token.range.end
                        && t.style == expected),
                "ready styled marker must resolve the actual pinned {language} scope"
            );
        }
        let at = base + Duration::from_secs(15);
        for _ in 0..10 {
            request(&mut ui, &ctx, &ka, &a, at);
            request(&mut ui, &ctx, &kb, &b, at);
            request(&mut ui, &ctx, &ka, &a, at);
        }
        assert_eq!(ui.submissions, 2);
        assert_eq!(ui.publications, 2);
        assert!(ui.running.is_none());
        assert_eq!(ui.copies.len(), 2);
        assert!(ui
            .copies
            .iter()
            .all(|c| c.queued.is_none() && c.ready.is_some()));
    }

    fn local_theme(color: &str) -> ThemeSnapshot {
        let source = format!(r#"{{"name":"Same custom label","colors":{{"editor.foreground":"{color}"}},"tokenColors":[{{"scope":"support.type.property-name.css","settings":{{"foreground":"{color}"}}}}]}}"#);
        ThemeSnapshot::imported(fe_theme::resolve_sources("theme.json", fe_theme::Kind::Dark, |_| Some(source.as_str())).unwrap())
    }

    #[test]
    fn local_theme_generation_retires_all_old_copies_before_a_delayed_reply() {
        let ctx = egui::Context::default();
        let (mut ui, jobs, replies) = stub();
        let a = Document::from(".a { color: red; }");
        let b = Document::from(".b { margin: 0; }");
        let old = local_theme("#ff0000");
        let new = local_theme("#00ff00");
        assert_eq!(old.resolved().id, new.resolved().id);
        assert_eq!(old.label(), new.label());
        assert_ne!(old.key(), new.key());
        let base = Instant::now();
        for (tab, path, doc) in [(1,"a.css",&a),(2,"b.css",&b)] {
            ui.request_at(&ctx, tab, Path::new(path), doc, &old, base);
            ui.request_at(&ctx, tab, Path::new(path), doc, &old, base + QUIET);
        }
        let delayed = jobs.try_recv().expect("old generation has one in-flight job");
        assert_eq!(delayed.theme.key(), old.key());
        assert!(ui.copies.iter().any(|entry| entry.queued.is_some()));
        // The active generation globally retires even passive copies which
        // have not been requested yet in the current frame.
        ui.activate_theme(new.key());
        assert!(ui.copies.is_empty());
        assert!(ui.running_retired);
        replies.try_send(Reply { key:delayed.key, output:unavailable("stale color".into()) }).ok().unwrap();
        ui.request_at(&ctx, 1, Path::new("a.css"), &a, &new, base + QUIET + POLL);
        assert_eq!(ui.publications, 0);
        assert!(ui.for_revision(1, a.instance_id(), a.change_epoch(), Path::new("a.css"), old.key()).is_none());
        ui.request_at(&ctx, 1, Path::new("a.css"), &a, &new, base + 2*QUIET + POLL);
        let current = jobs.try_recv().expect("new exact theme gets its own job");
        assert_eq!(current.theme.key(), new.key());
        assert_eq!(current.theme.resolved().editor_foreground(), fe_theme::Color::from_hex("#00ff00").unwrap());
        let mut engine = fe_textmate::Engine::bundled().unwrap();
        let output = styled(&mut engine, &current.key, current.source, current.bytes, current.theme.resolved());
        replies.try_send(Reply { key: current.key, output }).ok().unwrap();
        ui.request_at(&ctx, 1, Path::new("a.css"), &a, &new, base + 2*QUIET + 2*POLL);
        let ready = ui.for_revision(1, a.instance_id(), a.change_epoch(), Path::new("a.css"), new.key()).unwrap();
        assert!(ready.tokens.iter().any(|t| t.style.foreground == fe_theme::Color::from_hex("#00ff00")));
        assert_eq!(ui.publications, 1);
    }

    #[test]
    fn changed_epoch_path_and_theme_discard_delayed_reply_before_publication() {
        let ctx = egui::Context::default();
        let (mut ui, jobs, replies) = stub();
        let mut doc = Document::from("body { color: red; }");
        let old = key(1, &doc, "x.css", Builtin::Dark2026);
        let base = Instant::now();
        request(&mut ui, &ctx, &old, &doc, base);
        request(&mut ui, &ctx, &old, &doc, base + QUIET);
        let old_job = jobs.try_recv().expect("stable old key was dispatched");
        assert_eq!(old_job.key, old);
        assert!(doc.replace_text("# Heading"));
        let fresh = key(1, &doc, "x.md", Builtin::Light2026);
        assert_ne!(old.epoch, fresh.epoch);
        // A delayed reply happens to arrive immediately before new request.
        assert!(replies
            .try_send(Reply {
                key: old_job.key,
                output: unavailable("obsolete".into())
            })
            .is_ok());
        let changed = base + QUIET + Duration::from_millis(5);
        request(&mut ui, &ctx, &fresh, &doc, changed);
        assert!(get(&ui, &old).is_none());
        assert!(get(&ui, &fresh).is_none());
        assert_eq!(ui.publications, 0);
        assert!(
            jobs.try_recv().is_err(),
            "fresh edit must debounce independently"
        );
        request(&mut ui, &ctx, &fresh, &doc, changed + QUIET);
        let new_job = jobs.try_recv().expect("latest exact key dispatched");
        assert_eq!(new_job.key, fresh);
        assert_eq!(new_job.source, "# Heading");
        assert!(replies
            .try_send(Reply {
                key: new_job.key,
                output: unavailable("fresh".into())
            })
            .is_ok());
        request(&mut ui, &ctx, &fresh, &doc, changed + QUIET + POLL);
        assert_eq!(get(&ui, &fresh).unwrap().issues, vec!["fresh"]);
        assert!(get(&ui, &old).is_none());
        let wrong_instance = key(1, &Document::from("# Heading"), "x.md", Builtin::Light2026);
        assert!(get(&ui, &wrong_instance).is_none());
        assert!(ui
            .for_revision(
                1,
                fresh.instance,
                fresh.epoch + 1,
                Path::new("x.md"),
                fresh.theme
            )
            .is_none());
        assert!(ui
            .for_revision(
                1,
                fresh.instance,
                fresh.epoch,
                Path::new("x.css"),
                fresh.theme
            )
            .is_none());
        assert!(ui
            .for_revision(
                1,
                fresh.instance,
                fresh.epoch,
                Path::new("x.md"),
                ThemeKey::Builtin(Builtin::Dark2026)
            )
            .is_none());
        assert_eq!(ui.submissions, 2);
        assert_eq!(ui.publications, 1);
    }

    #[test]
    fn bounded_visible_copy_queue_and_fifo_survive_lru_eviction() {
        let ctx = egui::Context::default();
        let (mut ui, jobs, replies) = stub();
        let doc = Document::from("x".repeat(fe_textmate::MAX_BYTES + 1024).as_str());
        let base = Instant::now();
        for tab in 1..=MAX_COPY_CACHE as u64 {
            request(
                &mut ui,
                &ctx,
                &key(tab, &doc, "cache.css", Builtin::Dark2026),
                &doc,
                base,
            );
        }
        for tab in 1..=MAX_COPY_CACHE as u64 {
            let k = key(tab, &doc, "cache.css", Builtin::Dark2026);
            request(&mut ui, &ctx, &k, &doc, base + QUIET);
            request(&mut ui, &ctx, &k, &doc, base + QUIET);
        }
        let old = jobs.try_recv().expect("only first queued job is in flight");
        assert_eq!(old.key.tab, 1);
        assert_eq!(old.source.len(), fe_textmate::MAX_BYTES);
        assert_eq!(old.bytes, doc.len_bytes());
        assert!(jobs.try_recv().is_err());
        assert_eq!(ui.copies.len(), MAX_COPY_CACHE);
        let queued = ui
            .copies
            .iter()
            .filter_map(|c| c.queued.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(queued.len(), MAX_COPY_CACHE - 1);
        assert!(queued
            .iter()
            .all(|q| q.job.source.len() <= fe_textmate::MAX_BYTES));
        assert!(
            queued
                .iter()
                .map(|q| q.job.source.capacity())
                .sum::<usize>()
                <= MAX_COPY_CACHE * fe_textmate::MAX_BYTES
        );
        let extra = key(
            MAX_COPY_CACHE as u64 + 1,
            &doc,
            "new.css",
            Builtin::Dark2026,
        );
        request(&mut ui, &ctx, &extra, &doc, base + QUIET);
        assert_eq!(ui.copies.len(), MAX_COPY_CACHE);
        assert!(ui.copies.iter().all(|c| c.key.tab != old.key.tab));
        assert!(replies
            .try_send(Reply {
                key: old.key.clone(),
                output: unavailable("evicted".into())
            })
            .is_ok());
        request(&mut ui, &ctx, &extra, &doc, base + QUIET + POLL);
        assert!(get(&ui, &old.key).is_none());
        assert_eq!(ui.publications, 0);
        let next = jobs
            .try_recv()
            .expect("oldest queued copy is eligible independent of current request");
        assert_eq!(next.key.tab, 2);
        assert_eq!(ui.submissions, 2);
        assert!(jobs.try_recv().is_err());
    }

    #[test]
    fn forgetting_copy_releases_pending_cached_and_inflight_generation() {
        let ctx = egui::Context::default();
        let (mut ui, jobs, replies) = stub();
        let doc = Document::from(".a { color: red; }");
        let a = key(1, &doc, "a.css", Builtin::Dark2026);
        let b = key(2, &doc, "b.css", Builtin::Dark2026);
        let base = Instant::now();
        for k in [&a, &b] {
            request(&mut ui, &ctx, k, &doc, base);
            request(&mut ui, &ctx, k, &doc, base + QUIET);
        }
        let retired = jobs.try_recv().expect("A in flight");
        assert_eq!(retired.key, a);
        assert!(ui.copies.iter().any(|c| c.key == b && c.queued.is_some()));
        ui.forget(b.tab);
        assert!(!ui.copies.iter().any(|c| c.key == b));
        ui.forget(a.tab);
        assert!(ui.copies.is_empty());
        assert!(ui.running_retired);
        assert_eq!(ui.running.as_ref(), Some(&a));
        // Even an identical re-admitted doc instance/epoch/path cannot
        // resurrect the retired generation's output. A reload with a new
        // doc instance also fails ordinary exact-key validation.
        let readmit = base + QUIET + POLL;
        request(&mut ui, &ctx, &a, &doc, readmit);
        request(&mut ui, &ctx, &a, &doc, readmit + QUIET);
        assert!(
            jobs.try_recv().is_err(),
            "retired flight still holds single worker permit"
        );
        assert!(replies
            .try_send(Reply {
                key: retired.key,
                output: unavailable("retired".into())
            })
            .is_ok());
        request(&mut ui, &ctx, &a, &doc, readmit + QUIET);
        assert!(get(&ui, &a).is_none());
        assert_eq!(ui.publications, 0);
        let current = jobs
            .try_recv()
            .expect("newly admitted generation gets its own job");
        assert_eq!(current.key, a);
        assert!(replies
            .try_send(Reply {
                key: current.key,
                output: unavailable("current".into())
            })
            .is_ok());
        request(&mut ui, &ctx, &a, &doc, readmit + QUIET + POLL);
        assert_eq!(get(&ui, &a).unwrap().issues, vec!["current"]);
        assert_eq!(ui.submissions, 2);
        assert_eq!(ui.publications, 1);
        ui.forget(a.tab);
        assert!(get(&ui, &a).is_none());
        assert!(ui.copies.is_empty());
    }

    #[test]
    fn resolved_span_budget_is_explicit_and_never_styles_uncovered_tail() {
        let theme = Builtin::Dark2026.load().unwrap();
        // Alternating actual theme scopes force separate resolved spans.
        let total = MAX_UI_TOKENS + 3;
        let source = "a".repeat(total);
        let raw = fe_textmate::Highlight {
            tokens: (0..total)
                .map(|i| fe_textmate::Token {
                    range: i..i + 1,
                    scopes: vec![if i % 2 == 0 {
                        "comment.line"
                    } else {
                        "string.quoted"
                    }
                    .into()],
                })
                .collect(),
            ..Default::default()
        };
        let result = resolve_highlight(
            "test".into(),
            "test".into(),
            source.clone(),
            total,
            raw,
            &theme,
        );
        assert_eq!(result.tokens.len(), MAX_UI_TOKENS);
        assert_eq!(result.covered_bytes, MAX_UI_TOKENS);
        assert!(result
            .limited
            .as_deref()
            .unwrap()
            .contains("resolved style span budget"));
        assert_eq!(
            result.tokens.last().unwrap().range.end,
            result.covered_bytes
        );
        assert!(result.matches_text(&source));
    }
}
