"""Join diagnostic E4 samples to monotonic host receive times and frozen inputs."""
import csv
import json
import sys
from collections import defaultdict
from pathlib import Path
from statistics import median
from audit import driver, require, sha, table, check

trace, formal, out = map(Path, sys.argv[1:])
out.mkdir(parents=True, exist_ok=True)
base=json.loads((formal/"batch.json").read_text())["source_fingerprint"]
require((trace/"base.txt").read_text().strip()==base,"different source")
summary=[]
slow=[]
for d in sorted((trace/"E4").glob("*/attempt-1")):
    m,c=[json.loads((d/f).read_text()) for f in ("manifest.json","checks.json")]
    spec=m["plan_row"]
    rows=list(csv.DictReader((d/"samples.csv").open()))
    check(rows,spec,m,c,m["source_fingerprint"])
    require(sha(d/"serial.log")==m["serial_sha256"],"serial hash")
    f=formal/"E4"/m["run_id"]
    ref=next(a for a in sorted(f.glob("attempt-*")) if json.loads((a/"checks.json").read_text())["passed"])
    frozen=list(csv.DictReader((ref/"samples.csv").open()))
    require(len(rows)==len(frozen),"different sample count")
    host=iter(csv.DictReader((d/"host.csv").open()))
    chunk=next(host)
    end=0
    times=[]
    for line in (d/"serial.log").read_bytes().splitlines(keepends=True):
        end+=len(line)
        if not line.strip().startswith(b"P11_SAMPLE "):
            continue
        while int(chunk["offset"])<end:
            chunk=next(host)
        times.append(int(chunk["monotonic_ns"]))
    require(len(times)==len(rows),"missing timestamps")
    by=defaultdict(list)
    for i,r in enumerate(rows):
        require(all(r[k]==frozen[i][k] for k in ("seed","case_id","phase","round","op_id","target_toggle","present","digest")), "different replay")
        if r["phase"]!="update":
            continue
        fields=("elapsed","write","read","store","index","publish")
        point=dict(run_id=m["run_id"],case_id=r["case_id"],op_id=r["op_id"],file_id=r["file_id"],
                   target_toggle=r["target_toggle"],host_gap_ms=(times[i]-times[i-1])/1e6)
        for key in fields:
            point[key+"_ms"]=1000*int(r[key+"_ticks"])/int(r["hz"])
        point["other_write_ms"]=point["write_ms"]-sum(point[k+"_ms"] for k in ("store","index","publish"))
        require(point["other_write_ms"]>=-1e-6,"stage overlap")
        point["largest"]=max(("store_ms","index_ms","publish_ms","other_write_ms","read_ms"),key=point.get)
        by[r["case_id"].rsplit("-b",1)[0]].append(point)
    for case,points in sorted(by.items()):
        require(len(points)==500, "incomplete replay")
        mid=median(p["elapsed_ms"] for p in points)
        slow.extend(p for p in points if p["elapsed_ms"]>min(100,10*mid))
        summary.append(dict(run_id=m["run_id"],case_id=case,n=len(points),
            over100=sum(p["elapsed_ms"]>100 for p in points),
            max_ms=max(p["elapsed_ms"] for p in points),
            **{k:median(p[k] for p in points) for k in points[0] if k.endswith("_ms")},
            source=m["source_fingerprint"],serial=m["serial_sha256"],host=sha(d/"host.csv")))
require(len(summary)==32, "need two replays")
table(out/"trace_medians.csv",summary)
if slow:
    table(out/"trace_slow.csv",slow)
print(len(summary),"cells",len(slow),"flagged")
