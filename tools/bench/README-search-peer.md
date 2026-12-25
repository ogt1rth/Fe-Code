# Workspace search component peer gate

Compare actual frozen release `fe-workspace` with the native Ripgrep shipped by the installed Visual Studio Code app on macOS. This is neither a fake implementation nor a whole-app/UI timing. Installed VS Code and pinned Code OSS source are separately versioned; the harness uses the pinned `RipgrepTextSearchEngine.getRgArgs` option mapping.

Prepare during an allowed build period, using a separate read-only Code-OSS checkout at the pinned source revision, installed trusted comparator and an exact available Fe commit. The public source-only history does not carry earlier development commits or retained prepared outputs. Start with a new scratch path:

```sh
python3 tools/bench/search_compare.py prepare \
  --fe-revision <full-verified-commit-sha> \
  --reference /path/to/pinned/code-oss \
  --output target/verification-reports/search-peer-<unique>
```

Only the exact frozen `fe-workspace`, `fe-buffer`, `fe-find`, `fe-quickopen` source/manifests and locked dependency closure are exported. The independent harness driver uses locked Serde JSON/SHA and Rustix for decoding, verification and owned-child SIGTERM. Build is release, thin LTO, offline and one job. The checkout, user's app profile and user files are untouched. No external download or GUI. For a later frozen commit, optional `--reuse <prior-preparation>` first verifies the original driver/comparator hashes and corpus, copies only its generated Cargo target cache into the new private preparation, rebuilds the new exact source/lock, and reuses the identical physical read-only fixture files. The old frozen binary/report remain intact.

Then, during a separately coordinated quiet measurement window:

```sh
python3 tools/bench/search_compare.py measure \
  --output target/verification-reports/search-peer-<unique> \
  --pairs 5 --single-thread \
  --host-activity "Record concurrent workloads or idle state"
```

The primary comparison uses Ripgrep's auto-thread mode (pinned source's default `search.ripgrep.maxThreads=0`); optional single-thread mode is a sensitivity test, not a claim that VS Code uses one thread. Each synthetic fixture contains bounded short ASCII/LF text, deliberate hidden and locally ignored files, and rare, dense and absent case-sensitive literal queries. Every accepted path, one-based line/column, matched width and complete preview line must equal an independently generated expected vector and hash. Candidate data stays below FE's 64 MiB total, 1 MiB per-file and 2,048-hit limits. Parent/global ignores, user config and link-following are disabled. Fixtures are checked before and after trials, and filesystem caches are warm rather than artificially flushed.

Each request times the production held-workspace FE synchronous search and normalized hit materialization, or actual bundled Ripgrep subprocess spawn, streamed JSON decoding to equivalent native hit records, and reap. Correctness sorting/hashing is excluded from both timings. No fake `rg --count` benchmark, no JavaScript parser imitation or claim about editor UI latency, rich runtime feature parity, cold disk performance or user profiles. The actual FE search does stricter descriptor-relative text reads, line identity and bounded preview work; Ripgrep can use parallel/native file traversal and different filesystem safety semantics. The byte-rate shown is logical candidate corpus MiB per wall-second, not measured disk throughput.

One warm-up per query and engine is recorded but excluded from medians. Measured engine order alternates per pair. Cancellation on the larger absent-match fixture requests a signal after 2 ms and 10 ms from launch, including worker/process startup. Rust calls the production `AtomicBool` cancellation API from a worker thread; Ripgrep receives pinned-engine-equivalent SIGTERM to the harness's owned child only and is reaped. Cancellation lag is summarized only for actually cancelled operations after the FE worker has started (or after RG spawn); pre-start cancellations and jobs completing before or during the signal are listed separately, not misreported as zero-latency cancellations. Actual request/signal/return timing and absolute trial durations remain in `report.json`.

No network, external package download, actual user workspace, VS Code/Electron launch, or system cache clearing occurs. A missing local comparator, differing results, unsupported feature, interrupted or non-quiet trial is not interpreted as superiority.

## Historical results and repeatability

The [public README](../../README.md#performance) summarizes a separately
executed checked historical three-peer comparison of Fe 4f5762b and two
installed bundled rg executables. It includes actual small wins and large
losses. Raw development-machine reports and historical prepared targets
are not included in the source-only repository. The specialized
search_three_way.py script requires the exact older 4f5762b preparation,
driver, comparator hashes and source objects; it is retained as historical
methodology, not a runnable command on a fresh source clone. Do not create
its expected receipt from guessed values. Use search_compare.py with an
available reviewed committed revision and new verified observations for
a fresh two-peer comparison. Rework and verify any new three-peer harness
against the same complete independent expected-output oracle before use.
