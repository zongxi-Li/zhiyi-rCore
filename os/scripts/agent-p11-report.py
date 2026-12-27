#!/usr/bin/env python3
"""Offline read-only analysis and SVG/CSV report generator for P11 batches."""
import argparse
import csv
import json
import math
import random
import statistics
from collections import defaultdict
from pathlib import Path

SEED = 20261226
RESAMPLES = 10000
REQUIRED = [
    "run_id", "attempt", "experiment", "block", "seed", "variant", "case_id",
    "round", "warmup", "op_id", "phase", "status", "errno", "hz", "start_tick",
    "end_tick", "elapsed_ticks", "agents", "files", "subscribers", "chain",
    "pages", "branches", "dirty_pages", "valid_reports", "expected_reports", "digest",
]


def num(v):
    if v is None:
        return None
    s = str(v).strip()
    if s in ("", "NA", "nan", "None"):
        return None
    try:
        return float(s)
    except ValueError:
        return None


def med(xs):
    xs = [x for x in xs if x is not None and math.isfinite(x)]
    return statistics.median(xs) if xs else None


def pct_quantile(xs, p):
    xs = sorted(x for x in xs if x is not None and math.isfinite(x))
    if not xs:
        return None
    k = max(1, math.ceil(p * len(xs)))
    return xs[min(len(xs) - 1, k - 1)]


def bootstrap_ci(values, seed=SEED, n=RESAMPLES):
    values = [v for v in values if v is not None and math.isfinite(v)]
    if not values:
        return None, None
    rng = random.Random(seed)
    stats = []
    m = len(values)
    for _ in range(n):
        sample = [values[rng.randrange(m)] for _ in range(m)]
        stats.append(statistics.median(sample))
    stats.sort()
    lo = stats[int(0.025 * (len(stats) - 1))]
    hi = stats[int(0.975 * (len(stats) - 1))]
    return lo, hi


def fmt(x, digits=4):
    if x is None or (isinstance(x, float) and not math.isfinite(x)):
        return "NA"
    if isinstance(x, int):
        return str(x)
    if abs(x - round(x)) < 1e-12:
        return str(int(round(x)))
    return f"{x:.{digits}f}"


def parse_plan(path):
    with Path(path).open(newline="") as f:
        return list(csv.DictReader(f))


def load_attempts(input_root, plan_rows):
    attempts = []
    rows = []
    for row in plan_rows:
        run_id = row["run_id"]
        exp = row["experiment"]
        row_dir = Path(input_root) / exp / run_id
        found = []
        if row_dir.is_dir():
            for p in sorted(row_dir.iterdir(), key=lambda x: x.name):
                if not (p.is_dir() and p.name.startswith("attempt-")):
                    continue
                try:
                    attempt_no = int(p.name.split("-", 1)[1])
                except ValueError:
                    continue
                manifest = json.loads((p / "manifest.json").read_text()) if (p / "manifest.json").is_file() else {}
                checks = json.loads((p / "checks.json").read_text()) if (p / "checks.json").is_file() else {}
                samples_path = p / "samples.csv"
                samples = []
                if samples_path.is_file():
                    with samples_path.open(newline="") as f:
                        samples = list(csv.DictReader(f))
                info = {
                    "run_id": run_id, "experiment": exp, "block": int(row["block"]),
                    "seed": row["seed"], "variant": row["variant"],
                    "collab_flags": row["collab_flags"], "attempt": attempt_no,
                    "dir": p, "manifest": manifest, "checks": checks,
                    "samples": samples,
                    "passed": bool(checks.get("passed")) and manifest.get("passed", True) is not False,
                }
                found.append(info)
                attempts.append(info)
        passed = [a for a in found if a["passed"]]
        # Use the earliest passing attempt; all attempts still appear in failures.
        chosen = sorted(passed, key=lambda a: a["attempt"])[0] if passed else None
        rows.append({"plan": row, "attempts": found, "chosen": chosen})
    return rows, attempts


def measured(samples, phases=None):
    out = []
    for s in samples:
        if str(s.get("warmup", "0")) in ("1", "true", "True"):
            continue
        if str(s.get("status", "ok")).lower() not in ("ok", "pass", "skipped"):
            continue
        if phases and s.get("phase") not in phases:
            continue
        out.append(s)
    return out


def per_block_medians(rows, key_fn, value_fn, phases=None):
    """Return {block: {key: median}} from each boot's measured samples."""
    by_block = defaultdict(lambda: defaultdict(list))
    for item in rows:
        chosen = item["chosen"]
        if not chosen:
            continue
        block = item["plan"]["block"]
        variant = item["plan"]["variant"]
        exp = item["plan"]["experiment"]
        for s in measured(chosen["samples"], phases):
            if s.get("experiment") != exp or s.get("variant") != variant:
                continue
            key = key_fn(s, item)
            if key is None:
                continue
            v = value_fn(s, item)
            if v is not None and math.isfinite(v):
                by_block[int(block)][key].append(v)
    return {b: {k: statistics.median(vs) for k, vs in kv.items() if vs}
            for b, kv in by_block.items()}


def pair_contrast(base_map, exp_map, exp_is_higher=True, time_reduction=False):
    blocks = sorted(set(base_map) & set(exp_map))
    diffs, reductions, bases, exps = [], [], [], []
    for b in blocks:
        base = base_map[b]
        exp = exp_map[b]
        if base is None or exp is None:
            continue
        diff = exp - base
        diffs.append(diff)
        bases.append(base)
        exps.append(exp)
        if base != 0:
            reductions.append(100.0 * (base - exp) / base if time_reduction else None)
    if not diffs:
        return {"pairs": 0, "conclusion": "无有效配对"}
    median_diff = statistics.median(diffs)
    lo, hi = bootstrap_ci(diffs)
    red_valid = [r for r in reductions if r is not None]
    median_red = statistics.median(red_valid) if len(red_valid) == len(diffs) and red_valid else None
    crosses = lo is not None and hi is not None and ((lo <= 0 <= hi) or (hi <= 0 <= lo))
    conclusion = "收益未证实" if crosses or len(diffs) < 2 else (
        "实验组更低" if median_diff < 0 else ("实验组更高" if median_diff > 0 else "无差异"))
    return {
        "pairs": len(diffs), "median_base": statistics.median(bases),
        "median_exp": statistics.median(exps), "median_diff": median_diff,
        "median_reduction_pct": median_red,
        "ci_low": lo, "ci_high": hi, "conclusion": conclusion,
        "diffs": diffs,
    }


def make_time_value(field="elapsed_ticks"):
    def fn(s, item):
        ticks = num(s.get(field))
        hz = num(s.get("hz"))
        if ticks is None or hz is None or hz <= 0:
            return None
        return ticks * 1000.0 / hz
    return fn


def make_num_value(field):
    return lambda s, item: num(s.get(field))


def validate_dataset(rows):
    problems = []
    for item in rows:
        row = item["plan"]
        if not item["chosen"]:
            problems.append({"run_id": row["run_id"], "problem": "no_passing_attempt"})
            continue
        ch = item["chosen"]
        m, c = ch["manifest"], ch["checks"]
        if c.get("expected_mask") != m.get("expected_mask"):
            problems.append({"run_id": row["run_id"], "problem": "mask_manifest_mismatch"})
        actual_masks = set(c.get("actual_masks") or [])
        if actual_masks != {str(c.get("expected_mask"))}:
            problems.append({"run_id": row["run_id"], "problem": "mask_mismatch"})
        if len(actual_masks) > 1:
            problems.append({"run_id": row["run_id"], "problem": "multiple_masks"})
        # duplicate exact sample identity check (observer rows use observer_index)
        seen = set()
        for s in ch["samples"]:
            if str(s.get("hz", "NA")) != "NA":
                hz = num(s.get("hz"))
                if hz is None or hz <= 0:
                    problems.append({"run_id": row["run_id"], "problem": "invalid_hz"})
                    break
            key = (s.get("experiment"), s.get("case_id"), s.get("round"), s.get("warmup"),
                   s.get("phase"), s.get("op_id"), s.get("observer_index"))
            if key in seen:
                problems.append({"run_id": row["run_id"], "problem": "duplicate_sample"})
                break
            seen.add(key)
        if len(ch["samples"]) == 0:
            problems.append({"run_id": row["run_id"], "problem": "missing_samples"})
    return problems


def table(headers, rows, path):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", newline="") as f:
        w = csv.DictWriter(f, fieldnames=headers, lineterminator="\n")
        w.writeheader()
        for r in rows:
            w.writerow(r)


def svg_chart(title, series, x_labels=None, y_label="", width=920, height=454):
    from html import escape
    colors = ["#086f70","#bb4d24","#3f56b3","#8e4286","#607d32","#5b6986"]
    series = [(name,sorted((x,y) for x,y in pts if y is not None)) for name,pts in series]
    data = [pair for name,pts in series for pair in pts]
    if not data:
        raise ValueError("Empty series: "+title)
    xs = sorted({x for x,y in data})
    labels = xs if len(xs)<=10 else xs[::math.ceil(len(xs)/9)]
    if xs[-1] not in labels: labels.append(xs[-1])
    low,high=min(0,min(y for x,y in data)),max(0,max(y for x,y in data))
    high=max(high,low+1e-8) if high!=low else low+1
    def fx(x):
        return 84+600*xs.index(x)/max(1,len(xs)-1)
    def fy(y):
        return 380-280*(y-low)/(high-low)
    svg=[f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}" height="{height}">',
         '<rect width="100%" height="100%" fill="#fbfcfd"/><g font-family="Arial,sans-serif" fill="#203342">',
         f'<text x="30" y="42" font-size="22" font-weight="bold">{escape(title)}</text>',
         f'<text x="84" y="76" font-size="13">{escape(y_label)}</text>']
    for n in range(6):
        y=low+(high-low)*n/5
        svg.append(f'<path d="M84 {fy(y)}h600" stroke="#dce5ec"/><text x="72" y="{fy(y)+4}" text-anchor="end" font-size="12">{y:.4g}</text>')
    for x in labels:
        svg.append(f'<text x="{fx(x)}" y="408" text-anchor="middle" font-size="13">{x}</text>')
    for i,(name,pts) in enumerate(series):
        color=colors[i%len(colors)]
        coords=" ".join(f"{fx(x):.2f},{fy(y):.2f}" for x,y in pts)
        dash='stroke-dasharray="5 4"' if name.startswith("theory") else ""
        svg.append(f'<polyline points="{coords}" stroke-width="2.4" stroke="{color}" fill="none" {dash}/>')
        for x,y in pts:
            svg.append(f'<circle cx="{fx(x)}" cy="{fy(y)}" r="3.8" fill="{color}"><title>{escape(name)} ({x}, {y:.6g})</title></circle>')
        svg.append(f'<circle cx="722" cy="{112+30*i}" r="5" fill="{color}"/><text x="737" y="{116+30*i}" font-size="13">{escape(name)}</text>')
    return "\n".join(svg+["</g></svg>"])


def build_e1(rows, out):
    # keys: (mode, N, weight)
    vals = defaultdict(dict)
    blocks = sorted({int(i["plan"]["block"]) for i in rows if i["plan"]["experiment"] == "E1" and i["chosen"]})
    for b in blocks:
        boot = defaultdict(lambda: defaultdict(list))
        for item in rows:
            if item["plan"]["experiment"] != "E1" or int(item["plan"]["block"]) != b or not item["chosen"]:
                continue
            var = item["plan"]["variant"]
            for s in measured(item["chosen"]["samples"], ["sample"]):
                key = (s.get("mode"), int(num(s.get("members_b")) or 0), int(num(s.get("weight")) or 0))
                boot[var][key].append(s)
        for var in ("flat", "fair"):
            for key, ss in boot[var].items():
                ticks = [num(x.get("a_ticks")) or 0 for x in ss]
                ticks_b = [num(x.get("b_ticks")) or 0 for x in ss]
                ticks_o = [num(x.get("ordinary_ticks")) or 0 for x in ss]
                ta, tb, to = statistics.median(ticks), statistics.median(ticks_b), statistics.median(ticks_o)
                tot = ta + tb + to
                if tot <= 0:
                    continue
                w = key[2]
                shares = [ta / tot / w, tb / tot, to / tot]
                jain = sum(shares) ** 2 / (3 * sum(x * x for x in shares)) if sum(x * x for x in shares) else None
                med_wa = med([num(x.get("max_wait_a_ms")) for x in ss])
                med_wb = med([num(x.get("max_wait_b_ms")) for x in ss])
                med_wo = med([num(x.get("max_wait_o_ms")) for x in ss])
                vals[(var, key)][b] = {
                    "share_a": ta / tot * 100, "share_b": tb / tot * 100, "share_o": to / tot * 100,
                    "jain": jain, "max_wait_a_ms": med_wa, "max_wait_b_ms": med_wb,
                    "max_wait_o_ms": med_wo,
                    "iterations": (med([num(x.get("a_iterations")) for x in ss]) or 0)
                    + (med([num(x.get("b_iterations")) for x in ss]) or 0),
                }
        # Paired fair vs flat for the shared weight=1 cases.
        for key in boot["fair"]:
            if key in boot["flat"] and key[2] == 1:
                f = vals[("fair", key)].get(b)
                fl = vals[("flat", key)].get(b)
                if f and fl:
                    vals[("pair", key)][b] = {"diff_jain": f["jain"] - fl["jain"],
                                               "diff_max_wait_b_ms": (f["max_wait_b_ms"] or 0) - (fl["max_wait_b_ms"] or 0)}
    summary = []
    for (var, key), by_b in sorted(vals.items(), key=lambda kv: str(kv[0])):
        if var == "pair":
            continue
        mode, n, w = key
        for metric in ("share_a", "share_b", "share_o", "jain", "max_wait_a_ms", "max_wait_b_ms", "max_wait_o_ms"):
            xs = [by_b[b][metric] for b in sorted(by_b) if by_b[b].get(metric) is not None]
            if not xs:
                continue
            summary.append({"experiment": "E1", "variant": var, "mode": mode, "members_b": n,
                            "weight": w, "metric": metric, "blocks": len(xs),
                            "median": statistics.median(xs),
                            "ci_low": bootstrap_ci(xs)[0], "ci_high": bootstrap_ci(xs)[1]})
    # chart curves for weight 1
    series = []
    for var in ("flat", "fair"):
        for mode in ("yield", "burn"):
            pts = []
            for (v, key), by_b in vals.items():
                if v == var and key[0] == mode and key[2] == 1:
                    s_b = med([by_b[b]["share_b"] for b in by_b])
                    if s_b is not None:
                        pts.append((key[1], s_b))
            if pts:
                series.append((f"{var}-{mode}", sorted(pts)))
    # theoretical shares: fair weight 1 all 33.3; flat starvation not drawable as line
    series.append(("theory-equal", [(n, 100 / 3) for n in (1, 4, 8, 16, 32, 64)]))
    (out / "charts").mkdir(exist_ok=True)
    (out / "charts/E1_group_shares.svg").write_text(
        svg_chart("E1 group B CPU share (%) vs members", series, y_label="share %"))
    table(["experiment", "variant", "mode", "members_b", "weight", "metric", "blocks", "median", "ci_low", "ci_high"],
          summary, out / "charts/E1_median.csv")
    return {"rows": summary, "paired": [
        {"key": f"{k[0]}-{k[1]}-w{k[2]}", **pair_contrast(
            {b: v.get("jain") for b, v in vals[("flat", k)].items()},
            {b: v.get("jain") for b, v in vals[("fair", k)].items()})}
        for v, k in vals if v=="fair" and ("flat", k) in vals]}


def build_e2(rows, out):
    metric = make_time_value("elapsed_ticks")
    def key_fn(s, item):
        if s.get("phase") != "reply":
            return None
        return (int(num(s.get("chain")) or 0), int(num(s.get("interferers")) or 0),
                int(num(s.get("parallel")) or 1))
    # variant maps per case key
    per_variant = {}
    for var in ("fifo", "boost", "handoff"):
        sel = [i for i in rows if i["plan"]["experiment"] == "E2" and i["plan"]["variant"] == var]
        def keyvar(s, item, var=var):
            k = key_fn(s, item)
            return k
        mp = per_block_medians(sel, keyvar, metric, ["reply"])
        per_variant[var] = mp
    pairs = []
    heat = []
    for contrast, (a, b) in {"boost-fifo": ("fifo", "boost"), "handoff-boost": ("boost", "handoff"),
                             "handoff-fifo": ("fifo", "handoff")}.items():
        mb, me = per_variant[a], per_variant[b]
        keys = sorted({c for m in mb.values() for c in m} & {c for m in me.values() for c in m})
        for k in keys:
            base_map = {blk: mb[blk].get(k) for blk in mb if k in mb[blk]}
            exp_map = {blk: me[blk].get(k) for blk in me if k in me[blk]}
            st = pair_contrast(base_map, exp_map, time_reduction=True)
            row = {"experiment": "E2", "contrast": contrast, "chain": k[0], "interferers": k[1],
                   "parallel": k[2], **{x: st[x] for x in st if x != "diffs"}}
            pairs.append(row)
            if k[2] == 1:
                heat.append(row)
    table(["experiment", "contrast", "chain", "interferers", "parallel", "pairs", "median_base",
           "median_exp", "median_diff", "median_reduction_pct", "ci_low", "ci_high", "conclusion"],
          pairs, out / "charts/E2_pairs.csv")
    # simple heatmap SVG
    masks = [c for c in ("boost-fifo", "handoff-boost") if any(r["contrast"] == c for r in heat)]
    chains = sorted({r["chain"] for r in heat}) or [1, 3, 8]
    inters = sorted({r["interferers"] for r in heat}) or [0, 3, 8]
    cell = 80
    width = 220 + cell * len(inters) * max(1, len(masks))
    height = 100 + cell * len(chains)
    svg = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}">',
           '<rect width="100%" height="100%" fill="#fff"/>',
           '<text x="20" y="28" font-family="sans-serif" font-size="18">E2 paired reply latency delta (ms, negative is faster)</text>']
    lookup = {(r["contrast"], r["chain"], r["interferers"]): r["median_diff"] for r in heat}
    maxabs = max([abs(v) for v in lookup.values() if v is not None] + [1.0])
    for mi, contrast in enumerate(masks):
        x0 = 150 + mi * cell * len(inters)
        svg.append(f'<text x="{x0}" y="55" font-family="sans-serif" font-size="13">{contrast}</text>')
        for xi, inter in enumerate(inters):
            svg.append(f'<text x="{x0 + xi*cell + 8}" y="76" font-family="sans-serif" font-size="11">I{inter}</text>')
        for yi, ch in enumerate(chains):
            if mi==0: svg.append(f'<text x="80" y="{96 + yi*cell + 30}" font-family="sans-serif" font-size="12">L{ch}</text>')
            for xi, inter in enumerate(inters):
                v = lookup.get((contrast, ch, inter))
                if v is None:
                    color, text = "#eeeeee", "NA"
                else:
                    frac = min(1.0, abs(v) / maxabs)
                    color = f"rgb({int(255*(1-frac)+220*frac)},{int(255*(1-frac*0.3))},{int(255*(1-frac*0.3))})"
                    if v < 0:
                        color = f"rgb({int(255-120*frac)},235,222)"
                    text = fmt(v, 2)
                svg.append(f'<rect x="{x0 + xi*cell}" y="{84 + yi*cell}" width="{cell-2}" height="{cell-2}" fill="{color}" stroke="#999"/>')
                svg.append(f'<text x="{x0 + xi*cell + 8}" y="{84 + yi*cell + 40}" font-family="sans-serif" font-size="11">{text}</text>')
    svg.append("</svg>")
    (out / "charts/E2_chain_interference_heatmap.svg").write_text("\n".join(svg))
    table(["experiment", "contrast", "chain", "interferers", "parallel", "pairs", "median_diff", "median_base", "median_exp", "median_reduction_pct", "ci_low", "ci_high", "conclusion"],
          heat, out / "charts/E2_heatmap.csv")
    return {"pairs": pairs}


def build_e3(rows, out):
    frames = {}
    times = {}
    for var in ("copy", "cow"):
        sel = [i for i in rows if i["plan"]["experiment"] == "E3" and i["plan"]["variant"] == var]
        def key_fn(s, item):
            if s.get("phase") != "branch":
                return None
            return (int(num(s.get("pages")) or 0), int(num(s.get("branches")) or 0),
                    int(num(s.get("dirty_pages")) or 0))
        frames[var] = per_block_medians(sel, key_fn, make_num_value("frames_written"), ["branch"])
        times[var] = per_block_medians(sel, key_fn, make_time_value("elapsed_ticks"), ["branch"])
    pairs = []
    data_rows = []
    keys = sorted({k for m in frames["copy"].values() for k in m} |
                  {k for m in frames["cow"].values() for k in m})
    for k in keys:
        for metric, maps, red in (("frames_written", frames, False), ("elapsed_ms", times, True)):
            a = {b: maps["copy"][b][k] for b in maps["copy"] if k in maps["copy"][b]}
            e = {b: maps["cow"][b][k] for b in maps["cow"] if k in maps["cow"][b]}
            st = pair_contrast(a, e, time_reduction=red)
            pairs.append({"experiment": "E3", "contrast": "cow-copy", "pages": k[0],
                          "branches": k[1], "dirty_pages": k[2], "metric": metric,
                          **{x: st[x] for x in st if x != "diffs"}})
        data_rows.append({"pages": k[0], "branches": k[1], "dirty_pages": k[2],
                          "copy_frames": med([frames["copy"][b].get(k) for b in frames["copy"]]),
                          "cow_frames": med([frames["cow"][b].get(k) for b in frames["cow"]]),
                          "copy_ms": med([times["copy"][b].get(k) for b in times["copy"]]),
                          "cow_ms": med([times["cow"][b].get(k) for b in times["cow"]])})
    table(["experiment", "contrast", "pages", "branches", "dirty_pages", "metric", "pairs", "median_base",
           "median_exp", "median_diff", "median_reduction_pct", "ci_low", "ci_high", "conclusion"],
          pairs, out / "charts/E3_pairs.csv")
    table(["pages", "branches", "dirty_pages", "copy_frames", "cow_frames", "copy_ms", "cow_ms"],
          data_rows, out / "charts/E3_curves.csv")
    # charts for B=4 across P=8 and all P dirty fraction for B=4
    for metric, label, fname in (("frames_written", "unique path frames", "E3_frames_vs_dirty.svg"),
                                 ("elapsed_ms", "elapsed ms", "E3_time_vs_dirty.svg")):
        series = []
        for var in ("copy", "cow"):
            pts = []
            for row in data_rows:
                if row["branches"] == 4 and row["pages"] == 8:
                    frac = row["dirty_pages"] / row["pages"]
                    val = row.get(f"{var}_{'frames' if metric == 'frames_written' else 'ms'}")
                    if val is not None:
                        pts.append((round(frac, 3), val))
            series.append((var, sorted(pts)))
        (out / "charts" / fname).write_text(svg_chart(f"E3 {label} vs dirty fraction (P=8,B=4)", series, y_label=label))
    return {"pairs": pairs}


def build_e4(rows, out):
    # Matrix updates and fanout separately
    per_variant = {}
    for var in ("indexed", "live"):
        sel = [i for i in rows if i["plan"]["experiment"] == "E4" and i["plan"]["variant"] == var]
        def key_fn(s, item):
            if s.get("phase") != "update":
                return None
            return (int(num(s.get("files")) or 0), int(num(s.get("hit_ratio")) or 0))
        per_variant[var] = {
            "elapsed": per_block_medians(sel, key_fn, make_time_value("elapsed_ticks"), ["update"]),
            "write": per_block_medians(sel, key_fn, make_time_value("write_ticks"), ["update"]),
            "read": per_block_medians(sel, key_fn, make_time_value("read_ticks"), ["update"]),
            "full_queries": per_block_medians(sel, key_fn, make_num_value("full_queries"), ["update"]),
            "candidates": per_block_medians(sel, key_fn, make_num_value("candidates"), ["update"]),
            "pred_evals": per_block_medians(sel, key_fn, make_num_value("pred_evals"), ["update"]),
            "deliveries": per_block_medians(sel, key_fn, make_num_value("deliveries"), ["update"]),
            "resyncs": per_block_medians(sel, key_fn, make_num_value("resyncs"), ["update"]),
        }
    pairs = []
    keys = sorted({k for m in per_variant["indexed"]["elapsed"].values() for k in m} |
                  {k for m in per_variant["live"]["elapsed"].values() for k in m})
    for k in keys:
        for metric in ("elapsed", "write", "read", "full_queries", "candidates", "pred_evals",
                       "deliveries", "resyncs"):
            maps = per_variant
            a = {b: maps["indexed"][metric][b][k] for b in maps["indexed"][metric] if k in maps["indexed"][metric][b]}
            e = {b: maps["live"][metric][b][k] for b in maps["live"][metric] if k in maps["live"][metric][b]}
            st = pair_contrast(a, e, time_reduction=metric in ("elapsed", "write", "read"))
            pairs.append({"experiment": "E4", "contrast": "live-indexed", "files": k[0],
                          "hit_ratio": k[1], "metric": metric,
                          **{x: st[x] for x in st if x != "diffs"}})
    # Fanout comparison live/indexed by readers config
    fan = defaultdict(lambda: defaultdict(list))
    fan_blocks = defaultdict(lambda: defaultdict(lambda: defaultdict(list)))
    for item in rows:
        if item["plan"]["experiment"] != "E4" or not item["chosen"]:
            continue
        var = item["plan"]["variant"]
        blk = int(item["plan"]["block"])
        for s in measured(item["chosen"]["samples"], ["fanout"]):
            rd = int(num(s.get("readers")) or 0)
            mode = s.get("fanout_mode", "")
            case = f"{mode}-{rd}"
            val = (num(s.get("elapsed_ticks")) or 0) * 1000.0 / max(1.0, num(s.get("hz")) or 1.0)
            fan_blocks[var][case][blk].append(val)
            fan[(var, case)]["hits"].append(num(s.get("hits")))
    fan_summary = []
    for var in ("indexed", "live"):
        for case in sorted({c for v, c in fan if v == var}):
            vals = [statistics.median(fan_blocks[var][case][b]) for b in fan_blocks[var][case]]
            fan_summary.append({"experiment": "E4", "variant": var, "fanout_case": case,
                                "blocks": len(vals), "median_ms": med(vals),
                                "median_hits_per_write": med(fan[(var, case)]["hits"])})
    table(["experiment", "contrast", "files", "hit_ratio", "metric", "pairs", "median_base",
           "median_exp", "median_diff", "median_reduction_pct", "ci_low", "ci_high", "conclusion"],
          pairs, out / "charts/E4_pairs.csv")
    table(["experiment", "variant", "fanout_case", "blocks", "median_ms", "median_hits_per_write"],
          fan_summary, out / "charts/E4_fanout.csv")
    # Slow operation flags (>100ms or 10x boot-case median)
    slow = []
    for item in rows:
        if item["plan"]["experiment"] != "E4" or not item["chosen"]:
            continue
        var, blk = item["plan"]["variant"], int(item["plan"]["block"])
        upd = measured(item["chosen"]["samples"], ["update"])
        groups = defaultdict(list)
        for s in upd:
            groups[(s.get("files"), s.get("hit_ratio"))].append(s)
        for key, ss in groups.items():
            ms_vals = [(num(s.get("elapsed_ticks")) or 0) * 1000.0 / max(1.0, num(s.get("hz")) or 1.0) for s in ss]
            m = statistics.median(ms_vals) if ms_vals else 0
            for index, (s, ms) in enumerate(zip(ss, ms_vals)):
                if ms > 100 or (m > 0 and ms > 10 * m):
                    # Reconstruct the input ID from the deterministic E4Gen sequence.
                    target = int(key[0])
                    file_id = target if s["target_toggle"]=="1" else 1 + (
                        (index % 100)*37 + int(s["seed"])*11 + int(s["round"])) % (target-1)
                    slow.append({"file_id":file_id, "target_toggle":s["target_toggle"],"run_id": item["plan"]["run_id"], "variant": var, "block": blk,
                                 "op_id": s.get("op_id"), "files": key[0], "hit_ratio": key[1],
                                 "elapsed_ms": ms, "boot_case_median_ms": m,
                                 "write_ticks": s.get("write_ticks"), "read_ticks": s.get("read_ticks"),
                                 "start_tick": s.get("start_tick"), "end_tick": s.get("end_tick")})
    table(["run_id", "variant", "block", "op_id", "files", "hit_ratio", "file_id", "target_toggle", "elapsed_ms",
           "boot_case_median_ms", "write_ticks", "read_ticks", "start_tick", "end_tick"],
          slow, out / "charts/E4_slow_ops.csv")
    # charts: elapsed/read/write vs files for ratio 10
    series_w, series_r, series_t = [], [], []
    for var in ("indexed", "live"):
        for metric, bucket in (("write", series_w), ("read", series_r), ("elapsed", series_t)):
            pts = []
            for b, kv in per_variant[var][metric].items():
                for k, v in kv.items():
                    if k[1] == 10:
                        pts.append((k[0], v))
            if pts:
                by_x = defaultdict(list)
                for x, y in pts:
                    by_x[x].append(y)
                bucket.append((var+" "+metric, sorted((x, med(ys)) for x, ys in by_x.items())))
    (out / "charts/E4_updates.svg").write_text(
        svg_chart("E4 per-update ms vs files (10% hit)", series_t + series_w + series_r, y_label="ms"))
    for label, series in (("read",series_r),("write",series_w),("total",series_t)):
        (out/f"charts/E4_{label}.svg").write_text(
            svg_chart(f"E4 {label} time vs file count (10% hit)",series,y_label="ms"))
    # log latency distribution using 2-decimal bins
    hist = defaultdict(int)
    by_variant = defaultdict(lambda: defaultdict(int))
    for item in rows:
        if item["plan"]["experiment"] != "E4" or not item["chosen"]:
            continue
        var = item["plan"]["variant"]
        for s in measured(item["chosen"]["samples"], ["update"]):
            ms = (num(s.get("elapsed_ticks")) or 0) * 1000.0 / max(1.0, num(s.get("hz")) or 1.0)
            b = round(math.log10(max(ms, 1e-4)), 1)
            by_variant[var][b] += 1
            hist[b] += 1
    svg = ['<svg xmlns="http://www.w3.org/2000/svg" width="760" height="440">',
           '<rect width="100%" height="100%" fill="#fff"/>',
           '<text x="24" y="28" font-family="sans-serif" font-size="18">E4 update latency distribution (log10 ms bins, includes outlier ops)</text>']
    all_bins = [b/10 for b in range(round(min(hist)*10), round(max(hist)*10)+1)] if hist else []
    if all_bins:
        maxc = max(hist.values())
        bw = (700) / max(1, len(all_bins))
        for i, b in enumerate(all_bins):
            h = 320 * hist[b] / maxc
            x = 40 + i * bw
            svg.append(f'<rect x="{x:.1f}" y="{390-h:.1f}" width="{max(1,bw-2):.1f}" height="{h:.1f}" fill="#60a5fa"/>')
            if i % max(1, len(all_bins)//10) == 0:
                svg.append(f'<text x="{x:.1f}" y="410" font-family="sans-serif" font-size="10">10^{b}</text>')
    else:
        svg.append('<text x="24" y="72" font-family="sans-serif" font-size="13">数据不足</text>')
    svg.append("</svg>")
    (out / "charts/E4_latency_log.svg").write_text("\n".join(svg))
    table(["log10_ms_bin", "count"], [{"log10_ms_bin": b, "count": hist[b]} for b in all_bins],
          out / "charts/E4_latency_hist.csv")
    return {"pairs": pairs, "fanout": fan_summary, "slow_ops": len(slow), "slow_examples": slow[:20]}


def build_e5(rows, out):
    pairs = []
    maps = {}
    for var in ("scan", "index"):
        sel = [i for i in rows if i["plan"]["experiment"] == "E5" and i["plan"]["variant"] == var]
        def key_fn(s, item):
            if s.get("phase") != "delivery":
                return None
            return (int(num(s.get("agents")) or 0), int(num(s.get("hit_subscribers")) or 0))
        maps[var] = {}
        for metric in ("noise_candidates", "target_candidates", "target_wakeups", "target_dropped",
                       "noise_write_ticks", "target_write_ticks", "wake_ticks",
                       "latency_p50_ms", "latency_max_ms"):
            if metric.endswith("_ticks"):
                fn = make_time_value(metric)
            else:
                fn = make_num_value(metric)
            maps[var][metric] = per_block_medians(sel, key_fn, fn, ["delivery"])
    keys = sorted({k for m in maps["index"]["noise_candidates"].values() for k in m} |
                  {k for m in maps["scan"]["noise_candidates"].values() for k in m})
    for k in keys:
        for metric in maps["index"]:
            if k[1]==0 and (metric.startswith("latency") or metric=="wake_ticks"):
                continue
            a = {b: maps["scan"][metric][b][k] for b in maps["scan"][metric] if k in maps["scan"][metric][b]}
            e = {b: maps["index"][metric][b][k] for b in maps["index"][metric] if k in maps["index"][metric][b]}
            st = pair_contrast(a, e, time_reduction=metric.endswith("_ticks") or "latency" in metric)
            pairs.append({"experiment": "E5", "contrast": "index-scan", "agents": k[0],
                          "hit_subscribers": k[1], "metric": metric,
                          **{x: st[x] for x in st if x != "diffs"}})
    table(["experiment", "contrast", "agents", "hit_subscribers", "metric", "pairs", "median_base",
           "median_exp", "median_diff", "median_reduction_pct", "ci_low", "ci_high", "conclusion"],
          pairs, out / "charts/E5_pairs.csv")
    # heartbeat summary rows
    hb = []
    for item in rows:
        if item["plan"]["experiment"] != "E5" or not item["chosen"]:
            continue
        for s in item["chosen"]["samples"]:
            if s.get("phase") == "heartbeat":
                hb.append({"run_id": item["plan"]["run_id"], "variant": item["plan"]["variant"],
                           "status": s.get("status"), **{k: s.get(k) for k in (
                               "observers", "queries", "plans_after", "subs_after", "beats_after",
                               "max_merged_cycles", "sum_cycles", "counted")}})
    table(["run_id", "variant", "status", "observers", "queries", "plans_after", "subs_after",
           "beats_after", "max_merged_cycles", "sum_cycles", "counted"], hb,
          out / "charts/E5_heartbeat.csv")
    series_c, series_l = [], [], 
    for var in ("scan", "index"):
        pts_c, pts_l = [], []
        for k in keys:
            if k[1] == k[0]:
                val = med([maps[var]["noise_candidates"][b].get(k) for b in maps[var]["noise_candidates"]])
                if val is not None:
                    pts_c.append((k[0], val))
                lat = med([maps[var]["latency_p50_ms"][b].get(k) for b in maps[var]["latency_p50_ms"]])
                if lat is not None:
                    pts_l.append((k[0], lat))
        series_c.append((f"{var}-noise candidates", sorted(set(pts_c))))
        series_l.append((f"{var}-all hits", sorted(set(pts_l))))
        sparse = [(k[0],med([d.get(k) for d in maps[var]["latency_p50_ms"].values()]))
                  for k in keys if k[1]==1]
        series_l.append((f"{var}-one hit", sparse))
    (out / "charts/E5_candidates_split.svg").write_text(
        svg_chart("E5 candidates visited by irrelevant writes", series_c, y_label="candidate PCBs"))
    (out / "charts/E5_latency_split.svg").write_text(
        svg_chart("E5 event to wait return vs group size", series_l, y_label="ms"))
    return {"pairs": pairs, "heartbeat": hb}


def build_e6(rows, out):
    wm = []
    checks = []
    for item in rows:
        if item["plan"]["experiment"] != "E6" or not item["chosen"]:
            continue
        rid, var, blk = item["plan"]["run_id"], item["plan"]["variant"], item["plan"]["block"]
        for s in item["chosen"]["samples"]:
            if s.get("phase") == "watermark":
                wm.append({"run_id": rid, "block": blk, "variant": var,
                           "subphase": s.get("subphase"), "round": s.get("round"),
                           **{k: s.get(k) for k in (
                               "live_agents", "wait_edges", "watch_entries", "live_plans",
                               "live_subs", "snapshot_objects", "heartbeats", "domains",
                               "capabilities", "frames_available", "path_frames",
                               "own_shared_pages")}})
            elif s.get("phase") == "check":
                checks.append({"run_id": rid, "case_id": s.get("case_id"), "status": s.get("status"),
                               "errno": s.get("errno"), "expected_errno": s.get("expected_errno")})
    cols = ["live_agents", "wait_edges", "watch_entries", "live_plans", "live_subs",
            "snapshot_objects", "heartbeats", "domains", "capabilities",
            "frames_available", "path_frames", "own_shared_pages"]
    table(["run_id", "block", "variant", "subphase", "round"] + cols, wm,
          out / "charts/E6_watermarks.csv")
    table(["run_id", "case_id", "status", "errno", "expected_errno"], checks,
          out / "charts/E6_checks.csv")
    # trend per round for query phase
    by_round = defaultdict(lambda: defaultdict(list))
    for r in wm:
        if r["subphase"] == "query":
            rd = int(num(r["round"]) or 0)
            for c in cols:
                v = num(r.get(c))
                if v is not None:
                    by_round[c][rd].append(v)
    series = [(c, sorted((rd, med(vs)) for rd, vs in by_round[c].items()))
              for c in ("live_subs", "live_plans", "snapshot_objects", "heartbeats", "frames_available")]
    baseline = series[-1][1][0][1]
    series[-1] = ("free frames (change)",[(x,y-baseline) for x,y in series[-1][1]])
    (out / "charts/E6_watermarks.svg").write_text(
        svg_chart("E6 object/watermark trend every 50 query cycles", series, y_label="count / frames"))
    return {"watermark_rows": len(wm), "checks": checks,
            "failed_checks": [c for c in checks if c["status"] != "ok"]}


def build_e7(rows, out):
    # per block medians per mask
    by_block = defaultdict(lambda: defaultdict(list))
    digest_ok = []
    basic = defaultdict(lambda: defaultdict(list))
    for item in rows:
        if item["plan"]["experiment"] != "E7" or not item["chosen"]:
            continue
        var = item["plan"]["variant"]
        if not var.lower().startswith("mask"):
            continue
        mask = int(var[4:])
        blk = int(item["plan"]["block"])
        for s in item["chosen"]["samples"]:
            if s.get("phase") == "round" and s.get("warmup") != "1" and s.get("status") == "ok":
                ms = (num(s.get("elapsed_ticks")) or 0) * 1000.0 / max(1.0, num(s.get("hz")) or 1.0)
                by_block[blk][mask].append(ms)
                basic[blk][mask].append({
                    "elapsed_ms": ms,
                    "reports_per_s": (num(s.get("valid_reports")) or 0) * 1000.0 / max(ms, 1e-9),
                    "valid_reports": num(s.get("valid_reports")),
                    "full_queries": num(s.get("full_queries")),
                    "peak_frames": num(s.get("peak_frames")),
                    "fork_copy_bytes": num(s.get("fork_copy_bytes")),
                    "inherit_prop": num(s.get("inherit_prop")),
                    "valid_handoffs": num(s.get("valid_handoffs")),
                    "digest": s.get("digest"),
                })
    med_mask = defaultdict(dict)
    for blk in sorted(by_block):
        for mask, vals in by_block[blk].items():
            med_mask[mask][blk] = statistics.median(vals)
    contrasts = [("7-0", 0, 7)]
    for bit, name in ((1, "A"), (2, "B"), (4, "C")):
        contrasts.append((f"7-{7-bit}", 7 - bit, 7))
    # equal-weight marginal average across the four switches of the other factors
    factor_rows = []
    for bit, name in ((1, "A"), (2, "B"), (4, "C")):
        per_block_avg = []
        for blk in sorted({b for v in med_mask.values() for b in v}):
            vals = []
            for base_mask in range(8):
                if base_mask & bit:
                    continue
                on_mask = base_mask | bit
                if base_mask in med_mask and on_mask in med_mask:
                    b0 = med_mask[base_mask].get(blk)
                    b1 = med_mask[on_mask].get(blk)
                    if b0 is not None and b1 is not None:
                        vals.append(b1 - b0)
            if len(vals) == 4:
                per_block_avg.append(sum(vals) / 4.0)
        if per_block_avg:
            lo, hi = bootstrap_ci(per_block_avg)
            factor_rows.append({"experiment": "E7", "metric": "elapsed_ms", "factor": name,
                                "blocks": len(per_block_avg), "median_equal_weight_diff_ms": statistics.median(per_block_avg),
                                "ci_low": lo, "ci_high": hi,
                                "conclusion": "收益未证实" if lo <= 0 <= hi or len(per_block_avg) < 2 else
                                ("开启更快" if statistics.median(per_block_avg) < 0 else "开启更慢")})
    pairs = []
    for name, a, e in contrasts:
        for metric, getter in (
            ("elapsed_ms", lambda b, m: m),
            ("reports_per_s", None),
        ):
            if metric == "elapsed_ms":
                mp_a = {b: med_mask[a].get(b) for b in med_mask.get(a, {})}
                mp_e = {b: med_mask[e].get(b) for b in med_mask.get(e, {})}
            else:
                # reports per second is inverse; compute from medians per boot
                boot_r = defaultdict(dict)
                for blk in basic:
                    for mask, rows_list in basic[blk].items():
                        boot_r[mask][blk] = statistics.median([r["reports_per_s"] for r in rows_list])
                mp_a = boot_r.get(a, {})
                mp_e = boot_r.get(e, {})
            st = pair_contrast(mp_a, mp_e, time_reduction=(metric == "elapsed_ms"))
            pairs.append({"experiment": "E7", "contrast": name, "metric": metric,
                          **{x: st[x] for x in st if x != "diffs"}})
    # summaries per mask per boot for basic table
    mask_rows = []
    for mask in range(8):
        vals = {k: [] for k in ("elapsed_ms", "reports_per_s", "full_queries", "peak_frames",
                                "fork_copy_bytes", "valid_reports", "inherit_prop")}
        for blk in basic:
            if mask in basic[blk]:
                rows_list = basic[blk][mask]
                vals["elapsed_ms"].append(statistics.median([r["elapsed_ms"] for r in rows_list]))
                vals["reports_per_s"].append(statistics.median([r["reports_per_s"] for r in rows_list]))
                for k in ("full_queries", "peak_frames", "fork_copy_bytes", "inherit_prop"):
                    vals[k].append(med([r[k] for r in rows_list]))
                vals["valid_reports"].append(med([r["valid_reports"] for r in rows_list]))
        mask_rows.append({"mask": mask, **{k: med(v) for k, v in vals.items()}})
    table(["experiment", "contrast", "metric", "pairs", "median_base", "median_exp",
           "median_diff", "median_reduction_pct", "ci_low", "ci_high", "conclusion"],
          pairs, out / "charts/E7_pairs.csv")
    table(["experiment", "metric", "factor", "blocks", "median_equal_weight_diff_ms", "ci_low", "ci_high", "conclusion"],
          factor_rows, out / "charts/E7_factors.csv")
    table(["mask", "elapsed_ms", "reports_per_s", "full_queries", "peak_frames",
           "fork_copy_bytes", "valid_reports", "inherit_prop"], mask_rows,
          out / "charts/E7_masks.csv")
    (out / "charts/E7_ablation.svg").write_text(
        svg_chart("E7 median elapsed ms by ablation mask",
                  [("elapsed_ms", [(r["mask"], r["elapsed_ms"]) for r in mask_rows])], y_label="ms"))
    return {"pairs": pairs, "factors": factor_rows, "masks": mask_rows}


def make_report_md(out, summary, problems, failures):
    meta=summary["meta"]
    lines=["# P11 数据索引", "", f"有效启动 {meta['runs_with_passing_attempt']} / {meta['runs_planned']}，失败尝试 {len(failures)}。",
           "", "按启动块配对。表中差值为实验组减基线，时间降幅按每块基线归一化。置信区间按块重采样 10,000 次，种子为 20261226。",
           "", "## E7 协作巡检", "", "| 组别 | 基线 ms | 实验 ms | 配对差 ms | 差值 95% 区间 |", "|---|---:|---:|---:|---:|"]
    for row in summary.get("E7",{}).get("pairs",[]):
        if row["metric"]=="elapsed_ms" and row["pairs"]:
            lines.append("| {contrast} | {median_base:.3f} | {median_exp:.3f} | {median_diff:.3f} | [{ci_low:.3f}, {ci_high:.3f}] |".format(**row))
    lines+=["", "## 证据", "", "[启动清单](attempts.csv) · [失败尝试](failures.csv) · [完整配对](pairs.csv) · [原始记录索引](evidence_index.csv)", ""]
    for p in sorted((out/"charts").glob("*.svg")):
        lines.append(f"![{p.stem}](charts/{p.name})")
    (out/"REPORT.md").write_text("\n".join(lines)+"\n")


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--plan", required=True, type=Path)
    ap.add_argument("--input", required=True, type=Path)
    ap.add_argument("--out", required=True, type=Path)
    args = ap.parse_args()
    plan_rows = parse_plan(args.plan)
    rows, attempts = load_attempts(args.input.resolve(), plan_rows)
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    problems = validate_dataset(rows)
    # failures include every failed attempt and missing plan rows
    failures = []
    for item in rows:
        row = item["plan"]
        if not item["attempts"]:
            failures.append({"run_id": row["run_id"], "experiment": row["experiment"],
                             "attempt": "NA", "failure_reason": "missing_attempt"})
        for a in item["attempts"]:
            if not a["passed"]:
                failures.append({"run_id": row["run_id"], "experiment": row["experiment"],
                                 "attempt": a["attempt"], "failure_reason":
                                 a["checks"].get("failure_reason") or "quick_check_failed",
                                 "errors": "; ".join(a["checks"].get("errors", []))[:500],
                                 "wall_seconds": a["manifest"].get("wall_seconds"),
                                 "timed_out": a["manifest"].get("timed_out")})
    attempts_rows = []
    evidence_rows = []
    for a in attempts:
        m, c = a["manifest"], a["checks"]
        attempts_rows.append({
            "run_id": a["run_id"], "experiment": a["experiment"], "block": a["block"],
            "seed": a["seed"], "variant": a["variant"], "attempt": a["attempt"],
            "passed": a["passed"], "failure_reason": c.get("failure_reason", ""),
            "wall_seconds": m.get("wall_seconds"), "sample_count": c.get("sample_count", 0),
            "timed_out": m.get("timed_out"), "exit_code": m.get("exit_code"),
            "kernel_sha256": m.get("kernel_sha256"),
            "disk_before_sha256": m.get("disk_before_sha256"),
            "disk_after_sha256": m.get("disk_after_sha256"),
            "serial_sha256": m.get("serial_sha256"),
            "source_fingerprint": m.get("source_fingerprint"),
        })
        evidence_rows.append({
            "run_id": a["run_id"], "attempt": a["attempt"], "passed": a["passed"],
            "relative_dir": str(a["dir"].relative_to(args.input.resolve())).replace("\\", "/"),
            "sample_count": c.get("sample_count", 0), "serial_sha256": m.get("serial_sha256"),
        })
        # slim log with only boundary markers
        slim_dir = out / "slim_logs" / a["experiment"] / a["run_id"]
        slim_dir.mkdir(parents=True, exist_ok=True)
        log = a["dir"] / "serial.log"
        if log.is_file():
            keep = []
            for line in log.read_text(errors="replace").splitlines():
                if line.startswith(("P11_BEGIN", "P11_VERIFY", "P11_ERROR", "P11_END", "COLLAB_")):
                    keep.append(line)
            (slim_dir / f"attempt-{a['attempt']}.log").write_text("\n".join(keep) + ("\n" if keep else ""))
    table(["run_id", "experiment", "block", "seed", "variant", "attempt", "passed",
           "failure_reason", "wall_seconds", "sample_count", "timed_out", "exit_code",
           "kernel_sha256", "disk_before_sha256", "disk_after_sha256", "serial_sha256",
           "source_fingerprint"], attempts_rows, out / "attempts.csv")
    table(["run_id", "attempt", "passed", "relative_dir", "sample_count", "serial_sha256"],
          evidence_rows, out / "evidence_index.csv")
    table(["run_id", "experiment", "attempt", "failure_reason", "errors", "wall_seconds", "timed_out"],
          failures, out / "failures.csv")
    summary = {}
    summary["meta"] = {
        "plan": args.plan.name, "input": args.input.name, "blocks_in_plan":
            sorted({int(r["block"]) for r in plan_rows}),
        "attempts": len(attempts), "passed_attempts": sum(1 for a in attempts if a["passed"]),
        "failed_attempts": sum(1 for a in attempts if not a["passed"]),
        "runs_planned": len(plan_rows),
        "runs_with_passing_attempt": sum(1 for i in rows if i["chosen"]),
        "integrity_problems": problems,
    }
    builders = {"E1": build_e1, "E2": build_e2, "E3": build_e3, "E4": build_e4,
                "E5": build_e5, "E6": build_e6, "E7": build_e7}
    for eid, fn in builders.items():
        if any(i["plan"]["experiment"] == eid for i in rows):
            try:
                summary[eid] = fn(rows, out)
            except Exception as e:
                summary[eid] = {"error": f"{type(e).__name__}: {e}"}
                problems.append({"problem": f"{eid}_report_error", "detail": str(e)})
    # flatten pairs to summary CSV
    pair_rows = []
    for eid, data in summary.items():
        if not isinstance(data, dict):
            continue
        for p in data.get("pairs", []):
            pair_rows.append({k: v for k, v in p.items() if not isinstance(v, (list, dict))})
    if pair_rows:
        keys = []
        for p in pair_rows:
            for k in p:
                if k not in keys:
                    keys.append(k)
        table(keys, pair_rows, out / "pairs.csv")
    (out / "summary.json").write_text(json.dumps(summary, indent=2, ensure_ascii=False) + "\n")
    if not problems:
        make_report_md(out, summary, problems, failures)
    print(json.dumps({"meta": summary["meta"], "out": str(out)}, ensure_ascii=False, indent=2))
    return 1 if problems else 0


if __name__ == "__main__":
    raise SystemExit(main())
