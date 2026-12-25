# Fe Code Debug Adapter Protocol model and opt-in stdio

Bounded Rust DAP client model with native macOS/Linux stdio adapter lifecycle.
**Reviewed common local-native launch pilot, not full debugger parity.** The
workbench can explicitly request one reviewed local target launch through
one separately approved adapter session. It never automatically discovers
or executes launch.json, attaches to a process, or starts a target on
workspace open. An explicit, inert launch.json catalog can prepare a
common native launch payload for separate review and approval.
Tests launch only this crate's feature-gated compiled synthetic fixture, which
exchanges DAP messages and simulates target lifecycle without any real
debuggee, shell, user workspace files, network connection or third-party
adapter. Header-only fixture target files are not runnable. Normal release
builds omit the fixture.

## Scope
- DAP Content-Length / CRLF / UTF-8 JSON framing (not JSON-RPC). Checks
  byte lengths, bounded header (8 KiB), message (1 MiB), duplicate/invalid
  Content-Length, truncated frames, UTF-8, message types, typed fields and
  sequence ranges. Stop a broken stream; no scanning for a guessed header.
  Outgoing serialization is bounded before writing any header.
- Separate user-selected absolute local adapter path review
  `AdapterSelection::inspect_selected` (canonical path, regular native
  executable header/permissions and metadata; common shells/interpreters
  refused), then explicit `confirm` for that exact presented path.
  `Session::new` consumes the approval and rechecks it. These checks are
  not a proof of adapter behavior, signature, cryptographic identity,
  OS sandbox, or permission to run it. Native LocalDebugSession::start
  requires a separate explicit start decision and rechecks the reviewed
  binary before spawn. No PATH search, scripts, workspace config, shell,
  arguments, arbitrary startup/replayed commands. Metadata checks are not
  a cryptographic identity; a path replacement race cannot be eliminated
  by path-based OS spawn. Only knowingly trusted native adapters belong
  here.
- Debug-console protocol observations for explicitly reviewed target
  sessions: typed stdout/stderr/console chunks with 8 KiB retained UTF-8
  per event; newline/tab preserved and other controls and bidi formatting
  escaped. Truncation is explicit. Group/source/variable/data metadata is
  ignored, and telemetry/unknown categories are never forwarded. This is
  not terminal interpretation, expression evaluation or a source link.
- Exit observations are distinct: an adapter-reported signed 32-bit target
  exit code is retained in TargetExited/StatusSnapshot independently of
  the exact owned adapter child OS exit/reap status. The target exit
  invalidates all execution/source handles immediately and permits only
  bounded remaining output and termination observations before adapter
  shutdown; termination before the exit report also preserves late output
  and that code without reopening controls. No new launch or detach action
  is generated. A missing adapter termination/cleanup is a separate bounded
  transport failure, not evidence that a target is alive or dead.
- DAP initialize, one separately reviewed launch request, initialized event
  and optional explicit configurationDone. TargetSelection reviews an exact
  canonical native binary inside the approved canonical local workspace
  directory, root and executable metadata, and bounded literal argv (64
  arguments, 16 KiB total). Approval is bound to exact displayed program,
  cwd, arguments and current SessionId. The serialized worker rechecks the
  identities before constructing only {program,cwd,args,stopOnEntry:true,
  noDebug:false}. No environment, shell, dynamic variables, raw launch options,
  preLaunchTask, attach, or restart. These fields are a common adapter
  profile, not a universal DAP launch schema; adapters may reject it.
  The trusted adapter itself has ordinary OS permissions and controls the
  target. Header/metadata checks are not a sandbox or proof of what the
  adapter will execute; intervening path replacement remains possible.
- Launch may precede the initialized event and the adapter may defer its
  launch response until configurationDone. The launch request has a
  bounded 60-second deadline while the user explicitly configures it.
  ConfigurationDone requires the separate launch consent and capability,
  initialized event, no pending breakpoint request, and an explicit action.
  A reordered entry-stop event is preserved across late successful launch
  and configuration acknowledgments. Execution controls activate only
  after launch acknowledgment and any required configuration acknowledgment.
- One explicitly confirmed source grant per session (canonical identity
  verified by caller, exact path and live document revision), no source
  text or workspace path automatically shared. Set/replace complete list
  of unconditional source breakpoints, including line/UTF-16 column;
  parse adapter verified/unverified status and relocation returned in
  request order. Breakpoint replacement/the grant change invalidates
  previous source-dependent results. Only adapter locations for the
  exact selected grant can be used for navigation; unrelated source paths
  and positive sourceReference cannot load anything. No expressions,
  conditional/hit/log/instruction/function breakpoints or unsolicited
  breakpoint event mutation. User would have to explicitly clear the
  previous adapter source's breakpoints before changing source if needed.
- Threads, bounded stackTrace pages, scopes, variable pages and child
  handles. Literal text labels escape control and bidi formatting
  characters; no ANSI styles, clickable URLs, commands, evaluateName or
  memory references are retained or interpreted. Lazy variable evaluation
  disabled. Only handles received for the current session/pause/source
  grant may request next data, and thread stack retrieval is limited to
  a known stopped thread. No external source retrieval, automatic
  navigation or file opening; explicit current selected document navigation
  must still check real buffer UTF-16 conversion and revision.
- Explicit direct user action required for continue, next, stepIn, stepOut,
  and pause. All require an acknowledged reviewed target and current known
  thread handle. Pause requires a running thread and its acknowledgment
  does not establish a stopped state. Single-thread requests only when
  advertised. On resume/continued/stopped/
  invalidated or thread lifecycle changes, discard stale inspection
  handles/results instead of allowing old IDs into a new pause. A partial
  continue preserves other known stopped threads (their snapshots must
  refresh); an all-thread stop with no definitive list is conservative.
  A newer stop supersedes a late resume ack/threads reply; duplicates and
  messages from another session cannot change current session state.
- Explicit disconnect with `terminateDebuggee:false` only for adapters
  advertising support to honor that field. No terminate/restart, no
  guarantee a native adapter will honor a request. A caller can close
  just the local protocol model; this does not kill/reap an actual child
  or control a target. Native stdio handles detach/EOF/disconnect deadline
  and direct adapter child exit separately; no targets or process groups
  are terminated by this transport.
- A reverse adapter request (including runInTerminal or startDebugging)
  is always denied with a typed unsuccessful DAP response. Adapter
  output/links/restart hints, unsolicited capability/unknown events are
  not interpreted. No evaluate, setVariable, memory/disassembly,
  data breakpoints, target auto-attach, extension or task execution.
- Bounded in-flight requests (16), one page (128 rows), thread count
  (256), live pause frame/reference count (2,048), source breakpoints
  (256), bounded display strings (512-byte names, 4 KiB values). Native
  worker drives expire at bounded monotonic deadlines (default 15s
  initialize, 5s requests, 3s shutdown) independently of UI polling.
  State-changing request timeouts or malformed responses fail closed;
  inspection timeout frees only that request.
- macOS/Linux native stdio: selected absolute binary, private 0700
  temporary cwd, environment cleared except TMPDIR, no argument or shell,
  stderr discarded. One worker owns the typed model and exact Child;
  nonblocking pipes use incremental bounded decoder, no blocking reader
  threads even if pipe handles are inherited. Bounded 8-action queue,
  16-event queue, four serialized frames, 64 KiB/tick read/write budget.
  Overflow/invalid frames/partial stale request fail closed; stale wholly
  unsent requests are dropped rather than transmitted after source/stop
  invalidation. Direct-child exit/timeout/drop reaps the exact Child,
  never process-name/PID lookup or a process-group kill. The native binary
  has the user's OS permissions, and this transport is not a sandbox or
  a guarantee about independently spawned descendants. StatusObserver
  retains terminal failure/exit/reaped status even if event queue is full.
  Native transport is intentionally not provided on unverified Windows/other
  targets.

## Native workbench connectivity panel

Run and Debug (activity bar or command palette) opens the native side view:
compact adapter actions and VARIABLES, WATCH, CALL STACK and BREAKPOINTS
sections. Debug Console in the bottom panel displays connection status and
literal transport notices only. It does not expose a target-evaluation input.
Configure Adapter opens a separate local executable review dialog. Enter a trusted native
executable's absolute local path and the protocol adapterID, then choose
Review executable. Inspection and confirmation's metadata recheck run off
the UI thread. The review shows the canonical path and adapterID and warns
that the program runs with your OS permissions. Control/bidirectional path
formatting and non-displayable canonical names are rejected. Choose Start
trusted adapter separately; changing inputs invalidates the review, and
cancelling an in-flight review discards its result. Merely opening the view,
reviewing, cancelling, changing workspaces or restoring editor state never
starts an adapter. There is no discovery or automatic restart.

The panel drains the existing bounded session event queue even while hidden.
Connection alone reports protocol initialization and advertised capabilities
without sending a launch or configurationDone request. **Review Launch
Target…** is a separate view selecting a native compiled program inside the
approved single workspace folder, literal arguments (one per line), cwd
and stopOnEntry. The second explicit **Run Reviewed Target** action requests
execution by the trusted adapter. **Finish Debug Configuration** is separate
when the adapter advertises it. In that review dialog, explicitly choose
**Load .vscode/launch.json** to read a bounded JSONC version 0.2.0 catalog
(256 KiB, 128 configurations) from the held single selected folder. The
catalog only supports standalone `request: launch` rows whose `type`
matches the exact connected reviewed adapter ID, bounded literal `args`,
absolute native workspace-descendant `program` (or `${workspaceFolder}/`
followed by a literal descendant), and the exact root `cwd` (or
`${workspaceFolder}`). `stopOnEntry:true` and `noDebug:false` are the fixed
reviewed payload. Attach, compound execution, dynamic inputs/variables,
preLaunchTask, env, console, arbitrary options and unsupported types are
not executed or interpreted. Selecting a supported row prepares a separate
canonical native executable review, not a launch. The reviewed config's
stamp and contents, root allocation and freshly reopened root identity
are checked before disclosure; changed configurations require reloading.
Manual target review likewise validates the actual held root identity
and canonical descendant before inspecting the binary. Only **Run Reviewed
Target** submits an exact typed launch; the existing adapter worker also
rechecks the target/root metadata. Attach, watch/evaluate and target
termination remain unavailable. Adapter-originated strings remain literal.

The active saved file under one approved single folder can separately be
reviewed for unconditional source breakpoint lines (maximum 256, positive,
within that saved document). F9 (**Debug: Toggle Breakpoint**) and a plain
primary click in the existing editor glyph margin toggle a sorted local
draft for that exact saved active source, even without an adapter. The small
and virtual editor glyph margin paints the local draft using the pinned
`debugIcon.breakpointForeground` theme color, with an exact row/owner/stamp
check; glyph clicks do not move the caret or turn into line-selection drags.
This is a one-source draft: switching document/root or changing its epoch
clears it, and dirty/unsaved files and stale/busy source revisions cannot be
toggled. Draft markers indicate the requested local lines, not adapter
verification or transmission. The Debug Breakpoints section distinguishes
the local draft from the applied adapter rows; no F9/glyph click sends a path
or installs a breakpoint. The same explicit source review and separate
apply action remain required. A second approval displays the exact absolute
path and sorted line list. A bounded worker reads the same no-follow held
folder descriptor and exact file stamp, and compares the saved snapshot.
It also reopens the exact canonical root pathname before/after reading to
refuse physical replacement before disclosure; the cached held descriptor
alone cannot detect a replaced path. Changes in working-copy ID, document instance
or mutation epoch, file identity, saved snapshot or root allocation revoke
the local grant and its presentation. No automatic sharing on open/edit,
no source content is sent, no adapter-selected path is opened, and no
breakpoint response can navigate the editor. The native executable still
has ordinary OS permissions. Explicitly applying an empty list clears
that adapter source's breakpoints; revoking only the local source grant
does not remove previously installed remote breakpoints.

A source-reviewed adapter-reported paused state or acknowledged reviewed
target permits explicit bounded inspection:
thread list, then selected stopped-thread stack (32 frames), selected frame
scopes, and selected non-lazy scope/child variable page (64 entries). No
automatic variable evaluation, stepping or resume. The target controls
require an acknowledged reviewed target and a currently selected,
origin-checked thread. User clicks pause/continue/step explicitly; while
a control request is pending or thread rows are stale, controls are
disabled. Session, pause/source origin and exact grant checks clear
obsolete rows and block stale handles.
The adapter is not certified to have a target attached; a stopped event is
only its reported protocol state. Adapter-originated strings remain literal.
Disconnect is offered only for an initialized adapter advertising
nonterminating disconnect support, and requires a separate user click.
Abort only stops the owned local adapter process (not independently spawned
descendants); startup cancellation aborts any late returned transport.
Completion distinguishes exact-child reaping from unconfirmed cleanup.
No real third-party target/adapter certification, attach, full launch.json
schema, watch evaluation, cross-source navigation, multi-source breakpoint storage,
conditional/exception breakpoints or adapter-resolved gutter markers are
provided in this slice.
The native side-view and console layout follow Code-OSS
`src/vs/workbench/contrib/debug/browser/debugViewlet.ts` and
`debugToolBar.ts` (pinned revision below), with explicit connection and
disclosure dialogs and explicitly reviewed local-native launch controls.

## Integration contract
1. Inspect a user-selected trusted adapter off the UI thread, show exact
   canonical path and that a native program has normal user permissions,
   request separate consent, then create a single local Session. Never
   use launch.json/task.json or extension declarations to auto-launch.
2. Separate user consent for starting the reviewed binary through
   LocalDebugSession::start on macOS/Linux. Only typed Action values
   accepted; no public raw send or Child handle. A separate approved target
   is consumed by Action::LaunchTarget; the executable/args/root are
   inspected and displayed before approval and rechecked on the worker.
   DAP launch inherently runs code via the adapter and requires this
   second consent; attach is not provided.
3. LocalDebugSession owns serialization, framing, exact session ID,
   deadlines and cleanup. Submit actions nonblockingly, drain typed Event
   results; inspect StatusSnapshot independently to clear rows on terminal
   failure/exit, including a full queue. Reverse requests receive automatic
   typed refusals only. Protocol-only Session remains available for
   deterministic in-memory tests.
4. Require explicit confirmation of each selected source path/revision
   bound to that SessionId using SourceGrant::confirm and Action::SetSource.
   Use authoritative working-copy ID + monotonic mutation/replacement
   epoch in the caller to ensure revisions cannot alias a different
   document at the same path. Invalidate `clear_source` on edit, file
   replacement or tab/root switch rather than silently sharing other files.
   Action::SetBreakpoints accepts only that exact grant.
5. Render typed `Update` fields literally. Discard outdated origins via
   LocalDebugSession::origin_is_current. Only execute current-document
   navigation when user clicks, LocalDebugSession::location_is_current
   verifies current selected source/path/revision and current Session,
   and caller checks the
   live working-copy epoch and UTF-16 line/column through fe-buffer.
   Never follow adapter sourceReference, unknown paths, labels, URLs,
   evaluateName, memory or terminal commands.
6. Handle scopes/variables expansion and stepping by explicit action
   using freshly returned handles only, with a confirmed active target for
   any execution-control action. No stale handles across steps,
   partial continuation, source revisions or session restart. The model
   intentionally invalidates more than strictly necessary in several
   cases; correctness/scope first.

## Source derivation and tests
Pinned local MIT Code-OSS revision
`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`:
- `src/vs/workbench/contrib/debug/common/debugProtocol.d.ts`:
  ProtocolMessage/Request/Response/Event, Initialize, SourceBreakpoint,
  Breakpoint, StackFrame, Thread/Scope/Variable, continue/step/disconnect
  arguments, capabilities and reference lifetimes.
- `src/vs/workbench/contrib/debug/common/abstractDebugAdapter.ts`:
  outbound sequence and matching response request, events distinct from
  responses and adapter reverse requests.
- `src/vs/workbench/contrib/debug/node/debugAdapter.ts`: Content-Length
  framed transport semantics and adapter process stop contract. Fe Code
  implements its own native stdio lifecycle from that contract and its
  native LSP worker conventions; socket/named-pipe/target launch machinery
  is not ported.
- `src/vs/workbench/contrib/debug/browser/rawDebugSession.ts`:
  initialize/capability and typed request/message handling. Its reverse
  execution actions are deliberately refused here.
- `src/vs/workbench/contrib/debug/browser/debugSession.ts`:
  stopped/continued thread semantics and stale result suppression.
- `src/vs/workbench/contrib/debug/common/debugModel.ts`: stack pages,
  scopes/variables lifetime. No lazy evaluation here.
- `src/vs/workbench/contrib/debug/test/node/streamDebugAdapter.test.ts`:
  adapted framed initialize request/response contract, UTF-8 byte counts
  and multi-message fragmented input. Native fixture verifies actual
  interrupted/fragmented stdio processing without any real target.
- `src/vs/workbench/contrib/debug/test/browser/debugSession.test.ts`:
  adapted stale/newer stop, late threads reply and partial continue
  preserves unaffected threads contract tests. Rust tests additionally
  cover explicit approvals, source scoping/rebinding, reverse request
  denial, typed inspection through DAP frames, timeouts and wire bounds.

Copyright (c) Microsoft Corporation. All rights reserved. MIT license
preserved at `docs/parity/CODE-OSS-LICENSE.txt`. Local protocol limits,
selection/trust gating and conservative request state are Fe Code
implementations of the observable contract, not a port of VS Code's
complete debug service or extension-host debugging ecosystem.

### Verification
Default tests (framing, model, incremental decoder) run offline. Explicit
synthetic process lifecycle verification on macOS:
cargo test --features fixture-adapter -p fe-dap -- --test-threads=1
Fixture mode is a fixed protocol adapterID, not executable arguments.
Lifecycle tests cover real framed initialize/configuration/inspection/step,
reverse refusal received by fixture, explicit nonterminating detach,
acknowledged disconnect that refuses exit, child crash/malformed frame,
initialization and noncritical request timeouts, unread update queue flood,
idle handle drop/reap, and an initialize-acknowledged adapter waiting for
unsupported target launch. No real third-party adapter or project tested.

The default workbench tests cover inert rendering, cancelled/stale reviews,
reviewed executable replacement, and literal/ambiguous path validation.
For an opt-in real process workbench test using the same fixed synthetic
fixture (no interactive launch/configuration/target):

`cargo build --locked --offline -p fe-dap --features fixture-adapter --bin fe-dap-fixture`

`cargo test --locked --offline -p fe-code --bin fe-code --features debug-fixture debug_panel::`

Both commands use the same Cargo target directory and profile. The additional
test checks explicit starts, capability replies, graceful nonterminating
disconnect, local abort, startup cancellation and workbench drop, with exact
owned-child reaping confirmed whenever a fixture child starts. The
inspection-only fixture also emits a synthetic paused event after a
reviewed temporary source's breakpoint response, exercises threads,
stack, scopes and variables, and refuses actual configuration/target
requests. The launch-target fixture instead validates the exact common
native launch payload, sends initialized after launch and entry-stop
before config/launch acknowledgments, and simulates step, continue and
pause. Workbench tests also cover explicit target review, replacement
root invalidation and fresh selected-thread control. Further synthetic
launch catalog tests verify inert bounded JSONC, supported/unsupported rows,
exact adapter and root scope, changed config refusal, and separately
reviewed launch/configuration through the same fixed native adapter fixture.
The output-exit fixture modes additionally test stdout/target-exit/stderr
through the actual local framed pipe in both termination orders and a
missing-termination timeout. These markers are emitted by the synthetic
adapter, never a launched debuggee.
No actual target program, native physical-input or third-party debug target
certification follows.
