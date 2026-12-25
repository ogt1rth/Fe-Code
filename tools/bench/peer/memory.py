#!/usr/bin/env python3
"""Mac process RSS/CPU comparison of actual frozen text buffers.
No GUI, installed editor/profile, credentials or user project access.
All inputs are the same generated fixture/operations as compare.py.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import select
import shutil
import signal
import statistics
import subprocess
import time
import tomllib
import compare as peer

HERE=Path(__file__).resolve().parent
DEFAULT_REV="fe7b1d59eb834b0ba095569081fb6cb2891d550d"
PHASES=("baseline_engine_loaded","fixture_and_plan_loaded","warm_final_buffer_open","retained_after_workload")
ENV=dict(os.environ,CARGO_BUILD_JOBS="1")

def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()

def build_fe(repo,work,revision):
    crate,archive_hash=peer.prepare_fe(repo,work,revision,"combined")
    # libc is a harness-only exact-pinned dependency for Darwin RUSAGE_SELF.
    # Never modify the frozen project or its source lockfile.
    full=peer.git(repo,"show",f"{revision}:Cargo.lock").decode()
    blocks=[b for b in full.split("[[package]]")[1:] if tomllib.loads("[[package]]"+b)["package"][0]["name"]=="libc"]
    assert len(blocks)==1
    libc=tomllib.loads("[[package]]"+blocks[0])["package"][0]
    manifest=crate/"Cargo.toml"
    manifest.write_text(manifest.read_text().replace("[dependencies]","[dependencies]\nlibc = \"="+libc["version"]+"\"",1))
    lock=crate/"Cargo.lock"
    raw=lock.read_text()
    assert raw.count(' "ropey",')==1
    lock.write_text(raw.replace(' "ropey",',' "libc",\n "ropey",',1)+"\n[[package]]"+blocks[0].rstrip()+"\n")
    shutil.copyfile(HERE/"memory-rust.rs",crate/"examples/peer-memory.rs")
    target=work/"rust-target"
    env=dict(ENV,CARGO_TARGET_DIR=str(target))
    build=["nice","-n","10","cargo","build","--offline","--locked","--release","-j1","--manifest-path",str(crate/"Cargo.toml"),"--example","peer-memory","--message-format=json"]
    log=subprocess.run(build,env=env,text=True,capture_output=True,timeout=120,check=False)
    (work/"rust-build.stdout.log").write_text(log.stdout)
    (work/"rust-build.stderr.log").write_text(log.stderr)
    if log.returncode: raise RuntimeError("Frozen peer memory build failed: "+log.stderr[-3000:])
    # Read the explicit known Cargo example artifact. Never guess a GUI binary.
    candidates=[]
    for line in log.stdout.splitlines():
        try:r=json.loads(line)
        except ValueError:continue
        if r.get("reason")=="compiler-artifact" and r.get("target",{}).get("name")=="peer-memory" and "example" in r["target"].get("kind",[]) and r.get("executable"):
            candidates.append(Path(r["executable"]))
    assert len(candidates)==1
    exe=candidates[0]
    assert exe.is_file() and not exe.is_symlink() and exe.resolve().is_relative_to(target.resolve()) and os.access(exe,os.X_OK)
    return exe,{"archive_sha256":archive_hash,"minimal_lock_sha256":sha(lock),"libc":libc["version"],"manifest_sha256":sha(manifest),"driver_sha256":sha(crate/"examples/peer-memory.rs"),"executable_bytes":exe.stat().st_size,"executable_sha256":sha(exe)}

def read_json_line(stream,buffer,timeout=10.):
    deadline=time.monotonic()+timeout
    while b"\n" not in buffer:
        left=deadline-time.monotonic()
        if left<=0 or not select.select([stream],[],[],left)[0]:
            raise TimeoutError("phase deadline")
        data=os.read(stream.fileno(),8192)
        if not data:raise RuntimeError("benchmark exited before phase")
        buffer+=data
        if len(buffer)>32768:raise RuntimeError("phase output budget")
    line,buffer=buffer.split(b"\n",1)
    return json.loads(line),buffer

def rss_samples(pid,wrapper_pid):
    values=[]
    for _ in range(3):
        output=subprocess.check_output(["/bin/ps","-p",str(pid),"-o","pid=,ppid=,rss="],text=True).strip().split()
        assert len(output)==3
        got,parent,rss=map(int,output)
        assert got==pid and pid>1 and (parent==wrapper_pid or pid==wrapper_pid)
        values.append(rss) # ps RSS uses KiB on macOS
        time.sleep(.02)
    return values

def external_time(text):
    def one(regex):return re.search(regex,text,re.M).group(1)
    peak=int(one(r"^\s*(\d+)\s+maximum resident set size\s*$"))
    f={}
    for k in ["real","user","sys"]:
        f[k+"_s_rounded"]=float(one(r"^"+k+r"\s+(\d+(?:\.\d+)?)\s*$"))
    footprint=re.search(r"^\s*(\d+)\s+peak memory footprint\s*$",text,re.M)
    return {"peak_rss_bytes":peak,**f,"peak_footprint_bytes":int(footprint.group(1)) if footprint else None,"raw":text.strip()}

def run_one(base,fixture,rows,label,pair,work,expected):
    # Capture only our known direct child; time -l reports Darwin direct-child
    # rusage. In-process CPU provides finer microsecond-resolution phases.
    err=work/f"time-{rows}-{label}-{pair}.txt"
    cmd=["nice","-n","10","/usr/bin/time","-lp",*base,str(fixture),str(rows)]
    phases=[]
    with err.open("wb") as stderr:
        proc=subprocess.Popen(cmd,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=stderr,env=ENV,start_new_session=True,bufsize=0)
        try:
            buffer=b""
            for name in PHASES:
                info,buffer=read_json_line(proc.stdout,buffer)
                assert info["phase"]==name
                assert info["pid"]==phases[0]["pid"] if phases else info["pid"]>1
                samples=rss_samples(int(info["pid"]),proc.pid)
                info["rss_samples_kib"]=samples
                info["rss_median_kib"]=statistics.median(samples)
                assert info["peak_rss_bytes_self"]>=0
                if phases:
                    assert info["user_us"]>=phases[-1]["user_us"] and info["system_us"]>=phases[-1]["system_us"]
                    assert info["peak_rss_bytes_self"]>=phases[-1]["peak_rss_bytes_self"]
                phases.append(info)
                proc.stdin.write(b"\n")
                proc.stdin.flush()
            result,buffer=read_json_line(proc.stdout,buffer)
            assert result["done"] and result["impl"]==label and result["rows"]==rows and result["source_bytes"]==expected["bytes"]
            assert result["line_reads"]==1024 and result["range_reads"]==256 and result["edit_inverse_pairs"]==512 and result["warmups"]==2
            if label.startswith("code-oss"):assert result["source_sha256"]==expected["sha256"]
            assert proc.wait(timeout=10)==0
            assert sha(fixture)==expected["sha256"]
        except BaseException:
            if proc.poll() is None:
                try:os.killpg(proc.pid,signal.SIGTERM)
                except ProcessLookupError:pass
                try:proc.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    try:os.killpg(proc.pid,signal.SIGKILL)
                    except ProcessLookupError:pass
                    proc.wait()
            raise
        finally:
            proc.stdin.close()
            proc.stdout.close()
    outer=external_time(err.read_text())
    # Darwin time peak is bytes; assert it covers the child's reported peak.
    assert outer["peak_rss_bytes"]>=phases[-1]["peak_rss_bytes_self"]-1024
    result.update(pair=pair,fixture_sha256=expected["sha256"],phases=phases,external_darwin_time=outer)
    return result

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--reference",type=Path,required=True)
    ap.add_argument("--typescript",type=Path,required=True)
    ap.add_argument("--output",type=Path,required=True)
    ap.add_argument("--fe-revision",default=DEFAULT_REV)
    ap.add_argument("--pairs",type=int,choices=range(1,6),default=3)
    ap.add_argument("--small-only",action="store_true")
    ap.add_argument("--host-activity",default="Host-wide idle not established")
    action=ap.add_mutually_exclusive_group()
    action.add_argument("--prepare-only",action="store_true",help="Build and hash runners, no measured trials")
    action.add_argument("--resume-prepared",action="store_true",help="Verify previously prepared private runners and measure without compiling")
    args=ap.parse_args()
    if platform.system()!="Darwin":raise SystemExit("This process-memory protocol relies on Darwin ps/time units")
    if not re.fullmatch(r"[0-9a-f]{40}",args.fe_revision):ap.error("full frozen Fe commit SHA required")
    work=args.output.resolve()
    repo=HERE.parents[2]
    assert peer.git(repo,"rev-parse",f"{args.fe_revision}^{{commit}}").decode().strip()==args.fe_revision
    assert peer.git(args.reference,"rev-parse",f"{peer.SOURCE_REV}^{{commit}}").decode().strip()==peer.SOURCE_REV
    compiled=work/"compiled-code-oss"
    node=Path(shutil.which("node")).resolve();assert node.is_file()
    if args.resume_prepared:
        assert work.is_dir() and not (work/"report.json").exists()
        saved=json.loads((work/"prepared.json").read_text())
        assert saved["revision"]==args.fe_revision and saved["code_oss_revision"]==peer.SOURCE_REV
        exe=work/saved["relative_executable"]
        assert exe.resolve().is_relative_to((work/"rust-target").resolve()) and exe.name=="peer-memory" and exe.is_file() and not exe.is_symlink()
        provenance=saved["provenance"]
        assert sha(exe)==provenance["executable_sha256"] and sha(node)==provenance["node_runtime_executable_sha256"]
        assert sha(HERE/"memory-piece-tree.mjs")==provenance["code_oss_driver_sha256"]
        assert sha(HERE/"memory-rust.rs")==provenance["driver_sha256"]
        assert sha(Path(__file__))==provenance["runner_sha256"]
        assert sha(compiled/"closure.json")==provenance["closure_manifest_sha256"]
        assert sha(args.typescript)==provenance["typescript_library_sha256"]
        actual={p.relative_to(compiled).as_posix():sha(p) for p in (compiled/"src").rglob("*.js")}
        assert actual==saved["compiled_js_hashes"]
        closure=json.loads((compiled/"closure.json").read_text())
    else:
        work.mkdir(mode=0o700,parents=False,exist_ok=False)
        peer.quiet(["nice","-n","10","node",str(HERE/"compile-piece-tree.mjs"),str(args.reference.resolve()),str(args.typescript.resolve()),str(compiled)])
        closure=json.loads((compiled/"closure.json").read_text())
        exe,provenance=build_fe(repo,work,args.fe_revision)
        code_bytes=sum(p.stat().st_size for p in (compiled/"src").rglob("*.js"))
        provenance.update({"code_oss_transpiled_js_bytes":code_bytes,"node_runtime_executable_bytes":node.stat().st_size,"node_runtime_executable_sha256":sha(node),"code_oss_driver_bytes":(HERE/"memory-piece-tree.mjs").stat().st_size,"code_oss_driver_sha256":sha(HERE/"memory-piece-tree.mjs"),"typescript_library_sha256":sha(args.typescript),"closure_manifest_sha256":sha(compiled/"closure.json"),"runner_sha256":sha(Path(__file__)),"compile_script_sha256":sha(HERE/"compile-piece-tree.mjs")})
        prepared={"revision":args.fe_revision,"code_oss_revision":peer.SOURCE_REV,"relative_executable":exe.relative_to(work).as_posix(),"provenance":provenance,"compiled_js_hashes":{p.relative_to(compiled).as_posix():sha(p) for p in (compiled/"src").rglob("*.js")}}
        (work/"prepared.json").write_text(json.dumps(prepared,indent=2)+"\n")
    if args.prepare_only:
        print(json.dumps({"prepared":str(work),"measurements_started":False,"provenance":provenance},indent=2))
        return
    assert not list(work.glob("fixture-*.txt"))
    report={
      "protocol":"fe-codeoss-peer-process-rss-cpu-v1","fe_revision":args.fe_revision,"code_oss_revision":peer.SOURCE_REV,"fe_range_api":"combined",
      "host_activity":args.host_activity,"host":{"os":platform.platform(),"arch":platform.machine(),"cpu":peer.quiet(["sysctl","-n","machdep.cpu.brand_string"]),"ram_bytes":int(peer.quiet(["sysctl","-n","hw.memsize"])),"node":peer.quiet(["node","--version"]),"rustc":peer.quiet(["rustc","--version"])},
      "memory_scope":"Each actual buffer-engine-only process, not whole editor. Darwin ps RSS KiB incl runtime/modules, 3 phase-held samples; Darwin time -l peak RSS in bytes. Phase differences include allocator retention, GC and shared mapped pages, not per-document heap or exact physical footprint. No forced GC. Baseline precedes fixture load; warmed-open follows two complete warmups and third build; retained phase holds final live buffer and fixture after same operations. External whole-process CPU includes initialization, validation, cleanup, handshake; in-process CPU phase counters microseconds. Artifact sizes are not equivalent app bundle sizes.",
      "closure":closure,"provenance":provenance,"fixtures":[],"trials":[]
    }
    for rows in ([4000] if args.small_only else [4000,40000]):
        f=work/f"fixture-{rows}.txt"
        spec=peer.fixture(f,rows);report["fixtures"].append(spec)
        for pair in range(1,args.pairs+1):
            order=[("fe-document-rope",[str(exe)]),("code-oss-piece-tree-buffer",[str(node),str(HERE/"memory-piece-tree.mjs"),str(compiled)])]
            if pair%2==0:order.reverse()
            for label,base in order:
                report["trials"].append(run_one(base,f,rows,label,pair,work,spec))
    report["checked_at_utc"]=datetime.now(timezone.utc).isoformat()
    report["medians"]={}
    for spec in report["fixtures"]:
        rows=spec["rows"];summary={}
        for label in ("fe-document-rope","code-oss-piece-tree-buffer"):
            trials=[t for t in report["trials"] if t["rows"]==rows and t["impl"]==label]
            m={phase+"_rss_kib":statistics.median(next(p["rss_median_kib"] for p in t["phases"] if p["phase"]==phase) for t in trials) for phase in PHASES}
            m["open_minus_fixture_rss_kib"]=statistics.median(t["phases"][2]["rss_median_kib"]-t["phases"][1]["rss_median_kib"] for t in trials)
            m["retained_minus_fixture_rss_kib"]=statistics.median(t["phases"][3]["rss_median_kib"]-t["phases"][1]["rss_median_kib"] for t in trials)
            m["peak_rss_bytes"]=statistics.median(t["external_darwin_time"]["peak_rss_bytes"] for t in trials)
            m["checked_final_workload_cpu_us"]=statistics.median(sum(t["phases"][3][k]-t["phases"][2][k] for k in ("user_us","system_us")) for t in trials)
            m["cpu_through_retained_phase_us"]=statistics.median(sum(t["phases"][3][k] for k in ("user_us","system_us")) for t in trials)
            summary[label]=m
        report["medians"][str(rows)]=summary
    result=work/"report.json";result.write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps({"result":str(result),"medians":report["medians"],"artifact_sizes":{k:v for k,v in provenance.items() if k.endswith("_bytes")}},indent=2))
if __name__=="__main__": main()
