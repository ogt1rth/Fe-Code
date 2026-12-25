#!/bin/sh
# Prepare a local Finder-launchable app. Never opens a window or overwrites
# an existing package, uses no signing identity and makes no network calls.
set -eu
[ "$(uname -s)" = Darwin ] || { echo "macOS required" >&2; exit 2; }
if [ "$#" -gt 2 ]; then echo 'usage: tools/package/macos-dev.sh [debug|release] [verified-commit]' >&2; exit 2; fi
profile=${1:-debug}
case $profile in debug) flag=;; release) flag=--release;; *) echo "unknown profile: $profile" >&2; exit 2;; esac
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
# Explicit commit permits packaging an exact previously verified state even
# while workers edit newer sources. Never compile unstaged or untracked files.
if [ "$#" -eq 2 ]; then
    fullrev=$(git rev-parse --verify --end-of-options "$2^{commit}")
else
    fullrev=$(git rev-parse --verify HEAD)
    [ -z "$(git status --porcelain --untracked-files=no)" ] || { echo 'Checkpoint tracked edits first or supply an exact verified commit.' >&2; exit 2; }
fi
rev=$(git rev-parse --short=12 "$fullrev")
rootout="$root/dist/local-$profile/$rev"
mkdir -p "$rootout"
stage=$(mktemp -d "$rootout/package.XXXXXXXX")
# The team may continue committing during a build. Compile only a frozen Git
# export, not a moving working tree. Keep its source beside this private kit.
snapshot="$stage/source"; mkdir "$snapshot"
git archive --format=tar "$fullrev" > "$stage/source.tar"
tar -xf "$stage/source.tar" -C "$snapshot"
# Fresh checkout timestamps are essential to exact source provenance when
# Cargo reuses a target cache across snapshots. Only the export's regular
# file timestamps change; its bytes/modes and source.tar stay frozen.
find "$snapshot/crates" -type f -exec touch {} +
# Snapshot paths can reuse crate fingerprint names. Keep package binaries,
# fingerprints, and document-test artifacts out of the interactive build tree.
export CARGO_TARGET_DIR=${FE_CODE_PACKAGE_TARGET:-"$root/target/private-macos-package"}
cd "$snapshot"
# Isolate the actual linked executable while sharing dependency artifacts.
# --emit=link=... is a rustc output, not a later copy from a shared filename.
binary="$stage/compiled-fe-code"
# Never silently use a locally-installed dylib in a handoff. The static
# language-backend option requires both the versioned library and the
# matching upstream permission notice in this exact snapshot.
grammar_backend=${FE_CODE_GRAMMAR_BACKEND:-portable}
case "$grammar_backend" in
  portable) grammar_feature= ;;
  native-static)
    [ -f crates/fe-textmate/upstream/ONIGURUMA-6.9.10-COPYING.txt ] || { echo "Missing exact static grammar license" >&2; exit 2; }
    pkg-config --exact-version=6.9.10 oniguruma || { echo "Static grammar kit requires verified Oniguruma 6.9.10" >&2; exit 2; }
    grammar_feature='native-grammar-static' ;;
  *) echo "Use portable or native-static" >&2; exit 2 ;;
esac
CARGO_BUILD_JOBS=1 nice -n 10 cargo rustc --offline --locked -p fe-code --bin fe-code ${flag:+"$flag"} ${grammar_feature:+--features "$grammar_feature"} -- --emit="link=$binary"
if [ "$grammar_backend" = native-static ]; then
  if otool -L "$binary" | tail -n +2 | grep -q 'libonig'; then echo "Refusing external Oniguruma dylib" >&2; exit 2; fi
fi
[ -x "$binary" ]
bundle="$stage/Fe Code.app"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
install -m 755 "$binary" "$bundle/Contents/MacOS/fe-code"
install -m 644 assets/FeCode.icns "$bundle/Contents/Resources/FeCode.icns"
cp -R assets/codicons "$bundle/Contents/Resources/CodiconsNotices"
mkdir -p "$bundle/Contents/Resources/SetiNotices"
cp assets/seti/LICENSE.txt assets/seti/ThirdPartyNotices.txt assets/seti/NOTICE.md "$bundle/Contents/Resources/SetiNotices/"
if [ -d assets/xterm-reference ]; then
    mkdir -p "$bundle/Contents/Resources/XtermNotices"
    cp assets/xterm-reference/LICENSE-XTERM.txt assets/xterm-reference/LICENSE-ADDON-WEBGL.txt assets/xterm-reference/NOTICE.md "$bundle/Contents/Resources/XtermNotices/"
fi
cp docs/parity/CODE-OSS-LICENSE.txt "$bundle/Contents/Resources/"
# The native RSCode-derived view geometry uses the pinned Apache-2.0
# source plus its retained MIT attribution. The package must carry
# those exact notices alongside the already required Code-OSS license.
if [ -d docs/parity/rscode-reference ]; then
    mkdir -p "$bundle/Contents/Resources/RSCodeNotices"
    install -m 644 docs/parity/rscode-reference/LICENSE.txt "$bundle/Contents/Resources/RSCodeNotices/LICENSE.txt"
    install -m 644 docs/parity/rscode-reference/NOTICE.txt "$bundle/Contents/Resources/RSCodeNotices/NOTICE.txt"
    install -m 644 docs/parity/rscode-reference/README.md "$bundle/Contents/Resources/RSCodeNotices/SOURCE-PROVENANCE.md"
fi

# Include provenance notices accompanying translated Code-OSS components and
# explicitly embedded upstream snippets/themes; never collect user config.
# This does not claim a complete notice inventory for linked native binaries.
for f in crates/*/LICENSE* crates/*/UPSTREAM-LICENSE* crates/*/NOTICE* crates/fe-snippets/upstream/SHA256SUMS crates/fe-theme/upstream/SHA256SUMS; do
    [ -f "$f" ] || continue
    dest="$bundle/Contents/Resources/PortNotices/$f"
    mkdir -p "$(dirname "$dest")"
    install -m 644 "$f" "$dest"
done

# Retain grammar provenance and corresponding upstream license declarations
# when the frozen revision embeds Code-OSS's language grammars.
if [ -d crates/fe-textmate/upstream ]; then
    find crates/fe-textmate/upstream -type f \( -iname '*license*' -o -iname '*notice*' -o -iname '*copying*' -o -name 'SHA256SUMS' -o -name 'cgmanifest.json' \) -print |
        while IFS= read -r f; do
            dest="$bundle/Contents/Resources/PortNotices/$f"
            mkdir -p "$(dirname "$dest")"
            install -m 644 "$f" "$dest"
        done
fi

cat >"$bundle/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>local.ferrouscode.workbench</string>
<key>CFBundleName</key><string>Fe Code</string>
<key>CFBundleDisplayName</key><string>Fe Code</string>
<key>CFBundleExecutable</key><string>fe-code</string>
<key>CFBundleIconFile</key><string>FeCode.icns</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>FeCodeSourceRevision</key><string>$rev</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF
/usr/bin/plutil -lint "$bundle/Contents/Info.plist" >&2
cmp "$binary" "$bundle/Contents/MacOS/fe-code"
{ echo "Local native workbench; unsigned private artifact, not a public release."; echo "Git: $fullrev; profile: $profile"; file "$bundle/Contents/MacOS/fe-code"; shasum -a 256 "$binary"|cut -d' ' -f1; } >"$stage/BUILD.txt"
printf 'grammar_backend=%s\n' "$grammar_backend" >> "$stage/BUILD.txt"
printf '%s\n' "$bundle"
