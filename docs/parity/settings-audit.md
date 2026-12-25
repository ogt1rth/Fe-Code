# Settings parity: inventory, limits, and next work

**26 native typed settings are not the entire VS Code settings system.** This audit compares FE with the supplied Code OSS source at `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`. A runtime feature, an accessible setting for it, and compatibility with another application's configuration file are three different claims.

## Reproduce from local source

From the FE repository, with the supplied Code OSS Git object database in `../vscode`:

```sh
python3 tools/verify/settings-inventory.py --core-literals --extensions --check docs/parity/settings-inventory.json
```

Use `--upstream PATH` if the checkout is elsewhere; the commit is pinned, not HEAD. `--output FILE` produces a report. The checker reads Git objects and the FE registry; it does not launch an editor, import settings from installed applications, run extensions, or access a provider. The [machine-readable inventory](settings-inventory.json) contains exact IDs, category selectors, source line evidence and explicit exclusions. Upstream license: [Microsoft MIT](CODE-OSS-LICENSE.txt).

| Evidence source | Result | What it means |
| --- | ---: | --- |
| Settings sidebar layout | 7 root categories, 52 immediate child categories | Navigation from `settingsLayout.ts`, not a settings count. |
| Native FE registry | 26 | 16 editor, 3 workbench, 3 explorer, 2 files, 2 search. The inventory lists every key. The two Files controls apply only on explicit Save/Save As. |
| Core TypeScript scan | 856 distinct literal schema/registered-option candidates across 64 of 187 candidate files | Conditional schemas can be present in source without being active. Computed keys, spread objects, and external contributions are not inferred. 21 FE keys appear directly; the remaining five have individually verified constructor/registration or theme-constant source references. |
| Built-in extension manifests | 749 distinct declared IDs, from 24 of 96 top-level packages | All 96 manifests parsed. This is declarative evidence only. A manifest setting is not an implemented FE control or proof of compatible extension execution. |
| Commonly Used | 6 real controls out of 13 pinned IDs | Font Size, Font Family, Word Wrap, Color Theme, Tab Size, Mouse Wheel Zoom, in the upstream order. No imitation controls for missing behavior. |

Do not divide 26 by the static scan results to claim an overall compatibility percentage. The upstream registry is assembled dynamically, depends on product/platform and installed extensions, and includes some aliases and conditional entries. Conversely, native functionality outside the FE settings registry is not captured by these counts. Nothing here proves parity with a proprietary distribution, service, external extension, or AI model.

## Where the visible gaps are

| Pinned root category | Immediate sections | FE settings coverage; important gaps |
| --- | ---: | --- |
| Text Editor | 9 | Real font size/line metrics, line numbers, wrapping, whitespace, indentation, minimap, current-line and zoom controls. Files has two opt-in save-ending controls. Family fallback lists and genuine physical font weight now affect both editor surfaces ([scope and supported OS catalog](editor-fonts.md)). Formatter-on-save/default formatter, complete cursor controls and general language associations still lack native registration. |
| Workbench | 7 | Color theme, sidebar position and status bar visibility are registered. Functional title actions, split controls and tabs do not themselves implement the workbench's full appearance/editor/settings schemas. |
| Window | 1 | No `window.*` native registry entries. Editor font zoom is intentionally **not** application-window zoom. |
| Chat | 8 | No `chat.*` entries in this native registry. The pinned tree independently specifies Agent, Appearance, Sessions, Tools, MCP, Context, Inline Chat and Miscellaneous. Running a separately installed CLI in a real terminal is not a replacement for those features. |
| Features | 18 | Explorer sort controls and typed Search timing are registered; Search, Terminal, SCM, debugging, extension inventory and other surfaces also have functionality outside this registry. No claim of general configuration support for all their providers. |
| Application | 8 | No equivalent application-wide settings registry, installed product profile sync or update/telemetry configuration is established here. |
| Security | 1 | No general compatibility claim for upstream security settings. FE's explicit workspace handles, identity checks, guarded saves, task review and extension install/launch controls are independent safeguards, not dummy security settings. |

The seven missing Commonly Used registrations are `editor.formatOnSave`, `files.autoSave`, `GitHub.copilot-chat.manageExtension`, `editor.defaultFormatter`, `chat.agent.maxRequests`, `files.exclude`, and `editor.formatOnPaste`. Supporting a setting requires actual behavior, scope, failure handling and fixtures, not adding a row.

## Priorities for coding workflows

1. **Workspace file visibility and search exclusions.** Implement bounded, per-approved-root `files.exclude` and `search.exclude` object values, including explicit false entries and conditional sibling-name rules where supported. Explorer, Quick Open, disk Search, and dirty editor overlays must agree on relevant scope without following symlinks out of a root. Test same-named files in different roots, generated directories and a dirty open file. Keep current ignore semantics and file caps explicit.
2. **Reliable formatting and saving.** Extend the working explicit document-format route to a real formatter selection and opt-in format-on-save transaction. Bind the pending request to exact model generation, language, owner and revision; preserve unsaved edits on timeout/provider failure/conflict. Implement auto-save modes and delay only with explicit product behavior for conflicting outside writes and close/focus/window transitions. Do not turn auto-save on or modify real user files as part of development.
3. **Make the editor/code-agent relationship explicit.** A trusted terminal session running a user-selected external coding CLI, an extension-host API, and a native chat/agent provider are different integrations. Implement real providers, transcript/tool attribution, scoped file context, cancellation and user-controlled changes before surfacing agent-specific token/model/tool settings. Do not simulate a provider, credentials, approvals or outputs.
4. **Configuration usability.** Keep User/session versus Workspace provenance visible. A verified language override editor, safe per-workspace JSON editing/persistence, and explicit custom font import would address actual gaps; a list of unsupported names would not.

[Native appearance, filtering, explicit-save and zoom behavior](settings-appearance.md) details current controls and repeatable fixture coverage. Future additions should update this report by rerunning the checker.
