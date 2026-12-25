# Fe Code built-in color themes

All ten original theme JSON files and the package manifest/localized theme
labels were copied byte-for-byte from the user's local Microsoft Code OSS
checkout revision `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`,
`extensions/theme-defaults/`. The upstream extension says MIT; the original
Code OSS license is included as `UPSTREAM-LICENSE.txt`. File digests are in
`upstream/SHA256SUMS`. The manifest is provenance for the color theme names
and paths, not an installed VS Code extension (no file icons or other
extension assets are shipped by this crate).

The Rust implementation adapts:

- `src/vs/workbench/services/themes/common/colorThemeData.ts`:
  include-first recursion, child color overrides and `"default"` removal,
  append text/semantic rules in source order, semanticHighlighting OR,
  simple TextMate probe scoring and later-equal-score override.
- `src/vs/platform/theme/common/tokenClassificationRegistry.ts`:
  explicit semantic token type/modifier/language scoring.
- `src/vs/platform/theme/common/colors/editorColors.ts` and
  `colors/baseColors.ts`: editor background/foreground registry defaults
  when the theme does not explicitly define them.

## API

- `Builtin::ALL`: Dark/Light 2026, Dark/Light Modern, Dark+/Light+,
  Visual Studio Dark/Light, High Contrast Dark/Light.
- `Builtin::load()`: resolve its embedded allowlisted source chain.
- `Theme::color(key)` and `color_source(key)`: explicit final color and
  source file; `editor_background()`/`editor_foreground()` add the verified
  editor registry defaults (Light High Contrast intentionally has neither
  color in its theme JSON).
- `Theme::resolve_scope(stack)`: simple scope names/dotted prefixes and
  space-separated probe selectors with comma alternatives.
- `Theme::syntax_style(category)`: a limited generic syntax probe map for
  Fe Code's current Tree-sitter categories, not full TextMate syntax parity.
- `Theme::semantic_rules` / `resolve_semantic(...)`: explicit rule metadata,
  no language-server token acquisition or type registry/default semantic rules.
- `resolve_sources(...)`: testable in-memory source lookup. Validates
  relative JSON paths, detects cycles/limits, never supplies a filesystem
  or network loader. Legacy .tmTheme/plist or external token files are rejected.
- `resolve_owned_sources(...)`: accepts a caller-owned bounded source function
  returning UTF-8 JSONC. The same checked relative include graph, aggregate
  byte/recursion/rule limits and style resolution apply. No capability to
  discover or open files is acquired in this crate.
- `ThemeSnapshot`: a resolved immutable Arc-backed theme with copyable
  `ThemeKey`; a pinned builtin has a stable identity, and every explicitly
  accepted import has a new process-local generation even if its source ID
  matches a previous import. Consumers should key styling jobs/caches on it.

The current pinned built-ins load with no unsupported simple-scope alternatives;
complex selectors in other inputs are explicitly recorded but not matched.
Color and style fields are resolved independently; alpha remains intact.
Exact full TextMate grammar resolution, property registry transforms,
arbitrary extension execution, custom overrides, dynamic semantic
rendering and color theme persistence are not implemented in this crate.

The companion `crates/fe-app/src/theme_ui.rs` maps resolved colors into egui
and existing native workbench categories. Ten explicit choices load only on
user selection. Unspecified UI values use a selected subset of Code OSS
registry defaults (base/editor/input/list and workbench theme registration)
or an identified native fallback, not a full recreation of every upstream
dynamic color transform. The actual visual application and keyboard/menu
routing require native app integration tests.

Local declared theme-file capability and secure anchored include reads are
provided by `fe-extensions::ThemeSource` after an explicit manifest selection.
No install, Marketplace, JavaScript, automatic theme discovery, or persistent
custom-theme configuration is implied.

### Native local color theme selection

In Extensions, inspect one local manifest, expand **Color Themes**, and
explicitly **Import** one declared theme. The worker resolves only its bounded
JSON/include graph. Import registers a Color Theme picker option but never
changes rendering until explicit selection. Re-importing the same source
creates a fresh generation; the previously active immutable theme remains
unchanged until selection. The picker uses that exact snapshot for workbench
colors, both editor syntax surfaces, and language overlays. TextMate retires
old queued or in-flight results globally when the effective generation
changes. Built-in workspace colorTheme takes precedence over a local session
request; leaving that workspace restores the requested local snapshot.
Selecting a built-in or explicitly restoring the configured builtin clears
that request. Settings distinguishes the active rendered theme from the
configured built-in.

This supports a bounded JSON theme subset, not full custom icon themes,
arbitrary TextMate selectors or theme-extension activation. Imported themes
are session-only and are not serialized as built-in preferences; no automatic
profile/theme discovery.
