"""Recompute paired contrasts from validated boot medians and locate E4 outliers."""
import csv, json, sys, runpy
from collections import defaultdict
from pathlib import Path
from statistics import median
from audit import table, require

raw, dest = map(Path,sys.argv[1:3])
report = Path(sys.argv[3]) if len(sys.argv)>3 else Path("os/scripts/agent-p11-report.py")
ci=runpy.run_path(str(report))["bootstrap_ci"]
data=defaultdict(dict)
for r in csv.DictReader((dest/"block_medians.csv").open()):
    data[r["case_id"],r["metric"],r["variant"]][int(r["block"])]=float(r["value"])
n=len(data["workflow","elapsed_ms","mask7"])
summary=[]
points=[]

def compare(label, cases, metric, a, b):
    left,right,delta,red=[],[],[],[]
    for block in range(n):
        x=[data[c,metric,a][block] for c in cases]
        y=[data[c,metric,b][block] for c in cases]
        base,trial=median(x),median(y)
        left.append(base)
        right.append(trial)
        delta.append(trial-base)
        if base:
            red.append(100*(base-trial)/base)
        points.append(dict(test=label,metric=metric,control=a,treatment=b,block=block,
                        control_value=base,treatment_value=trial,difference=trial-base))
    low,high=ci(delta)
    pct=median(red) if len(red)==n else None
    lo,hi=ci(red) if pct is not None else (None,None)
    summary.append(dict(test=label,metric=metric,control=a,treatment=b,pairs=n,
        base=median(left),trial=median(right),difference=median(delta),low=low,high=high,
        reduction_pct=pct,pct_low=lo,pct_high=hi))

for mode in ("yield","burn"):
    for metric in ("b_pct","jain"):
        compare("E1-"+mode,["E1-"+mode+"-B64-W1"],metric,"flat","fair")
for a,b in (("fifo","boost"),("boost","handoff"),("fifo","handoff")):
    compare("E2-grid",[f"E2-L{l}-I{i}-P1" for l in (1,3,8) for i in (0,3,8)],"elapsed_ms",a,b)
    for case in ("E2-L1-I0-P1","E2-L8-I8-P1","E2-L1-I3-P4"):
        for m in ("elapsed_ms","head_changes","valid_handoffs"):
            compare(case,[case],m,a,b)
for d in (0,1,4,8):
    for m in ("frames_written","elapsed_ms"):
        case=f"E3-P8-B4-d{d}"
        compare(case,[case],m,"copy","cow")
for m in ("full_queries","elapsed_ms","read_ms","write_ms"):
    compare("E4-grid",[f"E4-F{f}-R{r}" for f in (64,256,512,1024) for r in (0,1,10,100)],m,"indexed","live")
for case in ("E4-same-1","E4-same-8","E4-same-16","E4-diff-16"):
    compare(case,[case],"elapsed_ms","indexed","live")
for count in (0,1,64):
    for m in ("noise_candidates","target_candidates","wake_ms","target_write_ms"):
        case=f"E5-N64-S{count}"
        compare(case,[case],m,"scan","index")
for base in (0,6,5,3):
    for m in ("elapsed_ms","full_queries","peak_frames","fork_copy_bytes"):
        compare("E7",["workflow"],m,"mask"+str(base),"mask7")
table(dest/"contrasts.csv",summary)
table(dest/"pair_points.csv",points)
outliers=[]
for r in csv.DictReader((dest/"verified.csv").open()):
    if "-E4-" not in r["run_id"]:
        continue
    f=raw/"E4"/r["run_id"]/r["attempt"]/"samples.csv"
    updates=[s for s in csv.DictReader(f.open()) if s["phase"]=="update"]
    require(len(updates)==8000,"wrong update count")
    slow=[s for s in updates if int(s["elapsed_ticks"])*10>int(s["hz"])]
    worst=max(updates,key=lambda s:int(s["elapsed_ticks"]))
    def ms(field):
        return int(worst[field])*1000/int(worst["hz"])
    outliers.append(dict(run_id=r["run_id"],variant=worst["variant"],updates=len(updates),
           full_queries=sum(int(s["full_queries"]) for s in updates),over100=len(slow),
           write_dominant=sum(int(s["write_ticks"])>int(s["read_ticks"]) for s in slow),
           worst_case=worst["case_id"],worst_op=worst["op_id"],max_ms=ms("elapsed_ticks"),
           write_ms=ms("write_ticks"),read_ms=ms("read_ticks")))
table(dest/"slow_path.csv",outliers)
