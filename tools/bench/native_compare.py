#!/usr/bin/env python3
"""Bounded, opt-in macOS same-file window + process-tree RSS comparison.
Only own launch trees; no screenshots, source contents, shell commands or key injection.
"""
import argparse
import datetime
import hashlib
import json
import os
from pathlib import Path
import platform
import plistlib
import signal
import statistics
import subprocess as sp
import sys
import tempfile
import time

sys.dont_write_bytecode = True
from fixture import make

NET_PROFILE = '(version 1)(allow default)(deny network* (remote ip "*:*"))'


def cpu_seconds(value):
    days=0
    if "-" in value:
        before,value=value.split("-",1); days=int(before)
    total=0.
    for component in value.split(":"):
        total=total*60+float(component)
    return days*86400+total


def tree_stats(root):
    # Only process identifiers, resident bytes and cumulative CPU. No names,
    # command lines, filenames or environment values are collected.
    rows=[]
    for line in sp.check_output(["/bin/ps", "-A", "-o", "pid=,ppid=,rss=,time="], text=True).splitlines():
        if not line.strip(): continue
        pid,parent,rss,cpu=line.split()
        rows.append((int(pid),int(parent),int(rss),cpu_seconds(cpu)))
    subtree={root}
    for _ in range(32):
        extended=subtree|{pid for pid,parent,_,_ in rows if parent in subtree}
        if extended==subtree: break
        subtree=extended
    return subtree,sum(rss for pid,_,rss,_ in rows if pid in subtree),{pid:cpu for pid,_,_,cpu in rows if pid in subtree}


def run_one(binary, label, workspace, scratch, probe, normal_app_isolation=False, settle_seconds=3., sample_count=7):
    home = scratch / "home"
    dirs = {"HOME":home,"XDG_CONFIG_HOME":home/"config","XDG_CACHE_HOME":home/"cache",
            "XDG_DATA_HOME":home/"data","XDG_STATE_HOME":home/"state","TMPDIR":scratch/"tmp"}
    for p in dirs.values():
        p.mkdir(parents=True, exist_ok=True)
    env = os.environ.copy()
    env.update({k:str(v) for k,v in dirs.items()})
    env.pop("ELECTRON_RUN_AS_NODE", None)
    env.pop("ELECTRON_DISABLE_SANDBOX", None)
    env.pop("NODE_OPTIONS", None)
    # Explicit fresh VS Code profile; suppress telemetry, startup tour, and common
    # background network features. Do not claim these flags are a network sandbox.
    flags = []
    if label=="vscode":
        cfg=scratch/"vsc-config"
        (cfg/"User").mkdir(parents=True)
        (cfg/"User"/"settings.json").write_text(json.dumps({
            "telemetry.telemetryLevel":"off", "workbench.startupEditor":"none",
            "extensions.autoCheckUpdates":False,"extensions.autoUpdate":False,
            "update.mode":"none","workbench.enableExperiments":False}))
        flags=["--user-data-dir",str(cfg),"--extensions-dir",str(scratch/"extensions"),
               "--disable-extensions","--disable-telemetry","--skip-welcome","--skip-release-notes","--new-window"]
    start=time.perf_counter()
    with (scratch/"stderr.log").open("wb") as log:
        # On an explicitly chosen normal-isolation trial, keep Electron's own
        # sandbox fully enabled. The outer macOS network sandbox is a distinct
        # optional fence which can prevent Electron sandbox initialization.
        prefix=[] if normal_app_isolation else ["/usr/bin/sandbox-exec","-p",NET_PROFILE]
        child=sp.Popen([*prefix,str(binary), *flags, str(workspace/"start.txt")],cwd=workspace,env=env,
                       stdin=sp.DEVNULL,stdout=log,stderr=log,start_new_session=True)
        try:
            ready=None; rss=[]; title_verified=False; cpu_samples=[]; sample_times=[]; observed_cpu={}; peak_rss=0
            while time.perf_counter()-start<25+settle_seconds+sample_count*.4:
                if child.poll() is not None:
                    raise RuntimeError(f"{label} launch exited ({child.returncode}) before measurement; trial discarded")
                pids,resident,cpus=tree_stats(child.pid)
                peak_rss=max(peak_rss,resident)
                for pid,cpu in cpus.items(): observed_cpu[pid]=max(observed_cpu.get(pid,0.),cpu)
                if ready is None or (label=="vscode" and not title_verified):
                    probe.stdin.write(" ".join(map(str,pids))+"\n"); probe.stdin.flush()
                    result=probe.stdout.readline().strip()
                    if result not in ("0","1","2"):
                        raise RuntimeError("WindowServer probe unavailable; no valid trial")
                    if result=="2": title_verified=True
                    if result in ("1","2") and ready is None: ready=time.perf_counter()
                if label=="vscode":
                    # A crash dialog is also a normal window: refuse false passes.
                    with (scratch/"stderr.log").open("rb") as f:
                        f.seek(max(0,f.seek(0,2)-65536))
                        stderr=f.read().lower()
                    if any(marker in stderr for marker in (b"failed to initialize sandbox", b"renderer process gone", b"gpu process exited unexpectedly", b"gpu process isn\'t usable")):
                        raise RuntimeError("VS Code renderer/sandbox/GPU failed; no comparison. Do not disable its own sandbox.")
                if ready is not None and time.perf_counter()-ready >= settle_seconds:
                    rss.append(resident)
                    cpu_samples.append(sum(observed_cpu.values()))
                    sample_times.append(time.perf_counter())
                    if len(rss)==sample_count:
                        break
                time.sleep(.10 if not rss else .25)
            if ready is None or len(rss)!=sample_count:
                raise RuntimeError(f"{label}: window or idle sample deadline exceeded")
            if label=="vscode" and not title_verified:
                raise RuntimeError("Cannot verify fixture file in VS Code window title; trial discarded.")
            delta=max(0.,cpu_samples[-1]-cpu_samples[0]); duration=sample_times[-1]-sample_times[0]
            return {"app":label,"launch_to_first_window_ms":round((ready-start)*1000,2),
                    "idle_tree_rss_samples_KiB":rss,"idle_tree_rss_median_KiB":statistics.median(rss),"sampled_peak_tree_rss_KiB":peak_rss,
                    "sampled_idle_cpu_delta_seconds_lower_bound":round(delta,3),"sampled_idle_interval_seconds":round(duration,3),
                    "sampled_idle_cpu_percent_of_one_core_lower_bound":round(100*delta/duration,2),
                    "cpu_scope":"maximum observed cumulative CPU for each observed descendant; processes exiting between samples may be missed; sampled short idle phase, not precise energy"}
        finally:
            # Terminate only our dedicated test session, never a user's existing app.
            try: os.killpg(child.pid,signal.SIGTERM)
            except ProcessLookupError: pass
            try: child.wait(timeout=5)
            except sp.TimeoutExpired:
                os.killpg(child.pid,signal.SIGKILL); child.wait(timeout=5)
            # Give same-group helpers a chance to release per-trial profile state.
            for _ in range(20):
                try: os.killpg(child.pid, 0)
                except ProcessLookupError: break
                time.sleep(.05)
            else:
                try: os.killpg(child.pid, signal.SIGKILL)
                except ProcessLookupError: pass


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--fe",type=Path, required=True,help="Path to REVIEWED optimized Fe Code GUI executable")
    ap.add_argument("--vscode",type=Path,default=Path("/Applications/Visual Studio Code.app"))
    ap.add_argument("--fe-only",action="store_true",help="Test only Fe Code; no competitor is launched or required.")
    ap.add_argument("--pairs",type=int,choices=range(1,8),default=3)
    ap.add_argument("--normal-app-isolation",action="store_true",help="Retain normal app/Electron sandbox, use fresh synthetic profiles and network features disabled; no outer IP network fence. Only when operator explicitly authorizes that condition.")
    ap.add_argument("--host-activity",default="Host-wide idle not independently established")
    ap.add_argument("--settle-seconds",type=float,default=3.,choices=[3.,10.,15.,20.],help="Delay after first normal window before measuring RSS and CPU")
    ap.add_argument("--sample-count",type=int,choices=range(7,22),default=7)
    args=ap.parse_args()
    if sys.platform!="darwin": sys.exit("macOS WindowServer session required")
    fe=args.fe.resolve(strict=True)
    code=None; version=None
    if not args.fe_only:
        bundle=args.vscode.resolve(strict=True)/"Contents"
        info=plistlib.loads((bundle/"Info.plist").read_bytes())
        code=bundle/"MacOS"/info["CFBundleExecutable"]; version=info["CFBundleShortVersionString"]
        if not code.is_file(): sys.exit("VS Code bundle executable unavailable")
    if not os.access(fe,os.X_OK): sys.exit("Fe Code executable unavailable")
    report={"protocol":"fe-window-v1", "started_utc":datetime.datetime.now(datetime.timezone.utc).isoformat(), "vscode_version":version,
            "OS":platform.mac_ver()[0],"arch":platform.machine(),
            "ram_bytes":int(sp.check_output(["sysctl","-n","hw.memsize"],text=True)),
            "cpu":sp.check_output(["sysctl","-n","machdep.cpu.brand_string"],text=True).strip(),
            "network":("normal app isolation; fresh synthetic profiles; telemetry/update/extension automation disabled; no hard IP network fence" if args.normal_app_isolation else "sandbox-exec deny IP network; unix-domain IPC permitted"),
            "host_activity":args.host_activity,"sample_delay_after_first_window_seconds":args.settle_seconds,"samples_per_trial":args.sample_count,
            "fe_sha256":hashlib.sha256(fe.read_bytes()).hexdigest(),"trials":[]}
    with tempfile.TemporaryDirectory(prefix="fe-bench-") as tmp:
        root=Path(tmp); workspace=root/"files"; report["fixture"]=make(workspace)
        helper=root/"window-probe"
        sp.run(["/usr/bin/cc",str(Path(__file__).with_name("window_probe.c")),"-O2",
                "-framework","CoreFoundation","-framework","CoreGraphics","-o",str(helper)],check=True)
        with sp.Popen([str(helper)],stdin=sp.PIPE,stdout=sp.PIPE,text=True) as probe:
            if probe.stdout.readline().strip()!="ready": raise RuntimeError("probe startup")
            try:
                for i in range(args.pairs):
                    order=[("fe",fe)] if args.fe_only else [("fe",fe),("vscode",code)]
                    if i%2: order.reverse()
                    for label,binary in order:
                        trial=run_one(binary,label,workspace,root/f"{label}-{i}",probe,args.normal_app_isolation,args.settle_seconds,args.sample_count)
                        report["trials"].append({"pair":i+1,**trial})
            finally: probe.stdin.close()
    print(json.dumps(report,indent=2))
if __name__=="__main__": main()
