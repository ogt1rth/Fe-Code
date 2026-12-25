# Fe Code: debugger and extension parity evidence

This is a **QA tool, not a debugger or extension runtime**. Nothing here activates an extension, attaches to a process, or installs a package. Do not treat a protocol declaration, synthetic trace, or passing fixture as an implemented Fe Code feature.

## What the reference actually declares

The pin is microsoft/vscode commit `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`, Git tree `e0f755e2aee336196145225f756bd031fcbe97b7`. Both inputs were independently matched to their blobs in that non-truncated tree. The extractor checks SHA-256 of the inputs and TypeScript 6.0.3 implementation before parsing. It does not run a plugin or build app source.

| Input | Git blob | Extracted target (not verified support) |
| --- | --- | --- |
| `src/vs/workbench/contrib/debug/common/debugProtocol.d.ts` | `b2f0006b37c0ff4a66488629c4482d4cb6eed0e5` | 45 request names (includes reverse requests); 17 events; 42 adapter capability **fields** (not all booleans); 10 client `supports*` fields |
| `src/vscode-dts/vscode.d.ts` | `7edee9ddd607a41c3778c129acaf589fb1be8d8a` | 16 namespaces; 410 runtime value declarations; 326 type declarations; 1,954 directly declared member/kind rows (not 1,954 methods or products) |

Each row has source line(s) in `upstream-inventory.json`; overload locations are grouped, namespace members and class members are not conflated. This is **not** a full feature count: inherited behavior, inline object shapes, proposed APIs, context when-clauses, contribution point schemas, Marketplace services, host placement, capability-dependent semantics and platform behavior require additional independent coverage. Do not sum these categories into a “parity %”. See `UPSTREAM-LICENSE.txt` for the upstream declaration inventory attribution.

To regenerate with trusted local input files, without a network connection:

    node inventory.cjs /absolute/path/to/trusted/typescript.js /absolute/path/to/pinned/debugProtocol.d.ts /absolute/path/to/pinned/vscode.d.ts > regenerated.json
    cmp upstream-inventory.json regenerated.json

## Debug launch gate

The existing project checkpoint reported fixture-only DAP tests. **No real Fe Code target launch is verified by this packet.** The VM used for this QA had no suitable native DAP binary at the checked standard locations and the user's Mac was offline. The checked-in synthetic C probe compiles with debug symbols at optimization level 0; a direct standalone run printed `fe-code-dap-probe:42` and exited 0. That is the **probe** result, not a debugger test.

A valid future integration trial must capture Fe Code (not a separate debugging client) driving a trusted selected adapter process in isolation with this harmless target and no real user data. Bring the actual path through the product's confirmation UI and session controller. Separately record the **exact product revision, adapter version/identity, architecture, target build ID or digest, fixture source digest, selected workspace identity, export/trace method and unaltered bounded trace digest**; this is outside the trace checker. Respect OS restrictions. Do not use remote adapters, attach to existing processes, disable a sandbox, inject a scripted fake response, or accept arbitrary user/workspace launch commands.

Use the confidence ladder: (1) parser fixtures; (2) independently identified real adapter trial; (3) program stop + matching frame + output through actual Fe Code debug session; (4) user-reachable commands/panes verified in the packaged build. Only the last two can support user-facing language-specific debugger claims; one adapter doesn't imply broad debugger support. Avoid logging real user's projects, environment, variables or console contents. **No rate or performance comparison is inferred.**

### Bounded offline check

Prepare a temporary absolute fixture directory containing only `probe.c` and `probe` (named build output). Build with `cc -g -O0 -Wall -Wextra -Werror -o probe probe.c`. Request one breakpoint at line 5. Supply the actual DAP directions/messages as JSONL on stdin:

    {"from":"client","message":{"seq":1,"type":"request","command":"initialize","arguments":{"linesStartAt1":true}}}

    python3 -B trace_acceptance.py --root /absolute/fixture/root --line 5 < controlled-trial.jsonl

The tool reads only stdin, does not open source/debuggee paths or use a network, returns JSON with `evidence=protocol-trace-only`, and exits nonzero on missing/contradictory evidence. It expects an initialized/capability exchange, explicit same-root program/cwd, confirmed source breakpoint (with optional early entry stop and a separate acknowledged continue), one actual breakpoint stop, top frame at the intended file and line on the stopped thread, continue, exact marker as a complete stdout line, exit 0 and termination. It rejects mismatched response IDs, unexpected reverse requests, launch arguments outside the narrow test (exact common-native stopOnEntry:true and noDebug:false; no env/commands), and truncated or oversized traces. It supports a later correlated breakpoint verification event and handles a split stdout marker. The strict fixture permits both exit/termination orderings; it excludes exception stops, multi-session traces, remote/interactive launches, extra adapter-specific launch options and sessions without a forwarded stdout marker. Failure on one of those means **outside this fixture**, not necessarily a defect in DAP or another adapter.

Run the self-tests with `python3 -B -m unittest -v test_trace_acceptance`. They test the **QA tool**, not editor functionality. The synthesized traces must never be used as real session evidence.

## Minimal extension-runtime gates still needed

1. **Nonexecuting contributions**: a selected extension's manifest information is not activation. Verify visible and actionable menus/commands, keyboard/context conditions and settings separately.
2. **Actual activation and lifecycle**: for one explicitly trusted, entirely synthetic offline package using a standard API, open the product command palette and execute a contributed command. Verify one activation, returned observable result, deterministic disposal and no stale registrations after stopping/disabling. A rejection with trust withheld must cause no execution. Only claim that concrete contract.
3. **Editor interoperability**: a real permitted provider should receive the same language/document/version/UTF-16 ranges as the user sees, produce a completion/diagnostic, and be invalidated after a document or root switch. Attribute each provider test to the exact contract.
4. **Other runtime families**: account independently for Node-local `main`, browser-worker `browser`, and remote host behavior, host selection, permissions, lifecycle, notebooks, SCM, terminal, tests and debug extension APIs. A Rust editor core can have a distinct compatibility runtime; do not describe a JS-hosted extension as a native Rust implementation. No Marketplace or proprietary extension availability is implied.

Upstream references: [DAP overview](https://microsoft.github.io/debug-adapter-protocol/overview), [Code-OSS pinned source](https://github.com/microsoft/vscode/tree/37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d), [VS Code extension-host runtime and placement](https://code.visualstudio.com/api/advanced-topics/extension-host).
