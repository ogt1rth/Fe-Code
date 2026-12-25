#!/usr/bin/env python3
"""Inventory Code-OSS's declared language surface. Static facts are not runtime parity."""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import sys
import tarfile

PIN = "37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d"
PINNED_ARCHIVE_SHA256 = "31f34f890671602e1523913fbe4c00800d4c8e7ff5c86532ef0ab2d1a9c8f355"
MANIFEST = re.compile(r"^extensions/[^/]+/package\.json$")
LEVELS = ("file_association", "language_configuration", "syntax_highlighting",
          "snippet_expansion", "language_service", "debug_target")
MAX_MANIFEST = 8 * 1024 * 1024
MAX_BLOB = 64 * 1024 * 1024
UP_BUILD = "build/lib/extensions.ts"
MODES = "src/vs/editor/common/languages/modesRegistry.ts"
EXCLUDED = {"copilot", "vscode-api-tests", "vscode-colorize-tests", "vscode-colorize-perf-tests",
            "vscode-test-resolver", "ms-vscode.node-debug", "ms-vscode.node-debug2"}
# Hand-reviewed, pinned source anchors. These attest program registration, never Fe support.
def provider(kind, ext, languages, refs):
    return {"kind": kind, "package": "extensions/" + ext + "/package.json",
            "languages": languages.split(), "source_anchors": [
                {"path": "extensions/" + ext + "/" + path, "git_blob": oid, "lines": lines}
                for path, oid, lines in refs]}

SERVICES = [
    provider("language-server client", "css-language-features", "css scss less", [
        ("client/src/cssClient.ts", "34337f028e8e5be78ba2f4389cb52f3ec980e63c", "39-51,100-103")]),
    provider("language-server client", "html-language-features", "html", [
        ("client/src/languageParticipants.ts","32b0bb5122dbdb262539dcc3b5a9561767b5f80c","32-53"),
        ("client/src/htmlClient.ts","cfb91c1fa42a14fb935e568db71dbfc0cab49f98","146-157,196-199")]),
    provider("language-server client", "json-language-features", "json jsonc snippets", [
        ("client/src/languageParticipants.ts","e0eb5262985f95c5873cf562f07c260924c76dcb","33-53"),
        ("client/src/jsonClient.ts","99a3e10b6e9fba886bafea916cadba7778bc1aec","294-296,402,468")]),
    provider("language-server client", "markdown-language-features", "markdown prompt instructions chatagent skill", [
        ("src/util/file.ts","df745296df46ac1470f14c3693733797c27df699","22-25"),
        ("src/client/client.ts","104efaceaf06f9b62a666afb692981fa0b48d5a0","68-75,94,181")]),
    provider("TypeScript service + extension-host providers", "typescript-language-features",
             "javascript javascriptreact typescript typescriptreact", [
        ("src/configuration/languageDescription.ts","a97530e5ac478a042462f097878e105af6f0215d","27-49"),
        ("src/languageProvider.ts","afafc9b27a23161a44117b660f609e327d52949a","48,64-98")]),
    provider("extension-host providers", "php-language-features", "php", [
        ("src/phpMain.ts","b35d523b350d65966a67cff70e327de4ad0cb25e","13-22")])
]



def fail(message):
    raise ValueError(message)


def jsonc(raw):
    """Only strip JSONC comments/trailing commas outside quoted strings."""
    text = raw.decode("utf-8-sig")
    token = r'"(?:\\.|[^"\\])*"|/\*.*?\*/|//[^\r\n]*'
    text = re.sub(token, lambda m: m[0] if m[0][0] == '"' else ' ', text, flags=re.S)
    text = re.sub(r'"(?:\\.|[^"\\])*"|,\s*(?=[}\]])',
                  lambda m: m[0] if m[0][0] == '"' else '', text)
    return json.loads(text)


def is_id(value):
    return isinstance(value, str) and 0 < len(value) <= 256 and not any(ord(c) < 32 for c in value)


def string_array(value):
    if value is None:
        return []
    if not isinstance(value, list) or not all(isinstance(v, str) for v in value):
        fail("expected an array of strings")
    return sorted(set(value))


class GitTree:
    def __init__(self, path, rev, match_pin=None):
        self.path = str(Path(path).resolve(strict=True))
        self.rev = self.run("rev-parse", "--verify", "--end-of-options", rev + "^{commit}").decode().strip()
        if match_pin and self.rev != match_pin:
            fail("reference revision does not match pinned commit")
        if self.run("rev-parse", "--show-object-format").strip() != b"sha1":
            fail("only Git SHA-1 trees supported; do not compare unlike object IDs")
        self.blobs = {}
        for row in self.run("ls-tree", "-rz", "--full-tree", self.rev).split(b"\0"):
            if not row:
                continue
            head, name = row.split(b"\t", 1)
            mode, typ, oid = head.split()
            if typ == b"blob" and mode in (b"100644", b"100755"):
                self.blobs[name.decode("utf8", "surrogateescape")] = oid.decode("ascii")
        self.provenance = {"commit": self.rev, "tree_source": "git-objects"}

    def run(self, *args):
        env = dict(os.environ, GIT_OPTIONAL_LOCKS="0", GIT_NO_REPLACE_OBJECTS="1",
                   GIT_TERMINAL_PROMPT="0", GIT_NO_LAZY_FETCH="1")
        return subprocess.check_output(["git", "-C", self.path, *args], env=env)

    def manifest(self, path):
        oid = self.blobs[path]
        if int(self.run("cat-file", "-s", oid)) > MAX_MANIFEST:
            fail(f"oversize manifest: {path}")
        return jsonc(self.run("cat-file", "blob", oid))


class ReferenceArchive:
    """Read official codeload archive without extracting or executing anything."""
    def __init__(self, path, pin, sha256):
        if not re.fullmatch(r"[0-9a-f]{64}", sha256):
            fail("supply the verified archive SHA-256")
        if pin == PIN and sha256 != PINNED_ARCHIVE_SHA256:
            fail("archive not independently verified for this commit; use the pinned Git checkout")
        with open(path, "rb") as file:
            if hashlib.file_digest(file, "sha256").hexdigest() != sha256:
                fail("archive digest mismatch")
        self.blobs, self.manifests = {}, {}
        self.provenance = {"commit": pin, "tree_source": "pinned-official-archive",
                           "archive_sha256": sha256}
        prefix = "vscode-" + pin + "/"
        with tarfile.open(path, mode="r|gz") as tar:
            for member in tar:
                if not member.isfile() or not member.name.startswith(prefix):
                    continue
                relative = member.name[len(prefix):]
                if not relative.startswith("extensions/") and relative not in ("product.json", UP_BUILD, MODES):
                    continue
                if relative in self.blobs or ".." in PurePosixPath(relative).parts:
                    fail("duplicate or unsafe upstream member")
                # Hash raw regular extension files for exact content matching.
                if member.size > MAX_BLOB:
                    fail("oversize extension blob: " + relative)
                stream = tar.extractfile(member)
                digest = hashlib.sha1(b"blob " + str(member.size).encode() + b"\0")
                manifest = MANIFEST.fullmatch(relative) is not None or relative == "product.json"
                if manifest and member.size > MAX_MANIFEST:
                    fail("oversize manifest")
                parts = bytearray()
                while data := stream.read(256 * 1024):
                    digest.update(data)
                    if manifest:
                        parts.extend(data)
                self.blobs[relative] = digest.hexdigest()
                if manifest:
                    self.manifests[relative] = jsonc(parts)
        if not any(MANIFEST.fullmatch(p) for p in self.manifests):
            fail("pinned archive has no top-level extension manifests")

    def manifest(self, path):
        return self.manifests[path]


def crosswalk(up, fe=None, attestations=None):
    reverse = {}
    if fe is not None:
        for path, oid in sorted(fe.blobs.items()):
            reverse.setdefault(oid, []).append(path)
    rows, unassigned, runtimes, packages, issues = {}, [], [], [], []

    pinned = up.provenance.get("commit") == PIN
    external, excluded = [], []
    if pinned:
        for pth, expected in [(UP_BUILD, "987968060a6476a9b27281ec11e082a9361c42dd"),
                              (MODES, "a61af971493bdc5a3bf82c5e07d250f98fa93a98"),
                              ("product.json","a7fbfc2a0b27666f5ceae784a74a57675ccb7a37")]:
            if up.blobs.get(pth) != expected:
                fail("packaging/core evidence drift: " + pth)
        for ext in up.manifest("product.json").get("builtInExtensions", []):
            external.append({k: ext.get(k) for k in ("name", "version", "sha256", "repo")})
    external_names = {e["name"] for e in external}

    def lang(key):
        if not is_id(key):
            fail(f"invalid language ID: {key!r}")
        if key not in rows:
            rows[key] = {"id": key, "definitions": [], "grammars": [],
                         "embedded_in_scopes": [], "snippets": [], "breakpoints": [],
                         "debugger_declarations": [], "activation_hints": [],
                         "core_registration": None, "upstream_reviewed_service_packages": [], "declared_service_participation": [],
                         "supplied_runtime_observations": {level: [] for level in LEVELS}}
        return rows[key]

    def asset(pkg, path):
        if (not isinstance(path, str) or not path or "\\" in path or "\x00" in path
                or PurePosixPath(path).is_absolute() or ".." in PurePosixPath(path).parts):
            fail(f"unsafe or missing contribution path in {pkg}: {path!r}")
        absolute = (PurePosixPath(pkg).parent / path).as_posix()
        oid = up.blobs.get(absolute)
        if not oid:
            issues.append({"type": "unresolved_static_asset", "package": pkg, "path": absolute})
        return {"path": absolute, "git_blob": oid,
                "byte_identical_fe_paths": None if fe is None else list(reverse.get(oid, []))}

    for path in sorted(p for p in up.blobs if MANIFEST.fullmatch(p)):
        pkg = up.manifest(path)
        dirname = path.split("/")[1]
        if pinned and (dirname in EXCLUDED or dirname in external_names):
            excluded.append(path)
            continue
        c = pkg.get("contributes", {})
        oid = up.blobs[path]
        packages.append({"path": path, "git_blob": oid,
                         "byte_identical_fe_paths": None if fe is None else list(reverse.get(oid, []))})
        for d in c.get("languages", []):
            entry = {"package": path, "configuration": asset(path, d["configuration"]) if d.get("configuration") else None,
                     "firstLine": d.get("firstLine"), **{k: string_array(d.get(k)) for k in
                     ("aliases", "extensions", "filenames", "filenamePatterns", "mimetypes")}}
            lang(d["id"])["definitions"].append(entry)
        for g in c.get("grammars", []):
            a = {"package": path, "scopeName": g["scopeName"], "asset": asset(path, g["path"]),
                 "injectTo": string_array(g.get("injectTo")), "embeddedLanguages": g.get("embeddedLanguages", {})}
            if g.get("language"):
                lang(g["language"])["grammars"].append(a)
            else:
                unassigned.append(a)
            for eid in sorted(set(a["embeddedLanguages"].values())):
                lang(eid)["embedded_in_scopes"].append({"package": path, "scopeName": a["scopeName"]})
        for s in c.get("snippets", []):
            if s.get("language"):
                lang(s["language"])["snippets"].append({"package": path, "asset": asset(path, s["path"])})
            else:
                issues.append({"type": "snippet_without_language", "package": path, "path": s.get("path")})
        for family in ("html", "json"):
            for entry in c.get(family + "LanguageParticipants", []):
                row = lang(entry["languageId"])
                service = f"extensions/{family}-language-features/package.json"
                row["declared_service_participation"].append({"package": path, "provider": service})
                if pinned and service not in row["upstream_reviewed_service_packages"]:
                    row["upstream_reviewed_service_packages"].append(service)
        for b in c.get("breakpoints", []):
            lang(b["language"])["breakpoints"].append(path)
        for dbg in c.get("debuggers", []):
            for key in string_array(dbg.get("languages")):
                lang(key)["debugger_declarations"].append({"package": path, "type": dbg.get("type")})
        for ev in string_array(pkg.get("activationEvents")):
            if ev.startswith("onLanguage:") and is_id(key := ev.partition(":")[2]):
                lang(key)["activation_hints"].append(path)
        if pkg.get("main") or pkg.get("browser"):
            runtimes.append({"package": path, "main": pkg.get("main"), "browser": pkg.get("browser"),
                             "debugger_types": sorted(d["type"] for d in c.get("debuggers", []) if "type" in d)})
    if pinned:
        lang("plaintext")["core_registration"] = {"path": MODES, "lines": "54-64", "git_blob": up.blobs[MODES],
                                                  "extensions": [".txt"]}
        for item in SERVICES:
            if any(up.blobs.get(ref["path"]) != ref["git_blob"] for ref in item["source_anchors"]):
                fail("language-service source anchor mismatch: " + item["package"])
            for language in item["languages"]:
                lang(language)["upstream_reviewed_service_packages"].append(item["package"])
    if not packages:
        fail("empty upstream built-in inventory")
    if attestations is not None:
        if fe is None or attestations.get("fe_commit") != fe.rev:
            fail("attestation requires the matching exact Fe commit")
        for record in attestations.get("observations", []):
            key, cap, result = (record.get(k) for k in ("language", "capability", "result"))
            if key not in rows or cap not in LEVELS or result not in ("pass", "fail", "unsupported"):
                fail("invalid observation, language or capability")
            p, blob = record.get("evidence_path"), record.get("evidence_git_blob")
            if (not isinstance(blob, str) or not re.fullmatch("[0-9a-f]{40}", blob)
                    or not isinstance(p, str) or fe.blobs.get(p) != blob or not record.get("test")):
                fail("observation must reference immutable evidence bytes and a named test")
            rows[key]["supplied_runtime_observations"][cap].append(record)
    languages = [rows[k] for k in sorted(rows)]
    count = lambda key: sum(bool(r[key]) for r in languages)
    return {"schema": 1, "reference": up.provenance, "fe_commit": getattr(fe, "rev", None),
            "summary": {"source_manifests_reviewed": len(packages) + len(excluded),
                        "desktop_local_manifests_in_scope": len(packages),
                        "reviewed_service_language_ids": count("upstream_reviewed_service_packages"), "declared_language_ids": count("definitions"),
                        "all_referenced_ids": len(rows), "direct_grammar_ids": count("grammars"),
                        "direct_grammars": sum(len(row["grammars"]) for row in languages),
                        "unassigned_or_injection_grammars": len(unassigned),
                        "language_configuration_ids": sum(any(d["configuration"] for d in r["definitions"]) for r in languages),
                        "unique_grammar_assets": len({g["asset"]["git_blob"] for g in unassigned +
                            [g for r in languages for g in r["grammars"]] if g["asset"]["git_blob"]}),
                        "snippet_ids": count("snippets"), "breakpoint_ids": count("breakpoints"),
                        "declared_debugger_language_ids": count("debugger_declarations"),
                        "runtime_packages": len(runtimes)},
            "languages": languages, "unassigned_or_injection_grammars": unassigned,
            "external_desktop_builtins": external, "excluded_desktop_local_manifests": excluded,
            "upstream_reviewed_services": SERVICES if pinned else [],
            "extension_entrypoints": runtimes, "extension_manifests": packages, "issues": issues}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    inp = p.add_mutually_exclusive_group(required=True)
    inp.add_argument("--reference-git")
    inp.add_argument("--reference-archive")
    p.add_argument("--archive-sha256")
    p.add_argument("--fe-git", help="optional committed Fe tree for exact blob/evidence matching")
    p.add_argument("--fe-rev", default="HEAD")
    p.add_argument("--attestations", help="optional trusted per-language observations")
    args = p.parse_args()
    up = (GitTree(args.reference_git, PIN, PIN) if args.reference_git else
          ReferenceArchive(args.reference_archive, PIN, args.archive_sha256 or ""))
    fe = GitTree(args.fe_git, args.fe_rev) if args.fe_git else None
    at = json.loads(Path(args.attestations).read_text()) if args.attestations else None
    json.dump(crosswalk(up, fe, at), sys.stdout, ensure_ascii=True, indent=2, sort_keys=True)
    sys.stdout.write("\n")


if __name__ == "__main__":
    try:
        main()
    except (KeyError, ValueError, OSError, subprocess.CalledProcessError, tarfile.TarError) as e:
        sys.exit("language crosswalk: " + str(e))
