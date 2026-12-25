#!/usr/bin/env python3
"""Actual pinned Code-OSS piece tree vs frozen release Rust Document.
Only a bounded synthetic engine comparison. No apps, profiles, network, or GUI.
Run by an operator on an idle supported test host; no competitor app claim.
"""
import argparse
import hashlib
import json
import os
import pathlib
import platform
import statistics
import subprocess
import tarfile
import tomllib
import io
import shutil
import re
from datetime import datetime, timezone

HERE = pathlib.Path(__file__).resolve().parent
FE_REV = "e4f6359fc93ca9d387ef1ad13d014a2980476937"
SOURCE_REV = "37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d"
FIELDS = ("build_us", "line_us", "range_us", "edit_inverse_us")
ENV = dict(os.environ, CARGO_BUILD_JOBS="1")
def quiet(argv, cwd=None):
    return subprocess.check_output(argv, cwd=cwd, env=ENV, text=True).strip()
def git(repo, *args):
    return subprocess.check_output(["git", "-C", str(repo), *args])
def hashbytes(b): return hashlib.sha256(b).hexdigest()
def fixture(path, rows):
    parts = []
    for i in range(rows):
        parts.append(f"ROW_{i:06d}_ λ🦀e\u0301 tail")
        if i == rows // 4:
            parts.append(" λ🦀" * 8192)
        if i + 1 < rows:
            parts.append(("\n","\r\n","\r")[i % 3])
    data = "".join(parts).encode("utf-8")
    assert len(data) <= 3 * 1024 * 1024
    path.write_bytes(data)
    path.chmod(0o400)
    return {"rows": rows, "bytes": len(data), "sha256": hashbytes(data)}
def prepare_fe(repo, work, revision, range_api):
    archive = git(repo, "archive", "--format=tar", revision, "crates/fe-buffer")
    with tarfile.open(fileobj=io.BytesIO(archive)) as t:
        for m in t:
            p=pathlib.PurePosixPath(m.name)
            assert not p.is_absolute() and ".." not in p.parts and (m.isfile() or m.isdir())
        t.extractall(work, filter="data")
    crate = work / "crates/fe-buffer"
    # Build the actual frozen crate as an explicit standalone Cargo example;
    # release settings are the parent workspace's same LTO/strip settings.
    manifest = crate / "Cargo.toml"
    manifest.write_text(manifest.read_text()+'\n[workspace]\n\n[profile.release]\nlto = "thin"\nstrip = "debuginfo"\n')
    examples = crate / "examples"
    examples.mkdir()
    driver=(HERE/"fe-buffer.rs").read_text()
    if range_api == "combined":
        # Same UTF-16 endpoints and exact output checks, selected actual
        # production API only. Refuse an older revision lacking it.
        if "pub fn position_range_to_bytes(" not in (crate/"src/lib.rs").read_text():
            raise SystemExit("Selected frozen source does not contain position_range_to_bytes")
        begin=driver.index("                let a = b\n",driver.index("let (range_us, segments)"))
        end=driver.index("                b.text_in_bytes(a..z).unwrap()",begin)+len("                b.text_in_bytes(a..z).unwrap()")
        driver=driver[:begin]+"""                let span=b.position_range_to_bytes(
                    Position {line:long,utf16_column:start},
                    Position {line:long,utf16_column:end}
                ).unwrap();
                b.text_in_bytes(span).unwrap()"""+driver[end:]
    (examples/"peer-buffer.rs").write_text(driver)
    # Minimal lock retains exact frozen fe-buffer/ropey dependency closure.
    full = git(repo, "show", f"{revision}:Cargo.lock").decode()
    # Derive the exact transitive lock closure rather than hard-coding the
    # original four packages; newer Document revisions use Unicode segmentation
    # and memchr. Reject ambiguous version selectors, never regenerate a lock.
    records=[]
    for block in full.split("[[package]]")[1:]:
        parsed=tomllib.loads("[[package]]"+block)["package"][0]
        records.append((parsed,"[[package]]"+block.rstrip()+"\n"))
    def resolve(dep):
        fields=dep.split(" ",2)
        hits=[i for i,(pkg,_) in enumerate(records) if pkg["name"]==fields[0]
              and (len(fields)<2 or pkg["version"]==fields[1])
              and (len(fields)<3 or pkg.get("source")==fields[2].strip("()"))]
        if len(hits)!=1: raise ValueError(f"Ambiguous or missing locked dependency: {dep}")
        return hits[0]
    todo=[resolve("fe-buffer")]; selected=set()
    while todo:
        index=todo.pop()
        if index in selected: continue
        selected.add(index)
        todo.extend(resolve(dep) for dep in records[index][0].get("dependencies",[]))
    blocks=[block for i,(_,block) in enumerate(records) if i in selected]
    (crate/"Cargo.lock").write_text('version = 4\n\n'+'\n'.join(blocks))
    return crate, hashbytes(archive)
def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--reference",type=pathlib.Path,required=True)
    ap.add_argument("--typescript",type=pathlib.Path,required=True,help="Exact trusted local TypeScript CLI library (typescript.js), not arbitrary extension code")
    ap.add_argument("--output",type=pathlib.Path,required=True,help="New private scratch directory")
    ap.add_argument("--pairs",type=int,choices=range(1,6),default=3)
    ap.add_argument("--small-only",action="store_true")
    ap.add_argument("--fe-revision",default=FE_REV,help="Explicit full verified Fe commit SHA (original baseline by default)")
    ap.add_argument("--range-api",choices=["separate","combined"],default="separate",help="Separate original checked endpoints, or actual production position_range_to_bytes on a newer verified commit")
    ap.add_argument("--host-activity",default="Host idle not independently established",help="Record any known concurrent workload")
    args=ap.parse_args()
    if not re.fullmatch(r"[0-9a-f]{40}",args.fe_revision):ap.error("full verified Git SHA required")
    args.output=args.output.resolve()
    args.output.mkdir(mode=0o700,parents=False,exist_ok=False)
    fe_repo=HERE.parents[2]
    assert git(fe_repo,"rev-parse",f"{args.fe_revision}^{{commit}}").decode().strip()==args.fe_revision
    assert git(args.reference,"rev-parse",f"{SOURCE_REV}^{{commit}}").decode().strip()==SOURCE_REV
    compiled=args.output/"compiled-code-oss"
    trans=json.loads(quiet(["nice","-n","10","node",str(HERE/"compile-piece-tree.mjs"),str(args.reference.resolve()),str(args.typescript.resolve()),str(compiled)]))
    crate,snapshot_hash=prepare_fe(fe_repo,args.output,args.fe_revision,args.range_api)
    target=args.output/"rust-target"
    ENV["CARGO_TARGET_DIR"]=str(target)
    # Restrict to one known benchmark example, no invocation of guessed GUI binary.
    rust_base=["nice","-n","10","cargo","run","--quiet","--offline","--release","--locked","-j1","--manifest-path",str(crate/"Cargo.toml"),"--example","peer-buffer","--"]
    js_base=["nice","-n","10","node",str(HERE/"piece-tree.mjs"),str(compiled)]
    report={"protocol":"fe-codeoss-piece-tree-peer-v1","fe_revision":args.fe_revision,"code_oss_revision":SOURCE_REV,"fe_range_api":args.range_api,"host_activity":args.host_activity,
            "fe_source_tar_sha256":snapshot_hash,"host":{"os":platform.platform(),"arch":platform.machine(),"node":quiet(["node","--version"]),"rustc":quiet(["rustc","--version"])},
            "comparison_scope":"Actual text-buffer APIs, release Rust vs Node/V8, 2 warmups per new process; no editor GUI/services or full VS Code undo manager. Source text resident before timer. Operation-set equivalent, implementation/history semantics differ. Concurrent host activity not automatically excluded.",
            "closure":trans,"fixtures":[],"trials":[]}
    if platform.system()=="Darwin":
        report["host"]["cpu"]=quiet(["sysctl","-n","machdep.cpu.brand_string"])
        report["host"]["ram_bytes"]=int(quiet(["sysctl","-n","hw.memsize"]))
    for rows in ([4000] if args.small_only else [4000,40000]):
        file=args.output/f"fixture-{rows}.txt"
        spec=fixture(file,rows)
        report["fixtures"].append(spec)
        for pair in range(1,args.pairs+1):
            order=[("fe-document-rope",rust_base),("code-oss-piece-tree-buffer",js_base)]
            if pair%2==0:order.reverse()
            for label,base in order:
                result=json.loads(quiet(base+[str(file),str(rows)]))
                assert result["impl"]==label and result["rows"]==rows and result["source_bytes"]==spec["bytes"]
                assert result["line_reads"]==1024 and result["range_reads"]==256 and result["edit_inverse_pairs"]==512 and result["warmups"]==2
                assert all(result[f]>=0 for f in FIELDS)
                if label.startswith("code-oss"):assert result["source_sha256"]==spec["sha256"]
                assert hashbytes(file.read_bytes())==spec["sha256"]
                result.update(pair=pair,fixture_sha256=spec["sha256"])
                report["trials"].append(result)
    report["medians"]={}
    for spec in report["fixtures"]:
        rows=spec["rows"]
        report["medians"][str(rows)]={}
        for label in ["fe-document-rope","code-oss-piece-tree-buffer"]:
            vals=[t for t in report["trials"] if t["rows"]==rows and t["impl"]==label]
            report["medians"][str(rows)][label]={f:statistics.median(t[f] for t in vals) for f in FIELDS}
    report["checked_at_utc"]=datetime.now(timezone.utc).isoformat()
    # Preserve generated exact source and actual compiled artifact provenance.
    report["provenance"]={
        "fe_release_example_sha256":hashbytes((target/"release/examples/peer-buffer").read_bytes()),
        "minimal_lock_sha256":hashbytes((crate/"Cargo.lock").read_bytes()),
        "typescript_library_sha256":hashbytes(args.typescript.read_bytes()),
        "closure_manifest_sha256":hashbytes((compiled/"closure.json").read_bytes()),
        "generated_fe_driver_sha256":hashbytes((crate/"examples/peer-buffer.rs").read_bytes()),
        "base_fe_driver_sha256":hashbytes((HERE/"fe-buffer.rs").read_bytes()),
        "compile_script_sha256":hashbytes((HERE/"compile-piece-tree.mjs").read_bytes()),
        "code_oss_driver_sha256":hashbytes((HERE/"piece-tree.mjs").read_bytes()),
        "runner_sha256":hashbytes((HERE/"compare.py").read_bytes()),
    }
    report["closure"]["blob_sha256"]=json.loads((compiled/"closure.json").read_text())["blob_sha256"]
    path=args.output/"report.json"
    path.write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps({"result":str(path),"fixtures":report["fixtures"],"medians_us":report["medians"]},indent=2))
if __name__=="__main__":main()
