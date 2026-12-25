# Source-to-workflow parity audit

The long-term reference goal is the **actual Code-OSS interaction path**, appearance,
menus, screens, commands and features, not merely implement one underlying
service or add a placeholder control. The pinned reference remains Code-OSS
`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`; proprietary service access is not
included. Installed branded VS Code is a separate performance comparator. The source audit is not an executable compatibility assessment.

Run `python3 docs/parity/audit.py ../vscode --fe-revision $(git rev-parse HEAD)` only with a separate read-only reference checkout containing the exact pinned Git object. The historical audit below was generated from an older development revision, not the new public Git history.
[Initial source inventory](audit-ed4aafa.json), at FE `ed4aafa`, enumerates **all
107 pinned workbench contribution directories, 60 editor contribution
directories and 96 bundled extension manifests**. The conservative static
scanner also collected 3,260 literal registration-ID candidates (including
view/action IDs), 574 literal configuration-key candidates and 267 MenuId
symbols. FE's exact source registry had 90 action IDs and 23 typed settings
at that checkpoint; 55 action IDs and 11 settings matched the scanner's
literal candidates. **Counts are audit inputs, not parity percentages or
complete VS Code command/settings totals**: computed IDs, registered variables,
context predicates, extension runtime, settings schemas and OS-dependent
menus are not resolved by this scan. Exact action/setting presence is not
proof of working behavior. Keep the full source anchors and verify native
entry points before crediting a workflow.

## High-value workflow gates

| Workflow | Source target | Required native behavior |
|---|---|---|
| Extension selection | `extensions/browser/extensionEditor.ts`, `media/extensionEditor.css` | Sidebar stays a real result/installed list; selecting an item opens its own editor tab with actual release title, publisher, version, actions, metadata and safely rendered available content. Back/close returns to previous editor/list without duplicate, stale or auto-install. No details squeezed into sidebar. |
| Coding agent | `chat`, `chatWindow`, `inlineChat`, `vscode.d.ts` chat/editor/workspace APIs | Independently selectable native secondary Chat editor, exact provider and approved workspace, real bounded streaming, Send/Stop, cancellation, source/changes visibility. Start with reviewed read-only local Codex executable. Full agent writes/tools/webviews/extension APIs require subsequent explicit capability gates; no automatic login or account access. |
| Editor split | `editorGroupsService`, `gridview.ts`, editor drop target | Balanced auto sizing, real overlay sash drag and reset, tab drag/reorder/edge split, focus and dirty model maintained. Native balanced/overlay tests pass; drag/drop workstream active. |
| Bottom/side panel | `panelActions.ts`, `floatingPanels.css`, `layout.ts` | Native floating gutters, position, alignment, resize, maximize, restore, direct Terminal click and exact toggle. Real pointer gates pass; persistence across reopen/upgrade and full other views still need tests. |
| Top bar | `titlebarpart.css`, `editorActions.ts`, `layoutActions.ts` | Real Back/Forward navigation, correct command center colors and input ownership, layout controls, secondary pane, actual customized menus. Current live editor history does not yet replace full location/history persistence. |
| Settings | `preferences/browser/settingsLayout.ts`, configuration registries | Native Commonly Used page, all available typed settings, real scope/reset/filter semantics, no setting that only shows an inert UI. Build incremental real consumers from the settings inventory. |
| Debug and language widgets | `editor/contrib/gotoSymbol`, `debug`, `peekView`, `quickFix`, `format` | Correct focus, in-editor Peek/marker/gutter positions, file-safe changes, actual process/review lifecycles. No forced bottom-panel switch for a normal editor navigation. |
| Remaining advanced surfaces | all unmapped directories in audit JSON | Notebooks, testing, webview/custom editors, media, timeline/local history, accessibility, remote/virtual workspaces, user profiles, local persistence, sync and service boundaries. These need independent native end-to-end gates. |

The table is an initial acceptance plan; see [current status](current-status.md) for the checked baseline rather than inferring state from historical descriptions.

For each missing or diverging item: read pinned implementation and tests;
record source anchors and actual expected UI transition; write a native
fixture with an explicit entry action, resulting surface/focus, real function,
error/cancel/close behavior and persistence when applicable; implement and
stage exact tested source; compare actual renderer geometry/themes against
the reference; measure equivalent performance without substituting fewer
features; keep unresolved states visible. The [release gate](../release-gates.md)
remains open until signed/platform, robustness, feature and performance
criteria pass. This list is not a claim of completed 1:1 parity.
