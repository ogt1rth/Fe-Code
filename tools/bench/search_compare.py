#!/usr/bin/env python3
"""Frozen FE production workspace search vs actual installed VS Code bundled rg.
Prepare in a new private directory, then measure only during a coordinated quiet
window. No GUI, real user files/profile, network, package downloads or fake peer.
"""
import argparse
import hashlib
import io
import json
import os
import pathlib
import platform
import plistlib
import statistics
import subprocess
import shutil
import tarfile
import tomllib
from datetime import datetime, timezone

HERE=pathlib.Path(__file__).resolve().parent
REPO=HERE.parents[1]
PINNED="37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d"
QUERIES=("FE_BENCH_RARE_TOKEN","FE_BENCH_DENSE_TOKEN","FE_BENCH_ABSENT_TOKEN")
VSCODE=pathlib.Path("/Applications/Visual Studio Code.app")

def sha(data): return hashlib.sha256(data).hexdigest()
def run(argv,**kw): return subprocess.check_output([str(x) for x in argv],**kw)
def git(repo,*args): return run(["git","-C",repo,*args])
def digest(path): return sha(path.read_bytes())

def exact_lock(revision):
    text=git(REPO,"show",f"{revision}:Cargo.lock").decode()
    records=[]
    for block in text.split("[[package]]")[1:]:
        item=tomllib.loads("[[package]]"+block)["package"][0]
        records.append((item,"[[package]]"+block.rstrip()+"\n"))
    def resolve(dep):
        fields=dep.split(" ",2)
        found=[i for i,(pkg,_) in enumerate(records) if pkg["name"]==fields[0]
               and (len(fields)<2 or pkg["version"]==fields[1])
               and (len(fields)<3 or pkg.get("source")==fields[2].strip("()"))]
        if len(found)!=1: raise ValueError(f"ambiguous locked package {dep}")
        return found[0]
    harness=["fe-workspace","serde_json","sha2","rustix 1.1.7"]
    todo=[resolve(d) for d in harness]; selected=set()
    while todo:
        i=todo.pop()
        if i in selected: continue
        selected.add(i)
        todo.extend(resolve(d) for d in records[i][0].get("dependencies",[]))
    locals_=sorted(pkg["name"] for i,(pkg,_) in enumerate(records) if i in selected and "source" not in pkg)
    assert locals_==["fe-buffer","fe-find","fe-quickopen","fe-workspace"],locals_
    versions={records[resolve(d)][0]["name"]:records[resolve(d)][0]["version"] for d in harness}
    # The benchmark-only driver has its own lock record, all dependency
    # versions/checksums and actual frozen crate manifests remain exact.
    block='[[package]]\nname = "fe-search-peer-bench"\nversion = "0.1.0"\ndependencies = [\n "fe-workspace",\n "rustix",\n "serde_json",\n "sha2",\n]\n'
    blocks=[block]+[b for i,(_,b) in enumerate(records) if i in selected]
    return locals_,versions,"version = 4\n\n"+"\n".join(blocks)

def verify_lock_shape(expected_text,actual_path):
    # A smaller workspace can prune optional features and normalize a
    # version-disambiguated dependency name. It may never change a frozen
    # package version, registry checksum/source, or introduce a dependency
    # edge absent from the supplied closure (except the explicit driver).
    expected=tomllib.loads(expected_text)["package"]
    actual=tomllib.loads(actual_path.read_text())["package"]
    def identity(p):
        return(p["name"],p["version"],p.get("source"),p.get("checksum"))
    def resolve(records,dep):
        fields=dep.split(" ",2)
        candidates=[p for p in records if p["name"]==fields[0]
                    and (len(fields)<2 or p["version"]==fields[1])
                    and (len(fields)<3 or p.get("source")==fields[2].strip("()"))]
        if len(candidates)!=1:raise ValueError(f"ambiguous dependency reference {dep}")
        return identity(candidates[0])
    before={identity(p):p for p in expected}
    for item in actual:
        key=identity(item)
        if key not in before:raise ValueError(f"Cargo changed frozen package identity: {key}")
        old={resolve(expected,d) for d in before[key].get("dependencies",[])}
        new={resolve(actual,d) for d in item.get("dependencies",[])}
        if not new.issubset(old):raise ValueError(f"Cargo changed frozen dependency edge: {key}: {new-old}")
    required={"fe-search-peer-bench","fe-workspace","fe-buffer","fe-find","fe-quickopen","serde_json","sha2","rustix"}
    if not required.issubset({p["name"] for p in actual}):raise ValueError("frozen dependency closure incomplete")
    return len(actual)

def fixture(base,label,groups,files,rows):
    root=base/label;root.mkdir(mode=0o700)
    expected={q:[] for q in QUERIES}
    ordered=[]
    def write(rel,data,eligible):
        p=root/rel;p.parent.mkdir(mode=0o700,parents=True,exist_ok=True);p.write_bytes(data);p.chmod(0o400)
        ordered.append((rel,len(data),sha(data),eligible))
        if eligible:
            for line_no,line in enumerate(data.decode("ascii").splitlines(),1):
                for q in QUERIES:
                    start=0
                    while (at:=line.find(q,start))>=0:
                        assert at<=64 and len(line)<=180
                        expected[q].append([rel,line_no,at+1,len(q),line])
                        start=at+len(q)
    write(".gitignore",b"drop/\n*.skip\n",True)
    write("group-000/.gitignore",b"ignore-me.txt\n",True)
    ignored=(" ".join(QUERIES[:2])+"\n").encode()*80
    write("drop/ignored.txt",ignored,False)
    write("file.skip",ignored,False)
    write("group-000/ignore-me.txt",ignored,False)
    write(".hidden.txt",("hidden "+QUERIES[0]+"\n").encode(),True)
    for group in range(groups):
        for file in range(files):
            idx=group*files+file
            lines=[]
            for row in range(rows):
                prefix=f"file {idx:04d} row {row:04d} "
                marker="plain"
                if row==7 and idx%7==0:
                    marker=QUERIES[0]+(" "+QUERIES[0] if idx%19==0 else "")
                if row==13:
                    marker=QUERIES[1]+(" "+QUERIES[1] if idx%5==0 else "")
                line=(prefix+marker+" ").ljust(95,chr(97+(idx+row)%26))
                assert len(line)==95
                lines.append(line+"\n")
            write(f"group-{group:03d}/file-{file:03d}.txt","".join(lines).encode(),True)
    for q,items in expected.items():
        items.sort()
        assert len(items)<2048,(q,len(items))
    expected_path=base/(label+"-expected.json")
    expected_path.write_text(json.dumps(expected,separators=(",",":")))
    expected_path.chmod(0o400)
    ordered.sort()
    logical=sum(size for _,size,_,eligible in ordered if eligible)
    assert logical<64*1024*1024
    return {"label":label,"root":str(root),"expected_path":str(expected_path),"files":len(ordered),
            "candidate_files":sum(1 for *_,eligible in ordered if eligible),
            "candidate_bytes":logical,"all_bytes":sum(row[1] for row in ordered),
            "manifest_sha256":sha(json.dumps(ordered,separators=(",",":")).encode()),
            "expected":{q:{"matches":len(items),"match_sha256":sha(json.dumps(items,separators=(",",":")).encode())}
                        for q,items in expected.items()}}

def locate_rg():
    arch={"x86_64":"darwin-x64","arm64":"darwin-arm64"}.get(platform.machine())
    if platform.system()!="Darwin" or arch is None: raise ValueError("This installed VS Code comparator requires macOS x86_64 or arm64")
    rg=VSCODE/"Contents/Resources/app/node_modules.asar.unpacked/@vscode/ripgrep-universal/bin"/arch/"rg"
    if not rg.is_file() or not os.access(rg,os.X_OK): raise FileNotFoundError(rg)
    return rg

def prepare(args):
    output=args.output.resolve();output.mkdir(mode=0o700,parents=False,exist_ok=False)
    rev=git(REPO,"rev-parse",f"{args.fe_revision}^{{commit}}").decode().strip()
    if rev!=args.fe_revision: raise ValueError("full exact frozen commit required")
    reference=args.reference.resolve()
    if git(reference,"rev-parse",f"{PINNED}^{{commit}}").decode().strip()!=PINNED: raise ValueError("pinned Code OSS missing")
    rg=locate_rg()
    workspace=output/"frozen";workspace.mkdir(mode=0o700)
    names,versions,lock=exact_lock(rev)
    archive=git(REPO,"archive","--format=tar",rev,*[f"crates/{n}" for n in names])
    with tarfile.open(fileobj=io.BytesIO(archive)) as t:
        for m in t:
            p=pathlib.PurePosixPath(m.name)
            assert not p.is_absolute() and ".." not in p.parts and (m.isfile() or m.isdir())
        t.extractall(workspace,filter="data")
    members=[f"crates/{n}" for n in names]+["driver"]
    (workspace/"Cargo.toml").write_text('[workspace]\nresolver="2"\nmembers='+json.dumps(members)+'\n\n[profile.release]\nlto="thin"\nstrip="debuginfo"\n')
    (workspace/"Cargo.lock").write_text(lock)
    driver=workspace/"driver";(driver/"src").mkdir(parents=True)
    (driver/"Cargo.toml").write_text(f'''[package]
name="fe-search-peer-bench"
version="0.1.0"
edition="2021"
publish=false
[dependencies]
fe-workspace={{path="../crates/fe-workspace"}}
serde_json={{version="={versions["serde_json"]}",features=["preserve_order"]}}
sha2="={versions["sha2"]}"
rustix={{version="={versions["rustix"]}",features=["process"]}}
''')
    driver_source=(HERE/"search_peer.rs").read_bytes()
    (driver/"src/main.rs").write_bytes(driver_source)
    target=output/"rust-target"
    reused=None
    if args.reuse:
        prior=args.reuse.resolve()
        reused=json.loads((prior/"prepared.json").read_text())
        assert reused["protocol"]=="fe-workspace-bundled-ripgrep-peer-v1"
        previous_driver=pathlib.Path(reused["driver_binary"])
        assert previous_driver==prior/"rust-target/release/fe-search-peer-bench"
        assert digest(previous_driver)==reused["driver_binary_sha256"]
        assert reused["driver_sha256"]==sha(driver_source),"same benchmark driver required for comparison"
        assert reused["rg_sha256"]==digest(rg),"same bundled competitor required"
        for prior_fixture in reused["fixtures"]:verify_fixture(prior_fixture)
        # Copy only our private generated build cache; the old binary and
        # frozen closure remain intact. Different source checkout/manifest
        # still causes a real Cargo rebuild under the verified current lock.
        shutil.copytree(prior/"rust-target",target)
    env=dict(os.environ,CARGO_TARGET_DIR=str(target),CARGO_INCREMENTAL="0",CARGO_BUILD_JOBS="1",
             CARGO_PROFILE_RELEASE_OPT_LEVEL="3",CARGO_PROFILE_RELEASE_LTO="thin",CARGO_PROFILE_RELEASE_STRIP="debuginfo",CARGO_PROFILE_RELEASE_DEBUG="0")
    for k in ("RUSTFLAGS","CARGO_ENCODED_RUSTFLAGS","CARGO_BUILD_TARGET"):env.pop(k,None)
    # Let Cargo normalize optional-feature/selector shape only within this
    # private extracted workspace, fully offline; verify every retained
    # package and edge against the exact committed lock before compilation.
    triple={"x86_64":"x86_64-apple-darwin","arm64":"aarch64-apple-darwin"}[platform.machine()]
    with (output/"cargo-metadata.json").open("w") as metadata:
        subprocess.run(["cargo","metadata","--offline","--format-version","1","--filter-platform",triple,"--manifest-path",str(workspace/"Cargo.toml")],env=env,stdout=metadata,check=True)
    resolved_packages=verify_lock_shape(lock,workspace/"Cargo.lock")
    subprocess.run(["nice","-n","10","cargo","build","--release","--offline","--locked","-j1","-p","fe-search-peer-bench","--manifest-path",str(workspace/"Cargo.toml")],env=env,check=True)
    executable=target/"release/fe-search-peer-bench"
    home=output/"empty-home";home.mkdir(mode=0o700)
    if reused:
        # Exactly the same physical read-only files and independent expected
        # vectors, not just regenerated similar text.
        fixtures=reused["fixtures"]
    else:
        data=output/"fixtures";data.mkdir(mode=0o700)
        fixtures=[fixture(data,"small",8,16,96),fixture(data,"large",32,32,512)]
    spec={"protocol":"fe-workspace-bundled-ripgrep-peer-v1","fe_revision":rev,"fe_archive_sha256":sha(archive),
          "fe_frozen_packages":names,"frozen_lock_sha256":digest(workspace/"Cargo.lock"),"resolved_packages":resolved_packages,
          "fe_search_execution":("lazy bounded directory-local parallel exact-literal batches, maximum four workers, chooses available logical CPUs minus one"
              if (workspace/"crates/fe-workspace/src/parallel_search.rs").exists() else "single production scan worker"),
          "initial_exact_lock_closure_sha256":sha(lock.encode()),"driver_sha256":sha(driver_source),
          "driver_binary":str(executable),"driver_binary_sha256":digest(executable),
          "reference_revision":PINNED,"reference_args_source_sha256":sha(git(reference,"show",f"{PINNED}:src/vs/workbench/services/search/node/ripgrepTextSearchEngine.ts")),
          "installed_vscode_version":plistlib.loads((VSCODE/"Contents/Info.plist").read_bytes())["CFBundleShortVersionString"],
          "rg_path":str(rg),"rg_sha256":digest(rg),"rg_version":run([rg,"--version"],env={"HOME":str(home),"LANG":"C"},text=True),
          "host":{"arch":platform.machine(),"os":platform.platform(),"cpu":run(["sysctl","-n","machdep.cpu.brand_string"],text=True).strip(),
                  "ram_bytes":int(run(["sysctl","-n","hw.memsize"],text=True)),"rustc":run(["rustc","-Vv"],text=True)},
          "empty_home":str(home),"fixtures":fixtures,"reused_preparation":str(args.reuse.resolve()) if reused else None,
          "prepared_utc":datetime.now(timezone.utc).isoformat()}
    (output/"prepared.json").write_text(json.dumps(spec,indent=2)+"\n")
    print(json.dumps({"prepared":str(output),"revision":rev,"fixtures":[(f["label"],f["candidate_bytes"],f["expected"]) for f in fixtures]},indent=2))
def verify_fixture(spec):
    root=pathlib.Path(spec["root"]);ordered=[]
    for file in sorted(root.rglob("*")):
        if not file.is_file(): continue
        assert not file.is_symlink()
        rel=file.relative_to(root).as_posix()
        eligible=not(rel.startswith("drop/") or rel.endswith(".skip") or rel=="group-000/ignore-me.txt")
        data=file.read_bytes()
        ordered.append((rel,len(data),sha(data),eligible))
    assert sha(json.dumps(ordered,separators=(",",":")).encode())==spec["manifest_sha256"]
    expected=json.loads(pathlib.Path(spec["expected_path"]).read_text())
    for q,hits in expected.items():
        assert spec["expected"][q]=={"matches":len(hits),"match_sha256":sha(json.dumps(hits,separators=(",",":")).encode())}

def summarize(raw,fixture):
    result=[]
    for q in QUERIES:
        for implementation in ("fe-production-search","vscode-bundled-ripgrep"):
            ts=[r["elapsed_ns"] for r in raw["trials"] if r["query"]==q and r["implementation"]==implementation and not r["warmup"]]
            assert ts
            median=statistics.median(ts)
            result.append({"query":q,"implementation":implementation,"median_ms":median/1e6,"min_ms":min(ts)/1e6,"max_ms":max(ts)/1e6,
                           "logical_candidate_mib_per_s":fixture["candidate_bytes"]/1048576/(median/1e9),"n":len(ts)})
    cancellation=[]
    for delay in (2_000_000,10_000_000):
        for impl in ("fe-production-search","vscode-bundled-ripgrep"):
            ts=[t for t in raw["cancellations"] if t["requested_delay_ns"]==delay and t["implementation"]==impl]
            if not ts:continue
            cancelled=[t for t in ts if t["cancel_lag_ns"] is not None]
            before_start=[t for t in cancelled if "worker_started_ns" in t and t["worker_started_ns"]>=t["signal_after_ns"]]
            lags=[t["cancel_lag_ns"] for t in cancelled if t not in before_start]
            cancellation.append({"delay_ms":delay/1e6,"implementation":impl,"n":len(ts),"cancelled_after_worker_start":len(lags),
                                 "cancelled_before_worker_start":len(before_start),
                                 "completed_before_or_during_signal":len(ts)-len(cancelled),
                                 "median_cancel_to_return_ms":statistics.median(lags)/1e6 if lags else None})
    return result,cancellation

def measure(args):
    base=args.output.resolve()
    spec=json.loads((base/"prepared.json").read_text())
    driver=pathlib.Path(spec["driver_binary"])
    rg=pathlib.Path(spec["rg_path"])
    assert digest(driver)==spec["driver_binary_sha256"] and digest(rg)==spec["rg_sha256"]
    for f in spec["fixtures"]:verify_fixture(f)
    report={**spec,"measurement_utc":datetime.now(timezone.utc).isoformat(),"host_activity":args.host_activity,
            "protocol_scope":"Frozen release fe-workspace held descriptor search + common match materialization versus actual bundled ripgrep child launch + streamed native harness JSON decode; no Node/Electron parser, workbench, GUI, user profile or network. Warm filesystem caches; fixed synthetic ASCII/LF, no symlinks, local gitignore, one workspace, no unsaved docs. Candidate bytes <64 MiB and matches <2,048. Timing excludes correctness sorting/hashing. Auto-thread rg is pinned default; optional one-thread sensitivity changes only RG, not production FE concurrency. FE includes descriptor-anchored bounded UTF-8 reads, richer preview/source-line identity; FE execution mode is recorded separately from the RG thread setting. RG has its own traversal/parallelism/file-read semantics and does not guarantee the same race checks. No claim of regex, multiline, Unicode, unsaved overlays, global ignore, symlink, full engine safety or application parity. Cancellation compares production cooperative AtomicBool return vs SIGTERM/reap of the owned rg child with absent query; completed-before/during signal are not cancellation latencies.","pairs":args.pairs,"runs":[]}
    threads=["auto"]+(["1"] if args.single_thread else [])
    for mode in threads:
        for f in spec["fixtures"]:
            raw=json.loads(run([driver,f["root"],f["expected_path"],rg,spec["empty_home"],mode,str(args.pairs),"yes" if f["label"]=="large" else "no"],text=True))
            for trial in raw["trials"]:
                assert f["expected"][trial["query"]]=={"matches":trial["matches"],"match_sha256":trial["match_sha256"]}
            timing,cancel=summarize(raw,f)
            report["runs"].append({"fixture":f["label"],"threads":mode,"timing":timing,"cancellation":cancel,**raw})
    for f in spec["fixtures"]:verify_fixture(f)
    result=base/"report.json"
    if result.exists():raise FileExistsError(result)
    result.write_text(json.dumps(report,indent=2)+"\n")
    print(result)
    for r in report["runs"]:
        print(r["fixture"],"rg threads",r["threads"])
        for x in r["timing"]:print(x["query"],x["implementation"],f'{x["median_ms"]:.3f} ms')
        for x in r["cancellation"]:print("cancel",x)
def main():
    parser=argparse.ArgumentParser(description=__doc__)
    sub=parser.add_subparsers(dest="operation",required=True)
    p=sub.add_parser("prepare");p.add_argument("--output",type=pathlib.Path,required=True);p.add_argument("--fe-revision",required=True)
    p.add_argument("--reference",type=pathlib.Path,default=REPO.parent/"vscode")
    p.add_argument("--reuse",type=pathlib.Path,help="Prior private preparation; copy generated build cache, reuse exact verified read-only fixture paths")
    r=sub.add_parser("measure");r.add_argument("--output",type=pathlib.Path,required=True);r.add_argument("--pairs",type=int,choices=range(1,10),default=5)
    r.add_argument("--single-thread",action="store_true");r.add_argument("--host-activity",required=True)
    a=parser.parse_args();prepare(a) if a.operation=="prepare" else measure(a)
if __name__=="__main__":main()
