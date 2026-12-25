# Fe Code: comparable evidence and release gates

## What is already defensible (historical, revision-specific)

| Evidence | What it proves | What it does not prove |
|---|---|---|
| Exact portable Linux e58732c completed 637 workspace tests, 29 headless, LSP + DAP fixture suites, strict Clippy and x86-64 build | This source compiles and the exercised behaviors work in tested Debian environment | Whole-product compatibility, native desktop startup/rendering or user-program debugging |
| e58732c actual app paint → egui meshes + atlas → CPU image. Three synthetic-workspace frames reproduced byte-identically. | Real layout, selection/focus and shared-buffer split behavior in tested scene | Electron comparison, GPU/OS behavior, input-to-photon latency, full font coverage (U+1F980 missing) |
| 165d9a2 optimized Intel Mac artifact ~26.9 MB vs 58.5 MB same-source debug | On-disk executable size decreased ~54%; static binary/resource checks | RAM, CPU, speed, whole bundle/profiles or optimized runtime verification |
| Historical 647f870 long UTF-16 range sample on 40k-line fixture: Fe 0.243 ms; upstream Code-OSS buffer 0.124 ms | Scoped engine timing: Fe remained slower for this operation despite improving | VS Code desktop speed, LSP latency, or global performance |
| Native e4f6359 source-level buffer construction 0.875 ms vs Code-OSS 11.830 ms for 40k-line fixture | Construction estimate for matched, correctness-checked workload | File-open-to-first-paint, indexing, syntax colorization, or queued GC outside the window |

Counts from overlapping suites **must not be added**. Upstream must be identified by version/revision, and real-product runs get their own explicit build label. No archived source component results should be silently imported into this validator unless **all original required raw data and protocol evidence exist**. These rows are not fresh runs.

## Priority 1: correct, visible edit with a real extension

Highest-impact missing acceptance is a normal developer session: fresh synthetic repository → launch IDE → open file → type → receive useful completion from the same language server/version/config → accept → save → restart → same bytes and cursor. Check each meaningful state, extension-host activation and actual keyboard focus for both. Do not substitute a direct test of LSP transport for extension host compatibility. If Fe cannot activate the same extension or perform the same user-visible action, record **unsupported**, not “faster with fewer extensions”. Keep extension-free and realistic installed-extension cohorts separate. Proprietary services, if relevant, must remain explicitly outside tested equivalence; “supports a language” must name syntax, editing services and debugging individually.

## Matched benchmark matrix

Advance in this order, recording unsupported cases without timings:

| Row | Controlled scenario and intended observable | Timing/resource and correctness |
|---|---|---|
| A. Buffer only (existing baseline) | 4k + 40k fixed generated lines; separately, Unicode long lines; cold index vs repeated queries | From same logical API invocation to byte-/UTF-16-checked result; separate construction, 1024 random reads, 512 inserts + undo, 256 long range lookups. Workload digest, seeded order and reversible final bytes, not process startup. |
| B. Launch + first useful editor | Exact optimized packages; 20 balanced pairs, separate fresh-profile first launch and re-open with warmed profile; same file/folder, screen scale, font and no extensions | External observer launch → first actual correct visible glyphs/caret and responsive edit of test doc; separately stable idle full-process-tree CPU, RSS/PSS or footprint. Account for all Electron and Fe helper processes, identical observation time; do not pool OS memory metrics. |
| C. Input → visible frame | Native isolated window, common external observer for both; 100–200 inserts at measured intervals/process including ASCII, tab, combining marks, emoji; repeat with 2 independent split views | First timestamped input → actual displayed transition; record per-process p50/p95 and missed/deadline frames. Check UTF-16, selection/scroll, undo action count and final bytes. When no present/OS observer available, **no app latency measurement**. |
| D. Realistic workspace | Same synthetic 10k and bounded large tree; opening 2 MiB + 12 MiB files with same syntax state/features enabled; separate large-file modes | Open→first interactive paint, scroll and Go to Line latency, Quick Open time-to-expected-top-result, disk tree search to same complete hit set. Warm and cold-ish process cohorts separate. Correctness checks include final line, tokens, UTF-16 positions, file match counts. |
| E. Extension + language stack | Agreed supported language-server and exact extension versions/cohorts; no workspace autoexecution; hermetic synthetic workspace and prepared language deps | Completion and definition from key to visible correct result, incremental diagnostics vs agreed oracle, start/idle/post-run process tree memory, remaining helper count on exit. Unavailable provider or API = missing, not a zero-cost win. |
| F. Debug typical workflow | Explicit safe selected target and adapter, fixed harmless program/input, no workspace tasks automatically enabled | Start → first resolved breakpoint; actual stack/variables and step; terminate with correct stdout/exit and no orphan process. Synthetic protocol fixtures alone do not qualify. |
| G. Native portability and access | Each real platform/architecture separately, synthetic data; keyboard-only, IME, screen reader, HiDPI + scale, emoji/bidi font fallback, native open/save dialog behavior, input ownership, extension compatibility | Capability/observer labels not performance ratios unless same conditions verified. Linux x86-64 headless ≠ Linux native GUI ≠ Windows/Apple Silicon. |

Report per-row median, paired spread and wins/ties, machine + exact builds, raw observation receipts, correctness result and first blocking difference. Start with B/C using an isolated desktop to avoid disturbing the owner's keyboard/cursor. Stop if the relevant environment cannot supply an ordinary display, sandbox, or trustworthy comparator. No root/system privileges or sandbox weakening.
