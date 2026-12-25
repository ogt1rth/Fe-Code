# fe-watch

Native **metadata-only bounded polling** for one explicitly selected workspace.
It is not a recursive filesystem indexer or native OS notification service.
The root's direct children, at most 64 explicitly expanded directories'
direct children, and at most 128 open-document paths are observed. Ordinary
generated dependency/build directories and VCS management entries are excluded
from automatic listing. Exact open documents/expanded locations can be observed
even if their enclosing generated directory is excluded. No symlink or
mounted child-volume traversal and no file contents are opened.

The dedicated worker waits between polls (default 500ms, configurable 100ms–30s);
each poll visits at most 8,192 candidates including ignored entries. The pending
queue retains at most 2,048 paths, with create/delete and repeated changes
coalesced. `take_changes` is nonblocking apart from a short in-memory mutex;
it returns relative paths with Added/Modified/Deleted. A rename normally yields
Deleted + Added; atomic replacement at the same path is Modified. Case-spelling
changes remain distinct. Parent deletion and explicitly monitored child-file
deletion are retained separately so an open document can be marked stale.

An incomplete scan or queue overflow discards partial events and signals
`overflow` for explicit refresh. The worker does not turn a partial scan into
mass deletion events. `WatchStatus.ready` covers only the current generation's
complete baseline; on target changes no synthetic add/delete is fabricated
merely by opening/closing a tab or expanding/collapsing a directory. Existing
scope changes remain observable. Root replacement never silently switches the
watcher to the replacement path. `root_unavailable` reports an unavailable or
replaced root; the caller may ask the user to reopen it. `stop`/Drop cancel
future notifications and wake the worker, without a blocking UI-thread join.

Poll metadata cannot detect changes that begin and end within a sampling
interval or modifications invisible to inode/length/time/mode comparisons.
It does not guarantee a coherent snapshot while an unrelated writer mutates
directory entries during scanning. It may combine distinct observed changes
before the UI drains the queue. No claim of inotify/FSEvents or Code-OSS
recursive watcher equivalence is made. UI must use a fresh scoped baseline
check before saving/reloading an open document; never overwrite unsaved text
because of a watcher event. The native Unix backend has been exercised on
Intel macOS only; non-Unix returns Unsupported.

## Code-OSS provenance

Source checkout revision `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`.
Derived source/test concepts retain Microsoft copyright and upstream MIT notice
(`LICENSE-CODE-OSS.txt`).

- `src/vs/platform/files/common/watcher.ts`: adapted coalescer rules for
  CREATE→DELETE cancellation, DELETE→CREATE update, CREATED→UPDATED
  preservation and case rename spelling.
- `src/vs/platform/files/test/common/watcher.test.ts`: adapted coalescer
  regression cases.
- `src/vs/platform/files/test/node/nodejsWatcher.test.ts`: adapted
  nonrecursive folder/file CRUD, same-path atomic replacement, and stop
  preventing pending updates from restarting watches.
- Added poll-specific scope, no-follow, metadata-only, overflow, rebase and
  root identity tests using disposable temporary directories.

No GUI refresh, dirty-buffer overwrite, native notification service, or platform
other than Intel macOS is tested by this crate. Run `cargo test -p fe-watch -j 2`
after registering the crate.
