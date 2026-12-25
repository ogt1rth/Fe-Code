# Fe Code terminal pilot

The terminal model alone is inert. An explicit ordinary **New Terminal**
(or user opening an empty Terminal tab) immediately creates an independently
owned native default login shell in the selected approved workspace (macOS/Linux),
or validated canonical account HOME when no workspace is open. The standalone
HOME directory is held only for the explicitly requested terminal; it does not
open an editor workspace or enable tasks/debug/project discovery. The click/shortcut itself is the launch authorization; no second modal for
a normal fixed profile. The exact shell, workspace/cwd, HOME and bounded
reviewed environment are validated and rechecked before spawn. Use the
profile selector to explicitly review alternate/custom Fish, Zsh or Bash
profiles, exact canonical executable, flags, cwd, HOME and environment,
then confirm **Start reviewed shell**. The actual local supported absolute
`$SHELL` is preferred (Fish on the development Mac). If the GUI process
does not carry a supported SHELL, a bounded OS account login-shell record
lookup is used before fixed conventional platform candidates. Discovery
labels local-environment, OS-login-shell, and conventional profile sources. Discovery inspects
only recognized native shell paths. It runs no shell/version probe,
interprets no shell configuration and performs no PATH search. Automatic
ordinary-click launch is available only when the selected default matches a
fixed platform candidate's exact native executable identity in a standard
system/Homebrew installation path; arbitrary account/environment shell
paths require explicit profile review. No binary-attestation claim.

Login shell (default) uses the selected shell's normal login/interactive
flags and real HOME. It explicitly permits login and interactive profile
scripts and normal shell-configured history; such scripts execute with
your own OS permissions. Clean shell is separately selectable: Bash
`--noprofile --norc -i`, Zsh `-f -i`, or Fish
`--no-config --interactive`. Clean mode requests no user startup scripts
and disables history where supported; system shell startup code may still
run (e.g. zshenv). This is not a security sandbox. Only the reviewed
allowlisted PATH/locale/user fields and login-specific XDG/ZDOTDIR paths
are inherited, with explicit HOME, SHELL, TERM, COLORTERM and TERM_PROGRAM.
No ambient app/auth tokens are copied. Login scripts may customize the
environment after start. The held root and exact canonical working-directory path identities,
reviewed binary metadata and HOME identity are rechecked immediately before native PTY spawn; ordinary
path-based process launch still has a narrow OS replacement/fallback
race. Existing `start_user_shell` API remains the clean Bash pilot.

There is no automatic shell on construction, folder open, task discovery
or passive panel rendering. Deliberate Terminal tab/command, New Terminal
or focused new/split shortcut is the ordinary launch action. Ctrl+backquote
opens/focuses the Terminal (starting the default only if none exists), or
hides it while retaining the exact existing PTY; the focused shortcut is a
workbench action, never bytes submitted to the shell. Other shell,
task/provider execution requires its own explicit consent. Native Windows PTY, remote/persistent terminals, full
shell integration and per-command decorations remain unverified or unavailable.

The Rust screen model is vt100 0.18.1 (vte without the std feature: bounded
OSC storage). It preserves ANSI colors, cursor movement, normal and alternate
screens, UTF-8 across packets, scrollback and terminal input modes; callbacks
for clipboard/title/bell/window resize requests deliberately do nothing.
A bounded typed parser callback answers basic primary device attributes
(VT100 advanced-video only), status and cursor-position requests with
fixed protocol replies to the same owned PTY, without changing current
scrollback or forwarding arbitrary output. Unsupported queries are inert.
The workbench retains up to eight independent local terminal tabs, including
exited tabs until dismissed. Each tab has its own approved startup directory,
shell, PTY, screen and scrollback. New Terminal starts another normal default
shell directly; the profile selector is a separate review. Switching existing
terminal instances never starts a shell.
Only the selected tab accepts keyboard input. Stop confirms a stable terminal
ID and cannot act on a replacement. Dismissing a finished tab selects the
next tab at its position, or the previous one at the end. The startup folder
label is not a claim about the shell's current working directory. The
native panel body separates the emulator grid from a compact right-hand
terminal-instance list and Codicon new, profile, split and stop actions.
The default screen colors follow the active workbench palette and explicit
start/stop confirmations are separate dialogs. Nonselected tabs keep
draining when the panel is hidden.

A terminal group may contain up to four side-by-side independently owned
PTYs within the existing global eight-terminal limit. Split Terminal
starts a new shell beside the exact selected terminal. The inherited
normal validated default profile starts immediately, with the same original
approved workspace identity required. Alternate/custom profiles or shell-
reported cwd candidates retain separate explicit review; the inherited
profile/mode is proposed if still available. In an opted-in Fish shell, the
shell-reported current directory can be proposed for split review; it is
only metadata, never filesystem authority. The exact selected folder must
be canonical and inside that workspace, and is rechecked before spawn.
If the reported directory is outside the approved root, use the root;
invalid/replaced nested directories must be reviewed again.
Group IDs remain stable after the original pane is removed. Selection,
clipboard, input, scrolling, viewport resize and termination target
exact terminal IDs; a switch suppresses the previous pane's input batch.
The native split layout uses the upstream 80-point minimum, draggable
adjacent sashes and equalizes when panes are added, removed or a sash is
double-clicked. Only the active group is rendered; hidden siblings continue
polling bounded outputs. No vertical terminal split, group rearrangement
or persistent terminal process restoration.

## Optional Fish shell integration

Choose **Enable Fish shell integration** in the exact native profile review.
This adds a visible, fixed Fe Code-owned `--init-command` script to the
approved Fish arguments. Its event hooks emit bounded Code-OSS OSC 633
prompt, working-directory, command-start and exit-status metadata. Fe Code
parses only these fields from the typed terminal parser; it ignores command
text, environment reports, links and clipboard requests. The hooks do not
modify startup files or run arbitrary injected commands. The status/working
folder in the terminal's instance row and tooltip are shell-reported hints,
not trusted facts: any terminal program can emit those OSC sequences.
The instance row shows the latest reported command exit; exact per-command
scrollback gutter decoration/navigation, Bash/Zsh hooks, command text
capture and user-profile restoration are not implemented.

PTY implementation uses portable-pty 0.9.0, with bounded input/output queues,
nonblocking owned master file duplicates and background reader/writer/reaper.
The UI shares a total 64 KiB polling budget among all live tabs per iteration. Close cancels IO and terminates/reaps
the owned child, without using portable-pty's Unix writer's implicit newline
on drop. Detached child processes are not guaranteed to stop. After the
direct child exits, buffered final output is allowed to drain for at most
two seconds once exit is observed. There is no persistent process or output
log. The legacy clean Bash pilot uses a limited system PATH, HOME/LANG if
available, TERM, SHELL, PS1, INPUTRC and HISTFILE. Profile-specific
environment and login-vs-clean behavior are described above. The upstream
PTY builder could theoretically fall back to HOME if the validated
directory disappears in a narrow race; the held root and metadata
checks do not fully pin the spawned process's directory descriptor.
Native startup profile is intentionally not identical to VS Code's default
profile. Rendering uses visible screen cells, not a growing command transcript.

## Explicit Workspace Tasks (process-task pilot)

**Tasks: Review Workspace Tasks…** opens a native picker in the terminal
panel. Its initial state is inert. Choose **Load .vscode/tasks.json** to
read only the explicitly selected, single approved folder's task file
through the existing held workspace filesystem capability. It accepts
bounded UTF-8 JSONC version 2.0.0 (256 KiB, at most 256 rows). No filesystem
discovery, provider activation, extension startup, task execution or
workspace change starts a task. Configured rows show their type and
whether supported, including honest unsupported reasons.

Only `"type":"process"`, a literal absolute native executable path and
bounded literal string argv (64 arguments, 16 KiB aggregate) are supported.
The working directory is the selected workspace root, with the exact
literal root or `${workspaceFolder}` as the only supported cwd option.
No shell/interpreter/privilege-launcher command, shell expansion, PATH
discovery, variable substitution, inputs, dependencies, environment
overrides, OS overrides, problem matchers, provider tasks, presentation
options or automatic folder-open run. Group/detail are inert metadata.

Selecting a supported row reviews its current config stamp, exact root
identity and native executable header/metadata off the UI thread. The
approval view shows the actual canonical binary, each literal argument,
cwd and restricted environment. **Run reviewed process** is a separate
explicit action. The same root/config stamp, exact file content and
binary identity are rechecked immediately before native direct PTY spawn.
The task receives fixed system PATH, TERM=xterm-256color, workspace-root
HOME and SHELL=/bin/sh as metadata only (no shell is invoked by the
editor); no inherited tokens or user shell profiles. Using workspace-root
HOME also avoids portable-pty's fallback to the actual user home if the
requested cwd disappears. A narrow OS path replacement race still exists
between checks and process spawn; this is not a filesystem sandbox or
cryptographic executable attestation. The native program may execute
arbitrary code with the user's permissions, modify files or spawn its own
children. Independently detached processes are not guaranteed to stop.

After start, the task occupies a normal retained terminal instance with
its own PTY, label, output, exit state, and exact-ID stop. Closing the
picker, changing the selected root or dropping the workbench invalidates
stale review results; an in-flight start is cancelled, and a late started
session is dropped to stop/reap the owned child. The existing terminal
tab/PTY bounds apply. **Tasks: Rerun Last Task…** and the picker's **Rerun Last Task** action remember only the last successfully adopted
local task for the currently selected root. They open a fresh executable
review of its exact indexed catalog row (duplicate labels are distinct),
requiring the original config stamp and contents, selected root and a new
explicit **Run reviewed process** approval. A changed folder or task config
invalidates repeat; it never starts a child merely by requesting rerun. The
root pathname is also freshly reopened to detect replacement before spawn.
No task problem parsing, test discovery, automatic rerun, task dependencies
or full VS Code task parity is claimed.

The task distinction and picker semantics follow pinned Code-OSS
`src/vs/workbench/contrib/tasks/common/taskConfiguration.ts` (v2 and
process/shell distinction) and `src/vs/workbench/contrib/tasks/browser/taskQuickPick.ts`
(configured-task selection). Fe Code requires separate explicit load,
review and run because the full upstream task/trust/provider system is
not ported.

Code-OSS behavioral reference: pinned
`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`,
`src/vs/workbench/contrib/terminal/test/browser/terminalInstance.test.ts`
("should not create a process when workspace trust is denied"), adapted to
explicit launch consent; the Microsoft MIT notice retained in
LICENSE-Code-OSS.txt. The shell-editing shortcuts follow the same revision's
`src/vs/workbench/contrib/terminalContrib/sendSequence/browser/terminal.sendSequence.contribution.ts`.
Active instance selection, stable group behavior and adjacent fallback
on dismissal follow `src/vs/workbench/contrib/terminal/browser/terminalGroupService.ts`
(terminal instance selection and active-group removal), and
`terminalGroup.ts` (split-pane minimum, adjacent sash resizing, Sizing.Distribute). The terminal engine uses a different Rust PTY and
emulation backend; no xterm.js or extension APIs copied. The optional Fish
hooks and bounded OSC 633 metadata subset follow Code-OSS `shellIntegration.fish`
and the terminal shell-integration addon contract, not the full upstream integration.

The terminal emulator and task tests use fixed synthetic self-test
subprocesses in real PTYs, without user workspace commands or user
startup profiles. Separate profile tests use actual clean Bash and
available native Fish login in private disposable fake HOME and XDG
config directories with fixed fixture scripts, never the actual user's
home configuration. They verify clean startup omits the fixed user
profile and login reads the reviewed fake config. The opt-in clean Fish
fixture checks actual prompt/cwd/exit OSC metadata including escaped path
characters, no primary-DA timeout warning, and an independently reviewed
nested split in a disposable workspace and fake HOME. Replacing the exact
workspace or cwd path invalidates the stored review. The split profile
fixture uses two independently approved clean Bash PTYs in a disposable
HOME to verify isolated input/output, exact anchor/root validation, active
group visibility, and stable group identity after its first member is
stopped/dismissed. The synthetic fixture checks fixed ANSI
output, typed PING/Enter, terminal resize and exit. A separate test closes
with PING queued but without Enter and verifies that the fixture did not run
its temporary marker-file write after the session child has been reaped.
Multiple fixed PTY fixtures verify independent input/output, background
drain, retained final output, exact-ID stop, tab capacity and selection
after dismissal. The fixed synthetic process-task test executes only the
crate's own test harness in an explicitly selected temporary fixture
folder, verifies restricted environment, actual cwd, retained ANSI
output and exit; cancellation, modified configuration/binary and
unsupported metadata are checked before start. The native app picker
fixture similarly verifies no startup on render, explicit load/review/run
through the existing terminal instance lane, and a changed root discards
the old review. These are not full native-input or cross-platform tests.
