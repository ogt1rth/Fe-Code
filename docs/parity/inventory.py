#!/usr/bin/env python3
"""Print a reproducible Code - OSS surface inventory. Only reads pinned Git objects."""
import argparse
import json
import pathlib
import subprocess

PIN = "37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d"
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("checkout", type=pathlib.Path)
parser.add_argument("--revision", default=PIN)
args = parser.parse_args()

def git(*a):
    return subprocess.check_output(["git", "-C", str(args.checkout), *a], encoding="utf-8")

rev = git("rev-parse", "--verify", "--end-of-options", args.revision + "^{commit}").strip()

def at(path):
    return git("show", rev + ":" + path)

def names(path, *, dirs=False):
    opts = ["-d"] if dirs else []
    return git("ls-tree", *opts, "--name-only", rev + ":" + path).splitlines()

def sequence(obj):
    if isinstance(obj, list):
        return obj
    if isinstance(obj, dict):
        return [obj]
    raise ValueError("Unexpected manifest list/object shape")

extensions = []
for folder in names("extensions", dirs=True):
    if "package.json" not in names("extensions/" + folder):
        continue
    manifest = json.loads(at(f"extensions/{folder}/package.json"))
    c = manifest.get("contributes", {})
    commands = sorted({entry["command"] for entry in sequence(c.get("commands", []))})
    bindings = [{key: item[key] for key in ("command", "key", "mac", "linux", "win", "when") if key in item}
                for item in sequence(c.get("keybindings", []))]
    extensions.append(dict(folder=folder, manifest_name=manifest["name"], main=bool(manifest.get("main")),
                           browser=bool(manifest.get("browser")), points=sorted(c.keys()), commands=commands,
                           keybindings=bindings))
doc = dict(schema=1, revision=rev, version=json.loads(at("package.json"))["version"],
           workbench_directories=names("src/vs/workbench/contrib", dirs=True),
           built_in_manifests=extensions)
print(json.dumps(doc, indent=2, ensure_ascii=True))
