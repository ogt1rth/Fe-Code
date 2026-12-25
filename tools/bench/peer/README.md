# Actual Code-OSS text buffer vs Fe Code text buffer

This is a **real peer component comparison**, not an alternate mock, a benchmark of the proprietary VS Code application, or a comparison to Zed. It invokes the pinned upstream Code-OSS `PieceTreeTextBufferBuilder` / `PieceTreeTextBuffer` and actual release-mode Fe `Document` from an explicitly chosen verified commit (the historical default is e4f6359, not present in a fresh source-only history). The source Git blobs are read into a private scratch directory and transpiled using an explicitly chosen, trusted local TypeScript compiler (in the first run, VS Code's bundled TypeScript 6.0.3). No Electron, profile, extension, network, dependency download or native window. The transpilation resolves the actual static import closure; 39 modules and 603,677 source bytes in the tested revision; no external or dynamic imports in that closure. Each source blob hash is in the report. No upstream TS is vendored in this harness.

## Equivalent workload, limited interpretation

- The exact same immutable UTF-8 source bytes are passed to both engines. Fixtures have 4,000 or 40,000 logical rows, mixed LF/CRLF/bare CR, supplementary-scalar emoji and decomposed accents, plus a long line. Pinned fixture hashes and sizes are generated and verified; each driver checks its own output against a reference derived from those bytes.
- Timing starts **after** fixture file load/UTF-8 decode, with source text resident. Measure document-building (Rust Rope + Document vs Code OSS Builder with `finish(false)` to preserve mixed EOL), 1,024 identical short-line content lookups, 256 identical 64-UTF-16-code-unit long-line range retrievals (all scalar-aligned), and 512 equivalent single insert+restore pairs.
- Fe uses its checked UTF-16-to-byte conversion and byte-range query, Code OSS uses actual `getValueInRange` in its native UTF-16 coordinate system. Both return exactly the expected text. Their internal representation, allocation and safety policies differ legitimately; don't call this intrinsic language speed.
- Fe uses its normal bounded undo mechanism, Code OSS `applyEdits(..., false, true)` computes returned inverse edits which are then applied with reverse-record computation. Both verify actual changed content and final identical source bytes; Fe also checks clean revision after undo. This measures text-buffer edit and restore APIs, **not equal full editor undo/redo manager, selections, rendering, or extension behavior**.
- Each recorded trial starts a fresh process and runs two full correctness-checked warmups, then one measured pass. Sequential pair order reverses every other pair; timings are inside processes, not `cargo run` or Node startup. Three paired trials per size by default (max five). V8 JIT, allocator/caches and CPU scheduling are not controlled. Rust uses pinned dependency versions from the frozen lock and the project's release LTO/strip profile, not the full app binary. Record every competing workload and separate uncontrolled/preliminary runs from measured controlled trials; do not infer statistical confidence from a small sample.

## Run only when test machine is free

Specify the existing reference Git repository and already trusted local TypeScript CLI library (`typescript.js`, not arbitrary extension entrypoint), plus **new** private output path. The isolated release build uses one Cargo job, locked dependencies, offline; Node and Python are low priority. The output directory retains the frozen minimal crate, compiler closure, raw report and synthetic fixtures. Do not launch on the user's active desktop or infer this from a GUI benchmark.

```sh
python3 tools/bench/peer/compare.py \
  --reference /path/to/pinned/code-oss \
  --typescript /path/to/trusted/typescript.js \
  --fe-revision "$(git rev-parse HEAD)" \
  --output /tmp/fe-peer-new-dir --pairs 3
```

Use `--small-only` to restrict to the 4k-row fixture. Changing benchmark source, Code OSS revision, Fe revision, toolchain, EOL normalization, fixture or operation set is a new experiment requiring independent documentation. The two selected engines are not the full VS Code application. No startup/ready-to-type, idle RSS, GPU, IDE CPU, battery, feature-parity, or OS-wide wins are measured here.

The actual historical default revision is not included in fresh source-only
Git history. Explicitly supply an available exact verified commit as above;
a separate authorized Code-OSS Git checkout containing the pinned source and
trusted local Node/TypeScript runtime are necessary. Do not fetch or execute
untrusted project/extension code or synthesize missing benchmark receipts.

A later available commit may use --range-api combined only if its production
position_range_to_bytes(start,end) API exists and the actual byte-range
result remains checked. Otherwise use separate endpoint conversion under
--range-api separate. Each variant is a distinct experiment. Long-line
UTF-16 range retrieval remains an important regression target even when
construction and edit/restore batches improve. Historical raw development
reports are omitted from the source preview; re-run with a clean available
commit before quoting a new result. See the [process memory protocol](README-memory.md).
