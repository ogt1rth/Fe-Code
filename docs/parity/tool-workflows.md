# Built-in tool workflow acceptance gates

This is an end-user test plan, not a parity claim. Use disposable fixtures;
opening a workspace must never automatically execute its tasks, shell
profile, server, debug adapter or extension. Explicitly selected native
executables run with OS permissions, not an implicit tool sandbox.
See [current status](current-status.md) for the checked baseline.

| Tool | End-to-end acceptance | Checked slice / remaining boundary |
|---|---|---|
| Terminal | Exact profile/cwd, input/interruption/resize, cursor/ANSI, scrollback, selection, tabs/splits, stop/restart and cleanup. | Actual disposable Unix PTYs, native split/select-all/history/DEC fixtures. Deliberate default login shell allowed; alternate profile/cwd reviewed. Windows PTY, full history/find, more shell integration and persistence open. |
| Tasks | Explicit discovery/review/run/rerun, task dependencies/inputs/variables, exit/problems and cancellation. | Reviewed bounded process task and fresh guarded rerun. Shell tasks, dependencies/providers, problems/test integration open. |
| Run and Debug | Adapter/target/attach review, breakpoints, run/step/continue/pause, stack/scopes/variables/watch, restart/stop and stale session checks. | Controlled adapter/target fixtures and inert native review. Real target/provider, attach/evaluate, broader launch configurations and restart unverified. |
| Git | Selected repository, actual grouped diff, review stage/unstage file or hunk, conflict and history, reviewed staged-tree commit, recovery and sync. | Local disposable Git stage/commit and buffer-only one-region merge with undo; broad repository/ref/branch/remote lifecycle open. |
| Search | Bounded literal/regex, filters and ignore semantics, approved roots, grouped result navigation and cancellation; reviewed replace/undo. | Actual Search and reviewed buffer replacement; no silent disk write, full provider/ignore parity open. |
| Editor and language | Unicode/CRLF, independent views/caret, formatting, syntax, completion, diagnostics, hover/references/signature/refactor, exact saved bytes. | Native text editing and explicit revision-bound LSP fixtures; real selected C++ provider transport, not all-language/provider, shaping, cross-file edit or API parity. |
| Extensions | Inspect/review/install exact VSIX, contributions, explicit safe activation and disposal; versioned runtime API. | Controlled public catalog metadata, installed contribution and removal fixtures, separately reviewed CommonJS fixture. Broad host compatibility/dependencies/update open; Microsoft Marketplace unavailable. |
| Settings and workbench | Actual registered settings/bindings, precedence, filter/reset, real commands/views/menu/input, accessibility and persistence. | Typed settings/theme/menu/keyboard/frame tests and independent editor groups. Full registry, persistence, layout and cross-platform controls open. |
| Testing and remote | Discovery/result/coverage/stop; remote filesystems, reconnect and lossless save. | Open; requires independently validated provider/transport. |

Record exact pinned source anchors and candidate revision, real app entry
action, resulting behavior and focus, errors/cancel/close, persistence and
native platform scope. A pane opening or mock returning a value does not
certify a workflow. Use the [source inventory](workflow-audit.md),
[release gates](../release-gates.md) and [measurement protocol](../performance.md).
