# Paired Fe Code performance gate (v1)

This is a **result validator**, not an IDE launcher, OS automation tool, speed claim, or provider of timings. Use a separate same-host capture driver under normal permissions. Its independent correctness oracle must verify what the user actually saw or saved. If the required display or observer is unavailable, mark the desktop row **unmeasured**. Never substitute offscreen meshes, ordinary process spawn, executable bytes or editor-engine APIs for whole-app results.

```sh
python3 -m unittest -v test_paired_gate       # from this directory (stdlib only)
python3 example.py /tmp/fe-example-unused   # creates new folder, explicitly fake
python3 paired_gate.py /tmp/fe-example-unused/plan.json /tmp/fe-example-unused/dataset.json
python3 paired_gate.py /path/to/immutable-plan.json /path/to/run/dataset.json
```

## Pre-register and collect

1. Check in the raw UTF-8 plan before any measurement. Pin both builds (include artifact SHA, version/revision, profile), hardware, OS, refresh/scale, thermal/power/clock conditions, fixture digest, profile setup, idle/poll policy, extension cohort, exact start/end observers and expected semantic outcome digest. Use temporary synthetic folders, no user projects/profiles. Pin the actual reference product: a Code-OSS buffer benchmark in Node is *not* official VS Code. The compared apps may use different renderers but the boundary must be identical and externally visible. Record both binary architectures, toolchain, flags, backend, transitive process scope and thermal/load evidence separately.
2. Define a scenario-specific independent oracle for correctness. Normalize a documented observable (exact saved bytes plus selected range, selection direction, cursor UTF-16 position, visible token and retained dirty document, etc.). Compute the SHA-256 of *expected* oracle bytes ahead of timing. A test that cannot observe output in one product or has mismatched output has **no comparable result**, even if one side is faster.
3. Use a fresh process for each run; alternate candidate-first/reference-first **by pair**. A fixed warm-up count is allowed only if declared, identical, and outside timed windows. Plan 20 or more pairs here for actionable measurements; validator hard minimum 10, even. For p95 interactions, plan at least 100 raw events in each process. Keep raw rows, OS metrics, errors and timeouts. A failed pair invalidates that experiment; do not quietly delete and regenerate it. If the protocol or cohort changes, create and report a separate experiment.
4. Write each sanitized receipt to `evidence/<sha256-of-exact-json-bytes>.json` beside the dataset. Include host monotonic-second origin/boot identity in the common `clock_id`; record start/end in *nanoseconds* per process, no overlaps. A cold process launch with a warm filesystem cache is **not** a cold system boot. Do not purge machine caches or change global settings. Do not include project contents or private traces; wrap only synthetic test data and numeric metrics. Write `dataset.json` referencing all receipts.
5. Run the validator. Exit 0 returns descriptive per-scenario JSON, exit 2 returns a reason without a ratio. Median of paired reference/candidate ratios (>1 favors Fe for supported lower-is-better metrics) is distinct from ratio of overall medians. Pair spread p10–p90 is **not** a confidence interval. Never average disparate workload ratios into an overall “fastest IDE” score. Regression acceptance threshold/noise budgets and independent review belong in the plan before collecting. A matching receipt hash proves byte integrity, not the veracity of a capture.

## Format

`example.py` is the executable format example; its output is never a benchmark. Plan: `format`, scope `component|desktop-app`, scenario, `pair_count`, `start`, `end`, `observation` (`component-instrument|native-external`), exact `variants`, independent `expected_outcome_sha256`, `cohort`, named `metrics` (`unit`, `samples`, `direction:"lower"`, `stat:"one"|"median"|"p95"`). Dataset: `format`, `origin` (`generated-example|instrumented-run`), `plan_sha256`, runs `{pair,position,variant,receipt_sha256}`. Receipt repeats plan checksum, origin, exact build, pair/position/variant, full cohort and observer boundaries, host monotonic interval, `exit`, measured outcome checksum and raw measurement lists. Integers/floats must be positive, finite; zero/idle deltas must be reported separately, never epsilon-substituted. Scope reflects what is observed, regardless of binary's name.

## Limits

This tool does **not** implement a capture driver, authenticate a human's provenance, establish identical security isolation, measure visual frames in either app, or establish whole-product parity. Some automation harnesses emit “finished” before compositing, and in-process memory ignores renderer/utility/language-server processes. See [acceptance matrix](MATRIX.md) for the evidence required before making public claims. Do not launch on a user's active desktop to collect it.
