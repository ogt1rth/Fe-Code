# Fe Code · Coding agent (Ask + Agent)

Open **Chat: Open Chat** and select the native Codex executable. **Detect
Codex** checks bounded standard native package locations only when clicked.
When using npm's installation, choose the actual executable within the
platform package, not its JavaScript launcher. The provider must already
be configured/authenticated outside Fe Code. The editor reads neither auth
records nor user Codex configuration.

Select a workspace or use the current workspace, type a prompt, review the
canonical executable and directory plus exact text, then choose **Send
reviewed prompt**. The editor starts that one provider process, sending the
prompt on stdin; it never sends unsaved buffers or automatically attaches
files. Fe Code does not use a shell launcher, execute returned text or apply
model edits. User-approved binaries have the user's OS permissions and must
be trustworthy. The provider is configured for read-only sandboxing of its
commands, no approval escalation, no shared daemon, no saved session, and
no inherited user config/rules; provider auth remains available. Read-only
is not filesystem confinement. The provider may read files outside the
selected directory and transmit relevant code during the explicitly approved
task; the review warns about this.

The native stream recognizes bounded Codex exec JSONL turn and public item
events, including assistant messages and command status. Tool arguments,
private reasoning and raw stderr are not embedded. Oversized/malformed
events are omitted with a notice, and reported file changes stop the task.
The editor can Stop an active task and cancels/reaps its child on shutdown.

**Agent** mode is a separate, explicitly reviewed workspace-write task. It is
available only for the currently open ordinary workspace, with no dirty or
externally conflicted editor at authorization. The separate **Authorize edits
& send** control permits the selected provider to write files inside its
default workspace sandbox. Additional writable roots are empty, shell network
access is disabled, and both standard and environment temp-directory writable
exceptions are excluded. The provider itself still connects to its service.
Agent binds the held physical identity of the already open ordinary workspace,
not just its pathname. The no-follow directory check repeats at review, send,
worker launch and periodically while the provider runs. A same-name replacement
or lost app workspace scope revokes the task; a dirty buffer also cancels it.
The child checks its actual working-directory identity immediately before exec.
Provider working-directory resolution and sandbox behavior remain the trusted
provider's boundary; these checks do not imply an OS filesystem confinement
proof. The owning unreaped leader provides safe group cleanup before its PID can
be reused, even after normal exit. Deliberately detached processes are not
asserted to be contained by group supervision. Edits already made on disk can
remain after cancellation.

Typed provider-reported change paths must stay lexically inside the approved
root, and are shown as a bounded summary (not trusted disk evidence). **Review
Source Control** opens the actual workspace SCM view. The normal watcher
marks open clean files changed; **Reload from disk** remains explicit. The
editor does not silently apply provider changes, overwrite local dirty
buffers, or promise to undo external writes.

These are real independent tasks, not extension-host compatibility, Copilot, agent model
selection, multi-agent sessions, persistent/multi-turn chat history, arbitrary
MCP configuration, or cross-platform process sandboxing. Unsupported platform
launches fail closed. Tests with the fresh `fe-agent-fixture` feature compile
and run a self-authored synthetic native provider only, never real Codex.
