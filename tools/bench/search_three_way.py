#!/usr/bin/env python3
"""Three-way frozen Fe production search vs two actual installed bundled rg peers.

Prepare a private exact-source adapter; build once in an authorized serial
compiler slot; measure later in a quiet window. No IDE/GUI is launched.
"""
import argparse
import hashlib
import io
import itertools
import json
import os
from pathlib import Path
import random
import shutil
import statistics
import subprocess
import tarfile
import tomllib

import search_compare as old

REPO = Path(__file__).resolve().parents[2]
REPORTS = REPO / "target/verification-reports"
ORIGINAL = REPORTS / "search-peer-4f5762b-1798195180"
FE_REV = "4f5762bef605163ae33326550de2f375b882d3d6"
FE_ARCHIVE = "483f36addc874b630e5768bb5efdec1891effdd9cf747a7215e1bd1ba42f6d19"
DRIVER = "b496a585ca9f68be38efd75ae55a1577481fec24f758ed1dfce2be8c55f968ca"
LOCK = "df905ab5b528401c7831601441ce1d5acde9e29786acea82a4086c5e65035f28"
ORIGINAL_PREPARED = "b64bde7ef93ceceb1c27898824bbf4c3d9c9ddf23d2aeff637eb05107d073c4f"
ORIGINAL_REPORT = "f86aa4071a96f3d2712e90a529f6937e91b06653f3c1fb013c0ab811dbd60f50"
BASE_WORKSPACE_MANIFEST = "2982befb560e1e74d366de1421533714177f5bee40db7fc290e22f7d49bc7e6e"
BASE_DRIVER_MANIFEST = "4befa888edc58e65d70757427cce8ce3e8c352bf644020334b9a055c8bf9ef3a"
VS_RG = "8d06076a989aad99161a91c2d5d5bbd93507043d598526627068647331c7979c"
RS_RG = "a91472eb2e43257c6bf88a24fa342fb60432aee9496ba1b393557d99d5690c36"
RS_APP = Path("/Applications/RSCode.app")
VS_APP = Path("/Applications/Visual Studio Code.app")
RS_RG_PATH = RS_APP / "Contents/Resources/app/node_modules/.pnpm/@vscode+ripgrep-universal@1.18.0/node_modules/@vscode/ripgrep-universal/bin/darwin-x64/rg"
VS_RG_PATH = VS_APP / "Contents/Resources/app/node_modules.asar.unpacked/@vscode/ripgrep-universal/bin/darwin-x64/rg"
PRODUCT_COMMITS = {"vscode": "c1c08d4bc39acf595a956a93846b9cd257d466af",
                   "rscode": "a2b0c4cf65842689954e3b9b266de2d4852d1661"}
PEERS = ("fe-production-search", "vscode-bundled-ripgrep", "rscode-bundled-ripgrep")
QUERIES = old.QUERIES
PAIRS = 5
SEED = 0x4645434F4445
PROTOCOL = "fe-three-way-bundled-rg-v1"
BINARY_NAME = "fe-search-three-way-bench"
BASE_BINARY_NAME = "fe-search-peer-bench"
MAX_RAW = 2 * 1024 * 1024

# All pre-existing production invocation, rg JSON normalization, independent
# hit oracle and cancellation functions are retained byte-for-byte above main.
# Only the orchestration entrypoint changes; actual measured() remains exact.
RUST_MAIN = r'''fn three_order(v:&Value)->Vec<&str> {
    let order=v.as_array().expect("explicit order").iter().map(|e|e.as_str().unwrap()).collect::<Vec<_>>();
    assert_eq!(order.len(),3);
    for label in ["fe-production-search","vscode-bundled-ripgrep","rscode-bundled-ripgrep"] {
        assert_eq!(order.iter().filter(|&&x|x==label).count(),1);
    }
    order
}
fn main(){
    let a=std::env::args().skip(1).collect::<Vec<_>>();
    assert_eq!(a.len(),6,"root expected vscode-rg rscode-rg home fixture-plan");
    let vs=Peer{root:PathBuf::from(&a[0]),rg:PathBuf::from(&a[2]),home:PathBuf::from(&a[4]),threads:"auto".into()};
    let rs=Peer{root:vs.root.clone(),rg:PathBuf::from(&a[3]),home:vs.home.clone(),threads:"auto".into()};
    let expected:Value=serde_json::from_slice(&std::fs::read(&a[1]).unwrap()).unwrap();
    let plan:Value=serde_json::from_slice(&std::fs::read(&a[5]).unwrap()).unwrap();
    let ws=Workspace::open(&vs.root).expect("actual held FE workspace");
    let cases=plan["queries"].as_array().unwrap();
    assert_eq!(cases.len(),3);
    let mut trials=Vec::new();
    for case in cases {
        let query=case["query"].as_str().unwrap();
        assert!(QUERIES.contains(&query));
        let mut hits=expected[query].as_array().unwrap().iter().map(Hit::from_value).collect::<Vec<_>>();
        hits.sort();
        assert!(hits.len()<LIMIT);
        let blocks=case["blocks"].as_array().unwrap();
        assert_eq!(blocks.len(),6);
        for (i,block) in blocks.iter().enumerate(){
            assert_eq!(block["pair"].as_u64().unwrap(),i as u64);
            let warmup=block["warmup"].as_bool().unwrap();
            assert_eq!(warmup,i==0);
            for (position,label) in three_order(&block["order"]).into_iter().enumerate(){
                let peer=if label=="rscode-bundled-ripgrep"{&rs}else{&vs};
                let mut result=measured(&ws,peer,query,&hits,label,i,warmup);
                result["position"]=json!(position);
                trials.push(result);
            }
        }
    }
    let mut cancellations=Vec::new();
    for block in plan["cancellations"].as_array().unwrap(){
        let delay_ms=block["delay_ms"].as_u64().unwrap();
        assert!(delay_ms==2||delay_ms==10);
        let pair=block["pair"].as_u64().unwrap();
        assert!((1..=5).contains(&pair));
        let delay=Duration::from_millis(delay_ms);
        for (position,label) in three_order(&block["order"]).into_iter().enumerate(){
            let mut result=if label=="fe-production-search"{cancel_fe(&ws,delay)}
                else if label=="vscode-bundled-ripgrep"{vs.cancel(delay)}else{rs.cancel(delay)};
            // Peer.cancel's original generic rg logic historically labeled
            // VSCode. Change presentation identity only, after measurement.
            result["implementation"]=json!(label);
            result["pair"]=json!(pair);
            result["position"]=json!(position);
            cancellations.push(result);
        }
    }
    println!("{}",json!({"threads":"auto","rg_arguments":vs.args(QUERIES[0]),
        "trials":trials,"cancellations":cancellations}));
}
'''


def check(condition, message):
    if not condition:
        raise ValueError(message)


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1024*1024), b""):
            h.update(block)
    return h.hexdigest()


def encoded(obj):
    return (json.dumps(obj, indent=2, ensure_ascii=False, sort_keys=True) + "\n").encode()


def new_file(path, obj):
    with path.open("xb") as f:
        f.write(encoded(obj))


def read_json(path):
    return json.loads(path.read_bytes())


def sha(data):
    return hashlib.sha256(data).hexdigest()


def schedule():
    """Five measured orders per workload; omit a distinct permutation per case.

    Six query/fixture cases make all six permutations occur exactly five
    times overall. The omitted order is the preregistered excluded warmup.
    """
    rng = random.Random(SEED)
    orders = list(itertools.permutations(PEERS))
    omissions = list(orders)
    rng.shuffle(omissions)
    out = {}
    for label in ("small", "large"):
        qorder = list(QUERIES)
        rng.shuffle(qorder)
        cases = []
        for query in qorder:
            omit = omissions.pop()
            chosen = [x for x in orders if x != omit]
            rng.shuffle(chosen)
            blocks = [{"pair": i, "warmup": i == 0, "order": list(p)}
                      for i, p in enumerate([omit, *chosen])]
            cases.append({"query": query, "blocks": blocks})
        cancellation = []
        if label == "large":
            for delay in (2, 10):
                chosen = list(orders)
                rng.shuffle(chosen)
                for i, p in enumerate(chosen[:PAIRS], 1):
                    cancellation.append({"pair": i, "delay_ms": delay, "order": list(p)})
        out[label] = {"queries": cases, "cancellations": cancellation}
    return out


def adapter(source):
    check(sha(source) == DRIVER, "original benchmark source changed")
    marker = b"fn main(){\n"
    check(source.count(marker) == 1, "unrecognized source entry point")
    prefix, _ = source.split(marker, 1)
    return prefix + RUST_MAIN.encode()


def output_dir(raw, *, must_exist):
    p = Path(raw).absolute()
    check(p.parent.resolve() == REPORTS.resolve() and not p.is_symlink(),
          "output must be a direct private verification-reports child")
    check(p.name.startswith("search-three-way-"), "unique search-three-way-* directory required")
    check(p.resolve() != ORIGINAL.resolve(), "do not overwrite original benchmark")
    check(p.exists() == must_exist, "expected existing/new output directory")
    return p


def read_original():
    prep = ORIGINAL / "prepared.json"
    raw = prep.read_bytes()
    check(sha(raw)==ORIGINAL_PREPARED, "original prepared metadata changed")
    p = json.loads(raw)
    check(p["protocol"] == "fe-workspace-bundled-ripgrep-peer-v1", "wrong prepared protocol")
    check(p["fe_revision"] == FE_REV and p["fe_archive_sha256"] == FE_ARCHIVE, "wrong frozen revision")
    check(p["driver_sha256"] == DRIVER and p["frozen_lock_sha256"] == LOCK, "wrong original source/lock")
    check(p["rg_sha256"] == VS_RG and Path(p["rg_path"]).resolve() == VS_RG_PATH.resolve(), "wrong VS peer")
    check(p["fe_frozen_packages"] == ["fe-buffer","fe-find","fe-quickopen","fe-workspace"], "unexpected frozen members")
    previous = ORIGINAL / "report.json"
    check(previous.is_file() and digest(previous)==ORIGINAL_REPORT, "original historical report missing or changed")
    return p, {"prepared_sha256":sha(raw), "report_sha256":ORIGINAL_REPORT}


def verify_archive(prepared, dest=None):
    archive = old.git(REPO, "archive", "--format=tar", FE_REV,
                      *["crates/" + n for n in prepared["fe_frozen_packages"]])
    check(sha(archive) == FE_ARCHIVE, "frozen Git source archive differs")
    files={}
    with tarfile.open(fileobj=io.BytesIO(archive)) as tf:
        for member in tf:
            p = Path(member.name)
            check(not p.is_absolute() and ".." not in p.parts and (member.isfile() or member.isdir()),
                  "unsafe source archive")
            if member.isfile():
                files[p]=(tf.extractfile(member).read(),bool(member.mode&0o111))
    roots=[ORIGINAL/"frozen"]+([dest] if dest is not None else [])
    for root in roots:
        actual=set()
        for crate in prepared["fe_frozen_packages"]:
            base=root/"crates"/crate
            check(base.is_dir() and not base.is_symlink(),"missing frozen crate")
            for entry in base.rglob("*"):
                check(not entry.is_symlink(),"unexpected source symlink")
                if entry.is_file():
                    actual.add(entry.relative_to(root))
                else:
                    check(entry.is_dir(),"unexpected archive file type")
        check(actual==set(files),"unexpected/missing file in exact frozen crates")
        for p,(blob,executable) in files.items():
            f=root/p
            check(f.read_bytes()==blob and bool(f.stat().st_mode&0o111)==executable,
                  "frozen source or mode changed: "+str(p))
    return archive


def peer_info(path, app, expected_hash, label):
    check(path.resolve().is_relative_to(app.resolve().joinpath("Contents")), "peer escapes reviewed bundle")
    check(path.is_file() and os.access(path, os.X_OK) and digest(path) == expected_hash, "peer binary changed")
    product_path = app / "Contents/Resources/app/product.json"
    product = read_json(product_path)
    check(product["version"] == "1.150.0" and product["commit"] == PRODUCT_COMMITS[label],
          "installed app identity changed")
    return {"version": product["version"], "product_commit":product["commit"],
            "path": str(path), "resolved_path":str(path.resolve()), "sha256": expected_hash,
            "bytes":path.stat().st_size}


def verify_static(expected_original=None):
    prepared, original = read_original()
    if expected_original is not None:
        check(original == expected_original, "original prepared/report bytes changed")
    check(digest(ORIGINAL/"frozen/Cargo.lock") == LOCK, "original frozen lock changed")
    check(digest(ORIGINAL/"frozen/driver/src/main.rs") == DRIVER, "original driver source changed")
    check(digest(ORIGINAL/"frozen/Cargo.toml")==BASE_WORKSPACE_MANIFEST and
          digest(ORIGINAL/"frozen/driver/Cargo.toml")==BASE_DRIVER_MANIFEST,
          "original manifests changed")
    check(digest(Path(prepared["driver_binary"])) == prepared["driver_binary_sha256"], "original compiled binary changed")
    return prepared, original, {
        "vscode":peer_info(VS_RG_PATH, VS_APP, VS_RG, "vscode"),
        "rscode":peer_info(RS_RG_PATH, RS_APP, RS_RG, "rscode")
    }


def verify_fixtures(fixtures):
    check([f["label"] for f in fixtures] == ["small","large"], "unexpected fixtures")
    expected = {"small":(1179702,[21,154,0]), "large":(50331702,[156,1229,0])}
    for f in fixtures:
        b, counts = expected[f["label"]]
        check(f["candidate_bytes"] == b and [f["expected"][q]["matches"] for q in QUERIES] == counts,
              "unexpected synthetic corpus")
        root, manifest = Path(f["root"]), Path(f["expected_path"])
        allowed = REPORTS / "search-peer-43c56a1-1798193555/fixtures"
        check(root.resolve() == allowed.resolve()/f["label"] and
              manifest.resolve() == allowed.resolve()/(f["label"]+"-expected.json"),
              "fixture not original private generated corpus")
        check(not root.is_symlink() and not manifest.is_symlink(),"fixture symlink refused")
        for entry in root.rglob("*"):
            check(not entry.is_symlink() and (entry.is_dir() or entry.is_file()),"unexpected fixture file type")
        old.verify_fixture(f)


def versions(home, peers):
    env={"HOME":str(home),"XDG_CONFIG_HOME":str(home),"LANG":"C","LC_ALL":"C"}
    return {label:subprocess.check_output([p["path"],"--version"],env=env,text=True,timeout=10)
            for label,p in peers.items()}


def prepare(args):
    out=output_dir(args.output,must_exist=False)
    prepared,original,peers=verify_static()
    verify_fixtures(prepared["fixtures"])
    archive=verify_archive(prepared)
    out.mkdir(mode=0o700)
    frozen=out/"frozen"
    frozen.mkdir(mode=0o700)
    with tarfile.open(fileobj=io.BytesIO(archive)) as tf:
        tf.extractall(frozen,filter="data")
    base=ORIGINAL/"frozen"
    lock=(base/"Cargo.lock").read_bytes()
    exact_name=('name = "'+BASE_BINARY_NAME+'"').encode()
    check(lock.count(exact_name)==1,"unexpected lock root")
    changed_lock=lock.replace(exact_name,('name = "'+BINARY_NAME+'"').encode())
    # Only benchmark-driver identity changes in the lock, not crate versions,
    # checksums, source or dependency edges of production packages.
    def deps(raw):
        return [p for p in tomllib.loads(raw.decode())["package"] if p["name"] not in (BASE_BINARY_NAME,BINARY_NAME)]
    check(deps(lock)==deps(changed_lock),"production lock change")
    (frozen/"Cargo.toml").write_bytes((base/"Cargo.toml").read_bytes())
    (frozen/"Cargo.lock").write_bytes(changed_lock)
    (frozen/"driver/src").mkdir(parents=True)
    manifest=(base/"driver/Cargo.toml").read_bytes()
    check(manifest.count(BASE_BINARY_NAME.encode())==1,"unexpected driver manifest")
    (frozen/"driver/Cargo.toml").write_bytes(manifest.replace(BASE_BINARY_NAME.encode(),BINARY_NAME.encode()))
    source=(base/"driver/src/main.rs").read_bytes()
    adapted=adapter(source)
    (frozen/"driver/src/main.rs").write_bytes(adapted)
    plan={"protocol":PROTOCOL,"fe_revision":FE_REV,"source_archive_sha256":FE_ARCHIVE,
          "original":original,"original_driver_sha256":DRIVER,"adapter_sha256":sha(adapted),
          "adapter_lock_sha256":sha(changed_lock),"peers":peers,
          "fixtures":prepared["fixtures"],"schedule_seed":SEED,"pairs":PAIRS,"schedule":schedule()}
    for label,data in plan["schedule"].items():
        new_file(out/(label+"-plan.json"),data)
    plan["fixture_plan_sha256"]={label:digest(out/(label+"-plan.json")) for label in plan["schedule"]}
    new_file(out/"plan.json",plan)
    (out/"empty-home").mkdir(mode=0o700)
    print("Prepared",out,"plan SHA256",digest(out/"plan.json"),"; no build or timings yet.")


def checked_plan(out):
    plan=read_json(out/"plan.json")
    check(plan["protocol"]==PROTOCOL and plan["pairs"]==PAIRS and plan["fe_revision"]==FE_REV,"wrong plan")
    prepared,_,peers=verify_static(plan["original"])
    check(peers==plan["peers"] and prepared["fixtures"]==plan["fixtures"],"peer/fixture identity changed")
    check(plan["schedule"]==schedule() and plan["schedule_seed"]==SEED,"schedule changed")
    for label in plan["schedule"]:
        f=out/(label+"-plan.json")
        check(digest(f)==plan["fixture_plan_sha256"][label] and read_json(f)==plan["schedule"][label],"fixture plan changed")
    frozen=out/"frozen"
    check(digest(frozen/"Cargo.lock")==plan["adapter_lock_sha256"] and
          (frozen/"Cargo.lock").read_bytes()==(ORIGINAL/"frozen/Cargo.lock").read_bytes().replace(
              ('name = "'+BASE_BINARY_NAME+'"').encode(),('name = "'+BINARY_NAME+'"').encode()),
          "adapter lock changed")
    check(digest(frozen/"driver/src/main.rs")==plan["adapter_sha256"] and
          (frozen/"driver/src/main.rs").read_bytes()==adapter((ORIGINAL/"frozen/driver/src/main.rs").read_bytes()),
          "adapter changed")
    # Independently verify manifest scripts and all production source bytes.
    check((frozen/"Cargo.toml").read_bytes()==(ORIGINAL/"frozen/Cargo.toml").read_bytes(),"workspace manifest changed")
    check((frozen/"driver/Cargo.toml").read_bytes()==(ORIGINAL/"frozen/driver/Cargo.toml").read_bytes().replace(BASE_BINARY_NAME.encode(),BINARY_NAME.encode()),"driver manifest changed")
    verify_archive(prepared,frozen)
    return plan


def build(args):
    out=output_dir(args.output,must_exist=True)
    check(not (out/"build.json").exists(),"already built; preserve original receipt")
    plan=checked_plan(out)
    target=out/"rust-target"
    if args.clone_cache:
        check(not target.exists(),"cache target already exists")
        # Request APFS cloning of the known generated cache. The OS may
        # fall back to ordinary copying; check space before choosing this flag.
        subprocess.run(["/bin/cp","-cR",str(ORIGINAL/"rust-target"),str(target)],check=True)
    env=dict(os.environ,CARGO_TARGET_DIR=str(target),CARGO_INCREMENTAL="0",CARGO_BUILD_JOBS="1",
             CARGO_PROFILE_RELEASE_OPT_LEVEL="3",CARGO_PROFILE_RELEASE_LTO="thin",
             CARGO_PROFILE_RELEASE_STRIP="debuginfo",CARGO_PROFILE_RELEASE_DEBUG="0")
    for k in ("RUSTFLAGS","CARGO_ENCODED_RUSTFLAGS","CARGO_BUILD_TARGET"):env.pop(k,None)
    argsv=["nice","-n","10","cargo","build","--release","--offline","--locked","-j1",
           "-p",BINARY_NAME,"--manifest-path",str(out/"frozen/Cargo.toml")]
    with (out/"build.log").open("xb") as log:
        subprocess.run(argsv,env=env,stdout=log,stderr=subprocess.STDOUT,check=True)
    checked_plan(out)
    binary=target/"release"/BINARY_NAME
    check(binary.is_file() and os.access(binary,os.X_OK),"adapter binary missing")
    new_file(out/"build.json",{"plan_sha256":digest(out/"plan.json"),"binary_sha256":digest(binary),
                                 "binary":str(binary),"command":argsv,"rustc":subprocess.check_output(["rustc","-Vv"],text=True)})
    print("Exact adapter built; no runtime benchmark yet.")


def validate_records(raw, fixture_plan, expected):
    """Require exact row count/order, independent oracle and cancellation result."""
    wanted=[]
    for case in fixture_plan["queries"]:
        for block in case["blocks"]:
            for pos, impl in enumerate(block["order"]):
                wanted.append((case["query"],block["pair"],block["warmup"],pos,impl))
    trials=raw["trials"]
    check(raw["threads"]=="auto" and len(trials)==len(wanted),"missing/extra timing records")
    for row, key in zip(trials,wanted):
        check((row["query"],row["pair"],row["warmup"],row["position"],row["implementation"])==key,
              "trial order not preregistered")
        want=expected[row["query"]]
        check(type(row["matches"]) is int and row["matches"]==want["matches"] and
              row["match_sha256"]==want["match_sha256"],"independent hit oracle mismatch")
        check(type(row["elapsed_ns"]) is int and row["elapsed_ns"]>0,"invalid timing")
    wanted_cancel=[]
    for block in fixture_plan["cancellations"]:
        for pos, impl in enumerate(block["order"]):
            wanted_cancel.append((block["delay_ms"]*1000000,block["pair"],pos,impl))
    cancels=raw["cancellations"]
    check(len(cancels)==len(wanted_cancel),"missing/extra cancellation rows")
    for row,key in zip(cancels,wanted_cancel):
        check((row["requested_delay_ns"],row["pair"],row["position"],row["implementation"])==key,
              "cancellation order mismatch")
        outcome=row["outcome"]
        check(outcome in ("cancelled","completed_before_signal","completed_during_signal"),"bad cancellation outcome")
        lag=row["cancel_lag_ns"]
        check((type(lag) is int and lag>=0) if outcome=="cancelled" else lag is None,"bad cancellation timing")
        started=row["worker_started_ns"] if row["implementation"]==PEERS[0] else row["spawn_ns"]
        ended=row["completion_observed_ns"]
        check(type(started) is int and type(ended) is int and 0<=started<=ended,"invalid operation endpoints")
        if outcome=="cancelled":
            signal=row["signal_after_ns"]
            check(type(signal) is int and 0<=signal<=ended and lag==ended-signal,"inconsistent cancel endpoints")
    return trials, cancels


def summary(trials, cancels):
    rows=[]
    for q in QUERIES:
        by={impl:[r["elapsed_ns"] for r in trials if r["query"]==q and
                  r["implementation"]==impl and not r["warmup"]] for impl in PEERS}
        check(all(len(vals)==PAIRS for vals in by.values()),"missing paired records")
        c=by[PEERS[0]]
        rows.append({"query":q,"medians_ms":{k:statistics.median(v)/1e6 for k,v in by.items()},
                     "paired_reference_over_fe_median":{k:statistics.median(b/a for a,b in zip(c,v))
                                                        for k,v in by.items() if k!=PEERS[0]},
                     "fe_wins":{k:sum(a<b for a,b in zip(c,v)) for k,v in by.items() if k!=PEERS[0]},
                     "pairs":PAIRS})
    cancellation=[]
    for delay in (2_000_000,10_000_000):
        for impl in PEERS:
            rs=[r for r in cancels if r["requested_delay_ns"]==delay and r["implementation"]==impl]
            if not rs:continue
            # Same distinction as original: excludes before-start cancellation.
            eligible=[r["cancel_lag_ns"] for r in rs if r["outcome"]=="cancelled" and
                      (impl!=PEERS[0] or r["worker_started_ns"]<r["signal_after_ns"])]
            cancellation.append({"delay_ms":delay/1e6,"implementation":impl,"n":len(rs),
                                 "cancelled_after_start":len(eligible),
                                 "completed_before_or_during":sum(r["outcome"]!="cancelled" for r in rs),
                                 "median_cancel_to_return_ms":statistics.median(eligible)/1e6 if eligible else None})
    return rows,cancellation


def measure(args):
    out=output_dir(args.output,must_exist=True)
    check(not any((out/f).exists() for f in ("report.json","raw-small.json","raw-large.json","failed.json","started.json")),
          "measurement already attempted; preserve raw evidence")
    plan=checked_plan(out)
    build_receipt=read_json(out/"build.json")
    binary=out/"rust-target/release"/BINARY_NAME
    check(build_receipt["plan_sha256"]==digest(out/"plan.json") and
          build_receipt["binary"]==str(binary) and digest(binary)==build_receipt["binary_sha256"],
          "unverified plan/binary")
    verify_fixtures(plan["fixtures"])
    home=out/"empty-home"
    v=versions(home,plan["peers"])
    check(v["vscode"]==read_json(ORIGINAL/"prepared.json")["rg_version"],"VS peer version output changed")
    # The RSCode rg version is newly observed here; static binary SHA and
    # installed product identity already verified. Never assume same version.
    check(v["rscode"].startswith("ripgrep "),"unexpected RSCode bundled rg version")
    new_file(out/"started.json",{"plan_sha256":digest(out/"plan.json"),"versions":v,"host_activity":args.host_activity})
    report={"protocol":PROTOCOL,"plan":plan,"build":build_receipt,"versions":v,
            "host_activity":args.host_activity,
            "scope":"Actual frozen Fe held-workspace exact literal synchronous query and materialized records; actual bundled rg children under identical adapted Code-OSS CLI flags with native harness JSON decoding/reap; warm synthetic ASCII/LF, bounded output, default auto threads, no UI/Node parser/user project, no attribution to full RSCode search stack.",
            "runs":[]}
    env={"HOME":str(home),"XDG_CONFIG_HOME":str(home),"LANG":"C","LC_ALL":"C"}
    try:
        for fixture in plan["fixtures"]:
            label=fixture["label"]
            run=[str(binary),fixture["root"],fixture["expected_path"],
                 plan["peers"]["vscode"]["path"],plan["peers"]["rscode"]["path"],str(home),str(out/(label+"-plan.json"))]
            try:
                result=subprocess.run(run,env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=180,check=False)
            except subprocess.TimeoutExpired as exc:
                (out/("raw-"+label+".json")).write_bytes((exc.stdout or b"")[:MAX_RAW])
                (out/("stderr-"+label+".log")).write_bytes((exc.stderr or b"")[:65536])
                raise
            raw=result.stdout
            (out/("raw-"+label+".json")).write_bytes(raw[:MAX_RAW])
            (out/("stderr-"+label+".log")).write_bytes(result.stderr[:65536])
            check(result.returncode==0 and not result.stderr,"failed or noisy harness, no comparison")
            check(len(raw)<=MAX_RAW,"oversized raw capture")
            d=json.loads(raw)
            # Validate identical predeclared search invocation flags for both
            # exact rg peers; the source adapter uses Peer::args unchanged.
            flags=["--hidden","--no-require-git","--case-sensitive","--max-filesize","1048576",
                   "--no-ignore-parent","--crlf","--fixed-strings","--no-config","--no-ignore-global",
                   "--json","--",QUERIES[0],"."]
            check(d["rg_arguments"]==flags,"unexpected matched rg arguments")
            t,c=validate_records(d,plan["schedule"][label],fixture["expected"])
            timing,cancel=summary(t,c)
            report["runs"].append({"fixture":label,"raw_sha256":sha(raw),"timing":timing,"cancellation":cancel})
        verify_fixtures(plan["fixtures"])
        checked_plan(out)
        check(digest(binary)==build_receipt["binary_sha256"],"measured binary changed")
        new_file(out/"report.json",report)
    except Exception as exc:
        new_file(out/"failed.json",{"error_type":type(exc).__name__,"message":str(exc)[:1000]})
        raise
    print("Verified three-way report",out/"report.json","SHA256",digest(out/"report.json"))
    for row in report["runs"]:
        print(row["fixture"],row["timing"])


def main():
    check(__debug__,"do not disable the inherited fixture checks with python -O")
    ap=argparse.ArgumentParser(description=__doc__)
    sub=ap.add_subparsers(dest="action",required=True)
    p=sub.add_parser("prepare");p.add_argument("--output",required=True)
    b=sub.add_parser("build");b.add_argument("--output",required=True);b.add_argument("--clone-cache",action="store_true")
    m=sub.add_parser("measure");m.add_argument("--output",required=True);m.add_argument("--host-activity",required=True)
    args=ap.parse_args()
    {"prepare":prepare,"build":build,"measure":measure}[args.action](args)


if __name__=="__main__":
    main()
