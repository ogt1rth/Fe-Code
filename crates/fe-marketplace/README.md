# FE Code public extension registry and inert VSIX review

This crate implements explicit Open VSX discovery, exact version metadata,
package review and confirmed inert installation. The VS Code-specific UI
and activation/host compatibility are separate workbench features. It is
not Microsoft's Visual Studio Marketplace client and never contacts or
spoofs that service. Reference: [Open VSX Registry API](https://github.com/eclipse-openvsx/openvsx/wiki/Registry-API)
and [official API specification](https://open-vsx.org/v3/api-docs).

- Search the public `/api/-/search` universal-platform query endpoint in
  bounded 20-entry pages, only when the caller explicitly asks. Resolve
  `/api/{namespace}/{name}/universal/{version}` by chosen ID and exact
  version; mismatched ID/version/platform or malformed pagination fails.
- The initial selected artifact URL must be the exact Open VSX release
  file. HTTPS transport permits at most three redirects, only between the
  public `open-vsx.org` file endpoint and the matching official
  `openvsx.eclipsecontent.org` artifact path. Metadata requests are
  restricted to their original exact registry URLs. No account credentials,
  proxy environment, user curl config, shell, auto-follow or TLS bypass.
  On supported Unix hosts the fixed `/usr/bin/curl` binary serves as a
  bounded worker, with 40s timeout/8s connection timeout per exchange,
  capped headers/body, and cancellation kills only its own child.
- A downloaded VSIX is retained inert for explicit review. Registry
  SHA-256 metadata is fetched and checked if advertised; a locally
  computed SHA-256 is shown for every package. Verified namespace
  metadata is not a package signature or safety attestation. License
  metadata and manifest identity/version must agree; if available, the
  package's bounded license text is displayed. No code runs or files
  get installed merely by search, download, preview, or review.
- Local VSIX import reads one explicitly selected ordinary file with
  bounded bytes/identity and no followed leaf symlink. Both sources
  accept strict single-disk ZIP32 Stored/Deflate entries, with exact
  central/local filenames, sizes, CRC and descriptor checks; maximum
  64 MiB archive, 128 MiB total decompressed content, 32 MiB entry,
  4,096 entries. Reject traversal, invalid/reserved names, case/
  normalization duplicates, overlapping/gapped entries, symlinks/
  special modes, encryption, ZIP64 and alternate path metadata. Only
  files below exact `extension/` are installed; other validated VSIX
  container metadata is ignored.
- Confirmed install creates a private staging directory inside the
  dedicated FE Code application-data extension store (Mac:
  `~/Library/Application Support/Ferrous Code/extensions`; Linux:
  `~/.local/share/ferrous-code/extensions`). The store location and
  exact package destination `publisher.name-version` can be reviewed
  without creating them. Descriptor-relative no-follow directory/file
  operations use FE Code's own private modes rather than archive
  permissions and atomically publish with an exclusive rename. An
  existing version is not overwritten. An FE Code-owned unsigned
  receipt is published inside the same private directory, recording the
  exact reviewed ID/version/license, archive SHA-256, source kind, and
  whether a registry-published checksum matched at installation. The
  archive cannot own this reserved receipt path. Local source paths
  are not persisted. No scripts, extension host, workspace action, or
  automatic extension dependencies execute.
- Explicit managed inventory reopens only this dedicated FE Code
  storage, without creating missing directories, reading other extension
  profiles or contacting a registry. It bounds directory count and
  metadata bytes; uses descriptor-relative no-follow reads; requires
  exact folder/manifest identity and any receipt to agree; and reports
  rejected entries. Matching legacy folders without a receipt have
  unknown installation provenance. A local receipt is unsigned evidence
  of review at publication, not current content integrity, extension
  trust, or signature verification.
- Explicit reviewed removal is a reversible same-store move, not recursive
  deletion. A matching local receipt, current ID/version and bounded
  metadata fingerprints plus physical store/package identities bind
  the exact chosen directory. The review shows original and private
  retained backup paths; a separate confirmation acquires an exclusive
  descriptor lock and publishes the move only with a no-replace rename.
  The entire extension directory and extra user content remain intact
  in the retained backup. Inventory excludes this exact recovery
  namespace. No unknown legacy folder, external extension directory,
  active host, or other extension is implicitly removed. Restore is
  a separate future explicit operation.
- Limitations: no Windows install/transport gate, platform-specific
  packages, registry accounts, private feeds, extension signature
  verification, dependency resolution, backup restore/update automation, or
  automatic activation. Actual extension API compatibility remains
  separate and is never implied by successful installation.

Synthetic fixtures exercise exact URL identity and checksum validation,
malicious archives, cancellation, manifest mismatch, inert extraction,
existing destination/symlink denial, persistent receipt inventory, legacy
unknown provenance, malformed/mismatched metadata rejection, confirmed
retained-backup moves, and refusal of replaced package identities,
changed metadata, occupied backup paths or busy storage. The optional ignored live
metadata test deliberately downloads no extension and never installs.
