# Fe Code settings registry (read-only foundation)

This is the typed local settings model, not a claim that all settings are wired
to the current GUI. It handles a bounded registry of inert editor/workbench keys, user settings,
workspace settings, language overrides, and diagnostics.

The registered names, defaults, and precedence algorithm adapt Code OSS
revision `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`, especially:

- `src/vs/editor/common/config/editorOptions.ts`
- `src/vs/editor/common/config/fontInfo.ts`
- `src/vs/editor/common/config/editorConfigurationSchema.ts`
- `src/vs/editor/common/core/misc/textModelDefaults.ts`
- `src/vs/workbench/browser/workbench.contribution.ts`
- `src/vs/platform/configuration/common/configurationModels.ts`
- `src/vs/platform/configuration/test/common/configurationModels.test.ts`

The language merge tests adapt the upstream matching/nonmatching identifier
and layered merge behavior to registered editor keys. Microsoft Code OSS
upstream MIT notice is retained in `UPSTREAM-LICENSE.txt`. The JSONC parser and
filesystem loader are Rust implementations scoped to this app.

## Usage

- `resolve(user_jsonc, workspace_jsonc, language_id)` parses supplied strings.
- `load(user_file, workspace_root, language_id)` loads the explicitly provided
  Fe Code user settings file and workspace `.vscode/settings.json`, if present.
- `REGISTRY` lists metadata; `resolved.values` exposes typed options;
  `resolved.origin(key)` returns the winning layer; diagnostic count is bounded.
- `Settings::as_json()` serializes only the typed options, never unknown values.

For example:

```jsonc
{
  // Explicitly supplied user or workspace settings.
  "editor.fontSize": 14,
  "editor.tabSize": 4,
  "editor.lineNumbers": "relative",
  "[rust]": {
    "editor.insertSpaces": true
  },
}
```

Defaults → user → workspace precedence is computed first; language groups
override the merged base. Groups with matching identifier lists merge in layer
order; a matching single-language group takes precedence over broader language
groups. Unknown keys remain unsupported. Invalid document syntax rejects that
document, while individual invalid values retain the lower valid value.

## User preferences editor and explicit profile transfer

The native Command Palette's **Preferences: Open Settings (UI)** opens a
searchable settings editor. Change typed user-level values, inspect the active
editor's effective value and winning layer, reset any override or all, copy
just the explicit user overrides as JSON, or paste a JSONC object to import
recognized base settings. The Settings editor occupies the central workbench,
preserving the selected document, with a searchable registry, User/Workspace
effective scopes, category table of contents, and modified-row indicators
adapted from the pinned Code OSS `settingsEditor2.css`. It is a central editor
surface, not yet a persistent split-group tab; opening a text file switches
back to the text editor. Workspace view is
read-only; it never edits .vscode/settings.json.

**Open User Profile…** explicitly selects one local JSON/JSONC file. The
background reader accepts only regular bounded UTF-8 data, refuses symlink
components/traversal, and projects recognized base settings. An import result
is not applied after closing the editor or changing its user settings.
**Export New Profile…** publishes only a new JSON/JSONC file containing explicit
overrides. On Unix the same-directory temporary file is synced then linked
exclusively, so an existing file is never replaced. No automatic profile scan,
load or save is performed. Non-Unix secure profile transfer fails closed.

`SessionOverrides` holds only explicit valid overrides and a cached JSON layer.
Each change invalidates focused and parked editor settings. Per-root and
per-language workspace settings still take precedence; changing an unrelated
root cannot transfer its settings to the active copy. Untitled/unowned files
receive only the session user defaults. Imported language groups and unknown
settings are not imported; invalid individual known settings produce diagnostic
notices. No automatic load/save or persistent user profile is implied.

## Deliberate limits

- Strict schema values rather than Code OSS's runtime coercion/clamping:
  numeric strings and out-of-range values are rejected with diagnostics.
  Word wrapping column is limited to a 16-bit positive integer. A normal
  settings object can use dotted keys and nested dictionaries for known
  registered prefixes; arbitrary extension objects are never processed.
- Config parsing capped at 512 KiB per file and 128 retained diagnostics.
- No automatic search for or modification of the original VS Code user config;
  no implicit filesystem writes, autosave, tasks, shell settings, extensions, custom executable
  paths or command substitution. Unknown settings cannot reach those systems.
- On Unix the workspace directory and immediate settings path are opened
  without following symlinks; the explicit user file is likewise opened
  without following a final symlink. Other platforms have a metadata check
  fallback; native Windows safety and behavior are unverified.
- No folder-specific/multi-root/profile/default-extension/policy/remote
  layers, persistent settings profiles, or full dynamic settings watcher yet.
- Parsing a setting does not implement its corresponding editor feature:
  consumers must explicitly wire each option and verify its visible behavior.

The typed `workbench.colorTheme` registry contains only pinned built-ins.
One separately imported and selected declarative local color theme can be a
session request in the native picker. Settings shows that request, the actual
rendered theme, and the configured built-in separately. Explicit user theme
reset/edit supersedes the local request; a workspace built-in has precedence
while that root owns the editor. Exported user JSON contains only the typed
built-in setting, never local theme assets or paths.
