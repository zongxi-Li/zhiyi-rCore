"""Plot both E7 blocks without pooling the two schedules."""
from pathlib import Path
import csv
import sys
import runpy
from audit import table, HERE

dest=Path(sys.argv[1])
report=runpy.run_path(str(HERE.parents[2]/"os/scripts/agent-p11-report.py"))
parallel={int(r["block"]):r for r in csv.DictReader((dest/"pair_points.csv").open())
          if r["test"]=="E7" and r["metric"]=="elapsed_ms" and r["control"]=="mask0"}
serial={r["run_id"]:float(r["median_ms"]) for r in csv.DictReader((dest/"serial_e7.csv").open())}
rows=[]
for i in range(10):
    s0,s7=[serial[f"formal-E7-b{i:02d}-mask{mask}"] for mask in (0,7)]
    p0,p7=[float(parallel[i][k+"_value"]) for k in ("control","treatment")]
    rows.append(dict(block=i,parallel0_ms=p0,parallel7_ms=p7,parallel_diff_ms=p7-p0,
                     serial0_ms=s0,serial7_ms=s7,serial_diff_ms=s7-s0))
table(dest/"charts/E7_schedules.csv",rows)
series=[(k,[(r["block"],r[k+"_diff_ms"]) for r in rows]) for k in ("parallel","serial")]
series.append(("theory zero",[(i,0) for i in range(10)]))
chart=report["svg_chart"]("E7 paired time difference by block (mask 7 minus 0)",series,y_label="ms")
(dest/"charts/E7_schedules.svg").write_text(chart)
