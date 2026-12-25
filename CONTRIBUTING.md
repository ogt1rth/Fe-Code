# Contributing to Fe Code

Fe Code is a limited native Rust editor in active development. We value
small, reproducible improvements over broad claims of parity. See
[TODO.md](TODO.md) for priorities and [README.md](README.md) for current
platform support.

## Report a bug

Open an issue with:

- Exact Fe revision, build profile, OS/architecture, Rust version and grammar
  backend (portable or native-static).
- Minimal reproduction using a small, synthetic local workspace, expected
  behavior, actual behavior and relevant error/test output.
- For appearance/input bugs: screen size, scale, theme and a client-only
  screenshot from a disposable demo, if useful. Distinguish a screenshot from
  a headless paint or geometry result.

Please remove private source, absolute personal paths, credentials, account
data and unrelated application/desktop contents. Do not attach third-party
binaries, extensions or copyrighted source you are not authorized to share.
Report suspected security vulnerabilities privately through GitHub's
security reporting if enabled; avoid publishing exploit details before
maintainers can assess them.

## Build and verify

Use Rust 1.94.0 and a suitable native linker. The verified development
platform is Intel macOS; contributions improving other platforms are welcome,
but a successful component build is not native app certification.

```sh
rustup toolchain install 1.94.0 --component clippy
cargo +1.94.0 fetch --locked
cargo +1.94.0 test --offline --locked --workspace -j1
cargo +1.94.0 clippy --offline --locked --workspace --all-targets -j1 -- -D warnings
```

Check changed code with its targeted tests first. Commit the proposed change
locally, then run the immutable background gate on that exact commit:

```sh
RUSTUP_TOOLCHAIN=1.94.0 tools/verify/frozen-check.sh "$(git rev-parse HEAD)"
```

When the documented Oniguruma 6.9.10 static development dependency is
available, also use the explicitly selected native-static gate. Keep both
backend results separate. Never rerun a live package/verification target
in parallel or remove another verification's lock.

Default tests must remain noninteractive and use disposable fixtures.
Opt-in PTY/LSP/DAP/extension tests must use reviewed local executable paths
and purpose-built controlled inputs; don't launch the developer's real
project, shell profile, account or provider as a test shortcut. GUI-smoke
commands intentionally open a window and belong to separate explicit
foreground test sessions.

## Pull requests

1. Explain the user workflow or failing behavior addressed. Prefer a narrow
   change that does not alter unrelated functionality.
2. For a port, cite the exact upstream revision/files and preserve all
   required MIT/Apache/asset and dependency notices. Keep independent
   implementation and licensed translation provenance distinguishable.
3. Add an actual test through the relevant command/model/render/service
   boundary, including stale identity, cancellation, Unicode or dirty-file
   regressions when appropriate. A matching command name or decorative
   control is not proof that the feature works.
4. Include test results, any known opt-ins/skips and platform/backend
   tested. Do not weaken assertions, scope checks, resource caps or input
   ownership to make a test pass. If functionality is unsupported, label it.
5. For UI changes, derive dimensions from the source and verify actual
   native paint and pointer routing at representative sizes; no generated
   mockups sold as running product. Preserve accessible names, every real
   action, and independent model/view identities.
6. For performance, include exact revisions, compiler/profile, platform,
   generated corpus, equal operation/output oracle, repeats and raw
   measurements (including regressions). Separate engine and full-app
   results; smaller scope, missing output, fewer features or lower safety
   checks cannot count as a win.

Do not include generated build directories, private captures, provider
credentials or user configuration. Keep code, fixtures, documentation and
required notices reviewable. Contributions are subject to the repository's
first-party license and retained third-party terms.
