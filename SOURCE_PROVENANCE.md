# Source provenance for the initial public preview

This repository begins with a reviewed source-only import of Fe Code's tested
local-development baseline `eb5555b9caebec3f678b6a91d6cb4fcba95d3cf5`.
That historical development identifier belongs to the prior local history;
this new public repository intentionally does not contain that history.
The application and test source is from that baseline (six modified-file notice-only comment additions, not behavior changes); public documentation,
GitHub CI, first-party licensing and attribution, and a clearly labeled
historical application screenshot and exact originally supplied README artwork
are added for this import (the adapted production icon is unchanged). Non-runtime
internal development notes and generated private benchmark result files are
not distributed. The actual benchmark fixture and verifier sources remain
where applicable; scripts with historical Git-object or result prerequisites
are not guaranteed to run from the initial public clone without recoverable
inputs.

Upstream behavior/source references remain pinned and appropriately attributed:

- Microsoft Code-OSS `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d` (MIT).
- RSCode `dafea1fcdf7d9282d90fbd74d361bcbfd6827402` (Apache-2.0 and retained
  Code-OSS MIT notices), selected source-derived native geometry and related
  bounded modules, not the entire RSCode renderer or extension host.

The historical verified source baseline passed 1,216 workspace tests (532
native app tests included), zero failures, separate headless and protocol
fixture suites, and strict all-target Clippy on Intel macOS. An exact optimized
private development artifact independently passed its static integrity checks
and 532 release-profile native app tests. These historical results describe the
baseline, not GitHub Actions outcomes for a new commit, other operating systems,
a public binary release, or full product performance/feature parity.

The GitHub workflow uses the [official hosted runner labels](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)
`macos-15-intel` (x86_64), `macos-15` (Apple Silicon), and `windows-2025` (x64).
It configures full default-portable app builds/tests on macOS; Windows runs
only the selected experimental core Rust crates (buffer, editing, find, viewport,
UI layout, selection, navigation, keybindings and syntax), not the complete
application or Unix-only storage/terminal/watcher. This is new CI configuration,
not evidence that any hosted runner has already passed. See [README](README.md), [contributing](CONTRIBUTING.md),
[roadmap](TODO.md) and [third-party notices](THIRD_PARTY_NOTICES.md).
