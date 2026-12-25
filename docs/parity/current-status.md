# Current compatibility status — limited native source preview

The source preview is based on the checked eb5555b development implementation.
Reference: Code-OSS 37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d (1.152);
RSCode dafea1fcdf7d9282d90fbd74d361bcbfd6827402 (Code-OSS 1.151 host target).
Fe uses native Rust egui/Glow, not a wholesale GPUI or Electron port.
Each checked fixture establishes only its particular path, not parity for
the whole feature family. See [release gates](../release-gates.md).

| Workstream | Verified limited baseline | Outstanding |
|---|---|---|
| Workbench | Actual native synthetic scenes; Dark 2026 surfaces, source-derived RSCode 24px title field/22px action slots at four widths, 32px measured Fit tab strip with actual hover/drag and dirty close, 37px extension-page geometry and contribution/close regressions. | Matched physical reference renders; OS/font/scale/theme variants, full accessibility, menus, docking, floating panes and multiwindow; pinned/preview/wrapped tabs. |
| Editor | Native canonical Unicode/CRLF editing, undo, save/recovery checks, source-derived line actions, independent shared-copy split views, virtual viewport and bounded indexed wrapped-row component. Regular editor wrap is available; wrapped large-document rendering not in baseline. | Full Monaco action/selection/Bidi/IME behavior, large virtual wrap, multicaret, folding/widgets, robust real large-file workloads. |
| Explorer and Search | Bounded approved-root browse, filename lookup, multi-root Search and dirty snapshot/reviewed replacement, regex and search-as-you-type. | Complete scope/ignore/provider semantics, file cut/copy/delete/drag lifecycle, inline rename, root/persistence and scale review. |
| Settings | Typed workspace/language preferences, actual settings/theme/font UI, keyboard commands, native menu identity/context. | Complete settings/keybinding registries, profiles and persistent layout/automation; Save All/Auto Save. |
| Languages | Tree-sitter and bounded pinned TextMate syntax, snippets, explicit LSP document share with diagnostics/completion/hover/references/rename/Quick Fix/Format fixture paths. Separate selected real Apple clangd synthetic C++ transport tests. | More actual providers, semantic native glyph styling, cross-document edits/navigation, complete language services and extension API links. Syntax is not all-language IntelliSense. |
| Terminal/tasks/debug | Actual disposable Unix PTYs, split groups, DEC mouse/cursor, selection/history copy, reviewed direct process task run/rerun. DAP controlled adapter fixture/target lifecycle and inert app review. | Real debuggee/third-party adapter, attach/complex launch/restart, task dependencies/provider/shell/test discovery, broader shells and native Windows PTY. |
| Git/merge | Read-only local status/history, exact reviewed stage/unstage/hunk/local commit, reviewed conflict buffer choice with undo. | Multi-repo, branches, remotes/explicit sync/recovery, broader merge cases and SCM API. |
| Extensions | Public Open VSX metadata, inspected manifest/details, reviewed synthetic VSIX install/removal, separately run controlled CommonJS fixture; RSCode bounded wire/handshake fixture owner. | Real RSCode host/runtime and broad extension API/actual extensions, update/dependencies, isolation. Microsoft proprietary gallery/services unavailable. |
| Advanced workbench | Not certified. | Testing, notebooks, webviews/custom editors, preview renderers, remote/virtual/collaborative file systems, unsaved crash recovery, sync/auth. |
| Distribution | Exact optimized Intel macOS unsigned development package and separate headless app tests historically passed. | Per-platform native validation, signed installers, complete distribution notices, authenticated updates/rollback. |
| Performance | Checked historical component workloads with both gains and losses; small literal search wins vs installed bundled rg peers, large search losses. | Full equivalent editor interaction/render/CPU/GPU/memory/energy and matched portable/native platform trials. No fastest-editor claim. |

Historical exact eb5555b9caebec3f678b6a91d6cb4fcba95d3cf5 native-static
source gate: 1,216 workspace passes (532 app), zero failures, 27 deliberate
ignores; separate 61 viewport, 58 LSP and 30 DAP overlapping fixture tests
plus strict all-target Clippy. Optimized release-profile app gate: 532 passes,
21 deliberate opt-ins ignored. Historical development evidence is not
current public CI status, physical native input or full-feature parity.
See [README](../../README.md), [roadmap](../../TODO.md) and
[performance methodology](../performance.md).
