# Fe Code roadmap

The goal is a fast, usable native Rust editor with familiar workflows, then
measured improvements and broader compatibility. This is a release checklist,
not a completion percentage. An unchecked item is open until its actual
user-facing flow and relevant boundaries have verified evidence.

## P0 — Reliable editor and workbench

The limited verified baseline includes local editor/Explorer/Search,
native Fit tabs and split groups, explicit saves, approved local terminal
tasks, reviewed Git operations, scoped LSP tools and extension metadata.
Next:

- [ ] Native virtual-editor word wrap with exact logical-row mapping, pointer,
      caret, selection, IME/undo and large-document bounds.
- [ ] Full semantic token styling in actual native editor with exact approved
      language-server revision, theme and glyph/viewport invariants.
- [ ] Save All and Auto Save policy, including untitled files and conflict
      review; no silent overwrite or stale working-copy mutation.
- [ ] Explorer file operations and persistent Open Recent with explicit
      authority, undo/review where appropriate, and rename/drop identity tests.
- [ ] Source-derived wrapped, pinned and preview tab behavior, row-aware
      drag routing, precise viewport clipping, and keyboard/accessibility.
- [ ] Broader Monaco-like input, IME, shaping, Unicode/Bidi, multicaret and
      long-line behavior across both editor modes.

## P0 — Performance with correctness

- [ ] Reduce secure descriptor traversal overhead in large-workspace
      search, maintaining exact hit bytes/rows, symlink/root identity and
      cancellation. Re-run same-corpus comparisons against both bundled rg
      peers; the baseline loses large-corpus trials.
- [ ] Improve long UTF-16 conversion/indexed range cost without weakening
      Unicode or CRLF correctness.
- [ ] Measure matched native startup to first **correct editable frame**,
      visible scroll/input latency, CPU, GPU, memory and energy across
      equivalent real workflows. Preserve all regressions as results.
- [ ] Exercise larger projects and repeat benchmarks on varied supported
      hardware. No universal speed claims from microbenchmarks or disk size.

## P1 — Developer workflows

- [ ] Expand native LSP interoperability across representative servers,
      multi-document navigation/edits, cancellation/recovery and correct
      diagnostics/completion lifecycle. Preserve per-document explicit share.
- [ ] Real reviewed DAP adapter/debuggee lifecycle, breakpoint/stack/scope/task
      integration, test discovery and safe supported launch configuration.
- [ ] Extension host APIs and actual representative extension interoperability;
      opt-in runtime lifecycle and permission boundaries. Extend public
      Open VSX install/update/removal/dependency handling. Microsoft
      Marketplace is not an available substitute for open extension support.
- [ ] Terminal history/find, additional shell integration, tasks providers
      and orchestration, actual remote-safe workflow boundaries.
- [ ] Multi-repository Git and reviewed branches/remotes/sync operations;
      broader actual merge and failure recovery.
- [ ] Multi-root persistence, backups and crash recovery without exposing
      unreviewed project data; expanded workspace search/ignore semantics.

## P2 — Distribution and polish

- [ ] Apple Silicon, Linux and Windows build/runtime, native input, dialogs,
      rendering/scale, PTY and accessibility verification; do not infer from
      Intel Mac or portable headless tests.
- [ ] Reproducible clean builds, dependency/asset notice completeness,
      trusted distribution, signing/notarization where applicable,
      authenticated updates and rollback.
- [ ] Broader native workbench UI fidelity (menus, themes, layout and
      keyboard semantics), navigation and platform integration.
- [ ] Native product capture and reproducible visual comparisons against
      pinned source expectations, with exact revision and no private data.
- [ ] Advanced editors and services (notebooks, remote/virtual filesystems,
      testing views, webviews/custom editors, settings sync) only after core
      ownership, safety and performance gates are established.

Every completed item should reference a frozen source revision, exact
functional tests or checked measurement, and the tested platform/backend.
A public source repository alone is neither a production installer nor
full Code-OSS/RSCode compatibility.
