# Matched text-engine process memory and CPU

Actual pinned Code-OSS PieceTreeTextBuffer vs release Fe Document on the same generated 4,000 and 40,000-row mixed-EOL Unicode fixtures from [the latency peer protocol](README.md). The historical default exact Fe revision `fe7b1d59eb834b0ba095569081fb6cb2891d550d` uses the real combined checked range-conversion API integrated in LSP callers; Code OSS revision `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`. Actual upstream source closure transpiled with explicit trusted TypeScript library. No GUI, project code, profile, extension host, or user documents. The process drivers check exactly 1,024 line reads, 256 long-line UTF-16 range retrievals, one validated insert/restore and 512 insert/inverse or undo pairs per trial; exact final restored bytes, plus clean revision for Fe. Like the latency experiment, source text and operation sets are the same but representations and undo manager semantics differ. Two complete warmup model/workload passes, then a final live model retained after the checked workload. Default three alternating fresh-process pairs per fixture, max five; no parallel workloads.

## Measurements

**Process RSS and CPU, not text-buffer allocations or full IDE resource usage.** Direct independently known benchmark executable or Node process is held with a labeled pipe handshake at four phases:
1. `baseline_engine_loaded`: real engine module/native executable loaded before reading any fixture; includes Node/V8 or the Rust process runtime and loaded engine, not a matched empty runtime.
2. `fixture_and_plan_loaded`: same fixture decoded and reference line/operation index materialized, before actual buffer creation.
3. `warm_final_buffer_open`: two checked warmup passes completed and dropped/disposed, final buffer constructed and exact text verified; source/plan remain alive.
4. `retained_after_workload`: final checked edits/reads complete, live buffer and source still retained before disposal.

At each phase, sample **only the exact child PID**, three `ps` RSS observations (KiB) and median. External Darwin `/usr/bin/time -lp` (not cargo startup) measures direct-child peak RSS bytes and rounded user/system CPU/wall time over its full lifetime. Real Darwin `getrusage(RUSAGE_SELF)` (minimal pinned benchmark-only libc in scratch) and Node `process.resourceUsage()` provide microsecond user/system CPU counters at each phase and peak RSS. The Node-specific V8 heap/external/arrayBuffer values are diagnostic context and not directly comparable to Rust heap or RSS. No forced garbage collection or allocator trimming. A phase delta is affected by representations, runtime/JIT, reference split/allocations, warmup, memory allocator retained pages, GC, shared/mapped pages and checked-operation buffers. It is **not** a direct measurement of the incremental per-document heap or a guaranteed reduction in physical memory. CPU through retained phase includes initialization/read/warmup/all exact-output checks and handshake overhead; final workload CPU is the difference between warmed-open and retained counters, including validation and phase work. Peak includes transient construction/validation and warmups. External real time includes phase waits and must not be interpreted as speed. No GPU, window server or editor services.

Record binary/object sizes separately: actual stripped-ish native release **benchmark executable** with hash and byte size (includes Rust runtime/engine and benchmark code); compiled actual Code-OSS module closure JS bytes, small JS driver bytes, local Node runtime executable bytes and hash. These are neither equivalent app packages nor full VS Code/Fe bundle sizes (Node can have shared libraries; native binary also uses OS libraries). No full-app size or memory savings claim.

## Run only while the test machine is free

```sh
PYTHONDONTWRITEBYTECODE=1 python3 tools/bench/peer/memory.py \
  --reference /path/to/pinned/code-oss \
  --typescript /path/to/trusted/typescript.js \
  --fe-revision "$(git rev-parse HEAD)" \
  --output /tmp/fe-peer-memory-new --pairs 3 \
  --host-activity 'describe any competing workloads'
```

The output directory must not exist; `--small-only` limits to 4k rows, `--fe-revision <full SHA>` permits a newer verified commit with the genuine combined checked range API. Darwin only because of platform-specific RSS/time units. One low-priority locked offline Cargo compile isolated from the user's build tree; controller invokes the exact Cargo-reported **memory example** artifact only (no guessed production/native app executable), and stops only its own child on a bounded error. No OS input or desktop capture. The report retains all individual raw phase snapshots, engine/source/fixture/artifact hashes, host/activity and external rusage. Review correctness, timing variability and memory scope before claims. An active host sample remains preliminary even if the benchmark compiler is idle.

To separate preparation from a quiet measurement window, pass `--prepare-only` (official pinned closure and standalone release example built and hashed, no measurements), then repeat the same arguments against that same private output directory with `--resume-prepared` instead. Resume validates the exact Cargo-reported example hash, Node runtime, compiler, driver, closure and every generated JS file; no compile. Refuses an already measured directory.

The historical default Git object and measured preparation/report are not
part of a fresh source-only clone. Use the explicit available full verified
commit, exact separate read-only upstream source and trusted local runtime.
Do not assume any historical result for a new build. Raw development
observations are omitted; the phase/CPU protocol and correctness oracles
remain reproducible with the documented inputs. No whole-app or document-only
memory claim follows from this standalone comparison.
