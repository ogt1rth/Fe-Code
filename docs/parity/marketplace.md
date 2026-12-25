# Extension registry and runtime compatibility gates

FE Code targets the pinned open-source Code-OSS workbench. Microsoft's
[VS Code FAQ](https://code.visualstudio.com/Docs/supporting/faq) states that
alternative products, including Code-OSS forks, may not access the proprietary
Visual Studio Marketplace. Do not copy Microsoft product gallery configuration,
spoof its client, scrape it, or claim entitlement to Microsoft-only services.

The supported registry target is [Eclipse Open VSX](https://www.open-vsx.org/about),
which provides a vendor-neutral catalog for compatible extension clients. Use its
[public Registry API](https://github.com/eclipse-openvsx/openvsx/wiki/Registry-API)
and [public API schema](https://open-vsx.org/swagger-ui/index.html) rather than
internal user/admin APIs. Actual package licenses, versions and supported
platforms still vary. No catalog access implies general VS Code runtime parity.

Deliver separately gated features:

1. Real registry search/results/details. Deliberately opening Extensions
   opens the public Open VSX catalog, with bounded search-as-you-type and
   cached results. Use public HTTPS query requests, no telemetry, account
   secrets, workspace path/content or default Explorer startup network.
   Handle cancellation, pagination, timeouts, invalid responses and explicit
   errors. Label Open VSX as the source.
2. Reviewed local VSIX and selected-registry-version installation. Confirm
   exact namespace/name/version/platform/license and archive identity; bound
   download, archive entries, total expanded bytes and compression. Reject
   traversal, links, special entries, duplicate names and manifest identity
   mismatches. Install into a controlled FE Code-owned extension directory,
   never modify other editor's installed extensions. Inert installation is
   separate from explicit activation; no automatic executable activation.
3. Actual extension runtime and API parity. Use the reviewed local CommonJS
   host capability with bounded protocol, declared command registration,
   versioned state and revocation. Current synthetic fixture proves only the
   supported activation/command/disposal subset; publish unsupported API
   areas. Broaden real APIs with representative, license-cleared fixtures
   rather than treating catalog entries or command IDs as working extensions.
4. Installed inventory, enable/disable, uninstall/update review, dependency
   handling and host isolation/recovery. Validate license/compatibility and
   exact package identity on every explicit install; do not silently replace
   or activate code. Test synthetic VSIXs and local/mock registry first, with
   bounded public metadata smoke only where useful. Do not download or run
   an actual user's extension as a substitute for a disposable test.

## Implemented and verified slices

Initial native UI checkpoint `14f30ad`, managed inventory/compact header and
literal attribution checkpoint `91ff958`, plus the automatic catalog follow-on:

- The Extensions sidebar has actual Open VSX search/browse and exact
  **universal** release details, 20-result pages, and a cancellable background
  worker. The first deliberate Extensions view open automatically browses
  Open VSX; no manual Browse or enable action is required. Typed nonempty
  queries coalesce at the pinned 500ms debounce, clearing the field returns
  cached default results immediately, and Enter/search icon is optional.
  Superseded in-flight lookups are canceled and stale replies discarded.
  An eight-page session LRU serves cache/reopen; hidden frames do not start
  new deferred requests, and default Explorer startup sends nothing.
  Images and external README content are not fetched. The initial supported
  HTTPS transport invokes the fixed system
  curl adapter on macOS/Linux, with user configuration/credentials disabled,
  host/redirect and output bounds. It is not Microsoft Marketplace.
- **Review VSIX download** and **Install from VSIX…** capture the checked
  archive as inert data before asking for explicit installation. Review
  displays exact ID/version/license, optional bounded packaged license text,
  source, archive SHA-256, file/byte counts and final destination. A registry
  checksum match is identified separately and is not a signature or trust
  guarantee. The initial ZIP32 reader supports ordinary Stored/Deflate
  entries only: 64 MiB archive, 128 MiB expanded, 32 MiB per entry, 4,096
  entries, with local/central consistency, CRC and portable path checks.
  ZIP64, encrypted and special entries are rejected. Permissions are chosen
  by FE Code, not inherited from the archive.
- Confirmed installation creates a new version directory in Ferrous Code's
  dedicated local extension store and does not overwrite an existing exact
  version, install dependencies, load assets, or activate extension code.
  A persistent managed-store inventory is available on explicit Refresh
  Installed and lists only FE Code's dedicated directory. An unsigned local
  install-time receipt records source category, archive SHA-256 and whether
  a registry checksum matched at installation, not signature, current file
  integrity or trust. A matching legacy managed folder without a receipt is
  labeled provenance unknown; invalid entries are rejected. Users may
  explicitly inspect the current matching manifest identity/version, with a
  replacement identity refused. No other editor's extension profile is
  scanned. The reversible removal backend exists; its native review/confirm
  UI, restore, enable/disable and reviewed update workflow remain outstanding.
- The actual reviewed local CommonJS host exposes its **currently registered**
  supported commands through the native Command Palette. Native actions
  remain separate, with generation/registration guards and suppression of a
  stale acceptance frame. Local Node review and affirmative activation are
  still mandatory. The initial API subset is small and does not guarantee
  that arbitrary Open VSX packages will activate.

Evidence: the latest compact native Extensions gate
(`target/verification-reports/marketplace-auto-5nq1ln`) passed 14 tests
plus one separately opt-in real Node fixture. Native tests establish first
view automatic browse, actual typed search at the 500ms boundary without
Enter, no duplicate cached reopen/clear, canceled in-flight/stale reply,
hidden deferred request suppression, source 41px header/62px row geometry,
offline populated renderer capture, and actual synthetic VSIX review/install
into temporary dedicated storage followed by persistent relaunch inventory,
legacy unknown provenance and replacement identity rejection. The earlier
exact native theme gate validated explicit/custom/high-contrast prominent
extension tokens and 18px action geometry. The real Node fixture used independently
authored CommonJS, dispatched its actual registered command by keyboard
and by clicking the rendered native palette row, observed both results,
then stopped/deactivated/disposed and verified a stale acceptance did not
run a native action. The backend additionally passed synthetic/mocked
registry/archive tests and an opt-in real public Open VSX nonempty default blank-query browse,
text query and exact-release lookup; no real registry package was downloaded,
installed or executed for verification.

No proprietary marketplace access, paid commercial registry service, public
publishing or broad extension compatibility is implied by this plan.
