"""Run independent blocks on disjoint CPU sets. Never build two images at once."""
import csv, json, os, sys, runpy, time
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor
from collections import defaultdict

D = Path(__file__).resolve().parent
A = runpy.run_path(str(D.parents[2] / "os/scripts/agent-p11.py"))
mode, dest = sys.argv[1:3]
out = Path(dest).resolve()
out.mkdir(parents=True, exist_ok=True)
plan = D / ("formal.csv" if mode == "formal" else "pilot.csv")
rows = list(csv.DictReader(plan.open()))
if mode == "diagnostic":
    rows = [r for r in rows if r["block"]=="0" and r["variant"] in ("live","fair","index","mask2","indexed","flat","recovery")]
elif mode == "soak":
    r = next(r for r in rows if r["experiment"] == "E6")
    rows = [dict(r, run_id="soak-01", experiment="SOAK")]
elif mode not in ("pilot","formal"):
    sys.exit("mode must be diagnostic, pilot, formal or soak")
if len(sys.argv)>3:
    rows = [r for r in rows if r["variant"] in sys.argv[3:]]
assert rows
fp = A["source_fingerprint"]()
manifest = out / "batch.json"
if manifest.exists():
    previous=json.loads(manifest.read_text())
    if (previous["source_fingerprint"] != fp["fingerprint"] or previous["mode"] != mode
            or previous["plan_sha256"] != A["sha256_file"](plan)):
        sys.exit("Refusing to mix source, mode or plan. Choose a new batch directory.")
else:
    manifest.write_text(json.dumps(dict(mode=mode, source_fingerprint=fp["fingerprint"],
        head=fp["head"], versions=A["tool_versions"](), plan_sha256=A["sha256_file"](plan)),indent=2))
    (out/"batch-sources.sha256").write_text("".join(f"{v}  {k}\n" for k,v in fp["sources_sha256"].items()))
    (out/"status.txt").write_text(fp["status"])
groups = defaultdict(list)
for r in rows:
    groups[r["run_id"] if mode == "diagnostic" else r["block"]].append(r)
cpus = sorted(os.sched_getaffinity(0))
def worker(i, group):
    cpu = cpus[2*i % len(cpus)]
    os.sched_setaffinity(0,{cpu})
    success=True
    for r in group:
        build = builds[r["collab_flags"]]
        folder=out/r["experiment"]/r["run_id"]
        if A["resume_done"](folder,fp,build):
            print("reuse",r["run_id"],flush=True)
            continue
        print("start",cpu,r["run_id"],flush=True)
        res=A["run_one"](r,out,build,fp,2100 if mode=="soak" else 360)
        print("finish",cpu,r["run_id"],res["passed"],res["wall_seconds"],res["failure_reason"],flush=True)
        success &= res["passed"]
    return success

builds={}
jobs=[]
with ThreadPoolExecutor(max_workers=len(groups)) as pool:
    for i,group in enumerate(groups.values()):
        for r in group:
            flags = r["collab_flags"]
            if flags not in builds:
                mask=A["parse_flags"](flags)[1]
                print("build",mask,flush=True)
                builds[flags]=A["build_variant"](A["ROOT"]/"os/target/p11-build-cache",flags,mask,fp)
        jobs.append(pool.submit(worker, 14 if mode=="soak" else i+1,group))
if mode in ("formal", "pilot"):
    assert fp["fingerprint"] == A["source_fingerprint"]()["fingerprint"],"source changed"
sys.exit(0 if all(job.result() for job in jobs) else 1)
