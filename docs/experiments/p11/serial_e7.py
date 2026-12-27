"""Sensitivity check only. Replay the primary E7 comparison on one CPU."""
import csv
import json
import os
import sys
import runpy
from pathlib import Path
from statistics import median
from audit import driver, check, require, table, sha, HERE

formal, out, dest = map(lambda p: Path(p).resolve(),sys.argv[1:4])
out.mkdir(parents=True,exist_ok=True)
dest.mkdir(parents=True,exist_ok=True)
batch=json.loads((formal/"batch.json").read_text())
fp=driver["source_fingerprint"]()
specs=[r for r in csv.DictReader((HERE/"formal.csv").open()) if r["variant"] in ("mask0","mask7")]
require(len(specs)==20 and sha(HERE/"formal.csv")==batch["plan_sha256"],"plan")
cpu=sorted(os.sched_getaffinity(0))[0]
os.sched_setaffinity(0,{cpu})
report=runpy.run_path(str(driver["ROOT"]/"os/scripts/agent-p11-report.py"))
points=[]
results={}
for spec in specs:
    rid=spec["run_id"]
    d=out/"E7"/rid/"attempt-1"
    reference=next(p for p in sorted((formal/"E7"/rid).glob("attempt-*"))
                   if json.loads((p/"checks.json").read_text())["passed"])
    original=json.loads((reference/"manifest.json").read_text())
    if not d.exists():
        require(fp["fingerprint"]==batch["source_fingerprint"],"source changed")
        flags=spec["collab_flags"]
        build=driver["build_variant"](driver["ROOT"]/"os/target/p11-build-cache",flags,
                                      driver["parse_flags"](flags)[1],fp)
        require(build["kernel_sha256"]==original["kernel_sha256"] and
                build["fs_base_sha256"]==original["disk_before_sha256"],"different build")
        print("start",rid,flush=True)
        driver["run_one"](spec,out,build,fp,360)
    m,c=[json.loads((d/f).read_text()) for f in ("manifest.json","checks.json")]
    rows=list(csv.DictReader((d/"samples.csv").open()))
    check(rows,spec,m,c,batch["source_fingerprint"])
    require(m["kernel_sha256"]==original["kernel_sha256"] and
            m["disk_before_sha256"]==original["disk_before_sha256"] and
            sha(d/"serial.log")==m["serial_sha256"], "replay hashes")
    raw=[driver["parse_kv_line"](line.strip()) for line in (d/"serial.log").read_text(errors="replace").splitlines()
         if line.strip().startswith("P11_SAMPLE ")]
    require(len(raw)==len(rows) and all(all(k=="_marker" or r.get(k)==x for k,x in q.items())
            for q,r in zip(raw,rows)), "serial/CSV disagreement")
    value=median(1000*int(r["elapsed_ticks"])/int(r["hz"]) for r in rows if r["warmup"]=="0")
    results[int(spec["block"]),spec["variant"]]=value
    points.append(dict(run_id=rid,seed=spec["seed"],median_ms=value,serial=sha(d/"serial.log"),
                       samples=sha(d/"samples.csv"),kernel=m["kernel_sha256"],disk=m["disk_before_sha256"]))
    print("finish",rid,value,flush=True)
table(dest/"serial_e7.csv",points)
a,b=[{i:results[i,v] for i in range(10)} for v in ("mask0","mask7")]
stats=report["pair_contrast"](a,b,time_reduction=True)
stats["reduction_ci"]=report["bootstrap_ci"]([100*(a[i]-b[i])/a[i] for i in a])
(dest/"serial_e7.json").write_text(json.dumps(stats,indent=2,ensure_ascii=False)+"\n")
print(stats)
