#!/bin/sh
# Reproducible, offline, background-only functional checks. Never opens a GUI,
# uses accessibility, signs, uploads, or modifies the reference checkout.
set -eu
# Parse the complete runner into memory before long compiler subprocesses.
# Active editor development can otherwise change offsets under /bin/sh, so a
# shell that refills its script buffer resumes in the wrong command.
frozen_check_main() {
umask 077
if [ "$#" -gt 1 ]; then echo "usage: frozen-check.sh [commit]" >&2; exit 2; fi
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
rev=$(git rev-parse --verify --end-of-options "${1:-HEAD}^{commit}")
target="$root/target/frozen-verification"
base="$root/target/verification-reports"
mkdir -p "$target" "$base"
lock="$target/verify.lock"
if ! mkdir "$lock" 2>/dev/null; then
    echo "Another verification holds $lock; do not remove a live lock." >&2
    exit 2
fi
trap 'rmdir "$lock"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
stage=$(mktemp -d "$base/check-XXXXXXXX")
mkdir "$stage/source"
git archive --format=tar --output="$stage/source.tar" "$rev"
tar -xf "$stage/source.tar" -C "$stage/source"
# git archive preserves commit-time mtimes. Cargo can otherwise reuse a
# first-party fingerprint from a different source export whose build is
# newer than this snapshot. Refresh only extracted regular-file mtimes;
# the exact Git-archived bytes and modes remain unchanged.
find "$stage/source/crates" -type f -exec touch {} +
cd "$stage/source"
# Immutable snapshots are never edited in place. Per-crate incremental state
# cannot benefit the next exact export, and repeated gates otherwise retain
# many gigabytes of unusable object/debug data. Keep dev/test assertions;
# these gates do not need full debugger symbols. Product builds are separate.
export CARGO_TARGET_DIR="$target" CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
{ printf 'source=%s\n' "$rev"; rustc -Vv; cargo -V; uname -sm; printf '%s\n' 'incremental=0' 'dev_debug_info=0' 'test_debug_info=0'; } > "$stage/environment.txt"
printf 'Background-only checks for %s\nReport: %s\n' "$rev" "$stage"
run() {
    log=$1;shift
    if nice -n 10 "$@" > "$stage/$log.log" 2>&1; then
        printf '%s: PASS\n' "$log" >> "$stage/result.txt"
    else
        printf '%s: FAIL (see %s/%s.log)\n' "$log" "$stage" "$log" | tee -a "$stage/result.txt" >&2
        tail -n 24 "$stage/$log.log" >&2
        exit 1
    fi
}
backend=${FE_CODE_GRAMMAR_BACKEND:-portable}
case "$backend" in
  portable) feature= ;;
  native-static) feature=fe-code/native-grammar-static ;;
  *) echo 'Expected FE_CODE_GRAMMAR_BACKEND=portable or native-static' >&2; exit 2 ;;
esac
printf 'grammar_backend=%s\n' "$backend" >> "$stage/environment.txt"
run workspace-tests cargo test --offline --locked --workspace -j1 ${feature:+--features "$feature"}
run viewport-contract cargo test --offline --locked -j1 -p fe-code ${feature:+--features "$feature"} --example engine-sample headless_contract
run lsp-child-fixture cargo test --offline --locked -p fe-lsp --features fixture-server -j1
run dap-child-fixture cargo test --offline --locked -p fe-dap --features fixture-adapter -j1 -- --test-threads=1
run strict-clippy cargo clippy --offline --locked --workspace --all-targets -j1 ${feature:+--features "$feature"} -- -D warnings
awk '/test result: ok/ {n+=$4} END {printf "workspace tests passed: %d\n",n}' "$stage/workspace-tests.log" >> "$stage/result.txt"
awk '/test result: ok/ {n+=$4} END {printf "feature-on LSP tests passed (includes default suite): %d\n",n}' "$stage/lsp-child-fixture.log" >> "$stage/result.txt"
cat "$stage/result.txt"

}
# Parse main invocation and exit as a single compound command before running.
{ frozen_check_main "$@"; exit $?; }
