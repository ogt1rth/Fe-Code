# Dependency notice inventory (not distribution clearance)

At source revision `165d9a277b64b0eb850a019ef80073de32942536`, the offline Cargo graph for the native-static Intel Mac editor contains **190 third-party normal/build components**, including the local patched epaint. **165** had one or more dedicated license/copying/notice files located by the scanner. **25** did not; this means "inspect upstream and packaging," not "unlicensed." Some licenses appear in READMEs or in a repository-level file omitted from a crate tarball. Build dependencies are counted but not assumed to be shipped. Cargo declarations are not a legal opinion.

To reproduce, export that exact Git revision into a new directory. Use the scanner from this checkout and an offline registry containing the locked dependencies:

```sh
python3 tools/verify/dependency-notices.py --root /path/to/exact-source --target x86_64-apple-darwin --native-grammar --output /path/to/new-report.json
```

The JSON contains relative basenames, byte counts and SHA-256 fingerprints, not local paths or copied license text. Report SHA-256: `3412df0b1942d050e1bb8b3aa1b50ff58ea3e431504914fa4a3ad74dfb28c49d`. The active package set comes from Cargo's target-filtered normal/build tree; the metadata graph separately identifies whether a component is reachable via an ordinary/build/procedural-macro edge. This is conservative graph evidence, not proof of linker retention. It does not collect subproject notice files outside the crate package.

**Open release work:** review an exact proposed shipping artifact, every embedded grammar/theme/snippet/font/icon and native library (including Oniguruma/libgit2 and bundled native code), appropriate copyright/notice texts for actual distribution, first-party project license selection, and destination/platform policies. A private package with included port notices is not a signed, licensed-for-publication or cross-platform release.
