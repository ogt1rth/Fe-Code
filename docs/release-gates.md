# Fe Code release gates

Fe Code's source preview is a limited native MVP, not a complete packaged
release, 1:1 VS Code/RSCode replacement, or claim of fastest operation.
The independently versioned reference sources are Code-OSS
37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d and RSCode
dafea1fcdf7d9282d90fbd74d361bcbfd6827402. Preserve their respective
MIT and Apache-2.0 notices and distinguish source ports, current native
behavior, third-party runtime interoperability and visual comparisons.

## Source and functional verification

For each candidate, record the precise committed revision, pinned dependency
lock, compiler/profile/backend, platform and architecture. Run the immutable
offline gate, from a clean source checkout with locked dependencies available:

```sh
tools/verify/frozen-check.sh "$(git rev-parse HEAD)"
# On a compatible host with exact verified Oniguruma static dependency:
FE_CODE_GRAMMAR_BACKEND=native-static tools/verify/frozen-check.sh "$(git rev-parse HEAD)"
```

One compiler job; default workspace tests, filtered headless viewport tests,
separate feature-enabled synthetic LSP/DAP process fixtures, strict all-target
Clippy. Keep every ignored case explicit and do not add overlapping suites
to the workspace count. Re-run on changes, including the exact released
build. The historical eb5555b source baseline passed 1,216 workspace tests
(including 532 app tests), zero failed, 27 deliberately ignored; 61 viewport,
58 LSP and 30 DAP fixture passes and strict Clippy. A separate optimized
Intel app gate passed 532 app tests with 21 ignored. These are source-state
development results, not fresh public CI results or platform certification.

[Parity status](parity/current-status.md) and [tool workflows](parity/tool-workflows.md)
identify the checked slices and remaining user-entry-point cases. Verify:

- Exact ordinary open, edit/save/undo/reopen, external conflict and dirty close;
  Unicode/mixed EOL, large-file viewport, safe Save As, file/folder identity.
- Real split group input, navigation, row/column geometry, shared canonical
  working copy and independent caret/scroll, drag/close and stale callbacks.
- Explorer/Search and reviewed replacement; actual commands, scoped settings,
  theme, menu, focus and accessibility. No inert control presented as real.
- Explicit local terminal/task/LSP/extension review, bounded input/output,
  stale generation rejection and child cleanup. No automatic user-project
  execution. Exact DAP/extension fixture does not certify a real provider.
- Read-only Git operations before review; exact selected scope for local
  hunk/index/commit and buffer-only conflict resolution, real error handling.
- Multi-root configuration and recovery boundaries, preserving dirty copies
  against stale roots. Advanced editing, providers, notebooks, webviews,
  testing, remote and virtual resources require their own real behavior.

The [release evidence checker](../tools/parity/release/README.md) defines
44 coarse domains (not a total feature count). Treat missing or unresolved
cases as blocked; catalog matches or source ID matches do not prove parity.
Supply exact, independently reviewed source/candidate/platform inventories
and paired behavior evidence per domain. A checker exit status is not a
release authorization, licensing or security audit.

## Distribution and platform acceptance

- [ ] Exact source/lock and optimized profile; check dependencies, provenance,
  required license/notice inventory, branding rights, executable architecture,
  package metadata, assets/resources and hashes. Avoid ambient user settings.
- [ ] Real installed app native smoke on each declared platform/architecture:
  OS picker, focus/keyboard, menu/clipboard/IME, resize, fonts/scale/theme,
  editor/tab/split save/reopen and safe failure. Exercise supported PTY and
  platform services; do not infer from compilation or component headless tests.
- [ ] Independent security review of source, filesystem/capability/process
  boundaries, dependency versions and distribution; retain bounded work and
  explicit user consent. Reviewed executable selection is not an OS sandbox.
- [ ] Supported signed installers/first-run/uninstall as appropriate,
  authenticated updates and rollback, recovery on interruption, and documented
  platform limits. Unsigned development bundles are not production installers.
- [ ] Clean source-only publishing review; do not include user profiles,
  credentials, compiled artifacts, private logs or unreviewed result reports.

The [package script](../tools/package/macos-dev.sh) produces a local unsigned
development .app from exact committed source. It does not launch or publish
the app, sign with a distribution identity or assert platform-wide coverage.
The currently verified baseline was tested on Intel macOS; no general
Apple Silicon/Linux/Windows native UI or installer support is certified.

## Performance gate

Use the [performance protocol](performance.md). Compare actual equivalent
workflows on a separately available controlled host with pinned versions,
matching enabled features, inputs, settings, result counts and secure
isolation. Measure first editable frame, loaded/idle CPU and process-tree
memory, edit/scroll/input-to-present p50/p95/p99, GPU/energy where available,
workspace search completion and cancellation. Retain raw per-trial outputs,
failures and distributions, and verify correctness before interpreting timing.

Historical checked component measurements report wins and losses; they do not
establish equivalent whole-IDE behavior or superiority. A lower artifact
size, fewer features, unmatched hardware, invalid reference renderer or
reduced validation cannot count as a performance improvement. Mark unavailable
measurements as unmeasured. Never disable security isolation to obtain a result.
