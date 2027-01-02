#!/usr/bin/env python3
"""P18 archive builder: normalize existing E1-E12 evidence and new P18 batches
into output/rcore-P18, compute bootstrap summaries (10,000 resamples, seed
20270102) and write analysis tables.  Pure offline, standard library + pandas.
"""
from __future__ import annotations

import csv
import hashlib
import json
import random
import shutil
import statistics
from pathlib import Path

import pandas as pd

ROOT = Path(__file__).resolve().parents[4]
P18 = ROOT / "output/rcore-P18"
PKG = Path(r"C:\Users\LZX\Desktop\知弈AgentOS_rCore参赛版\E1-E12实验材料\E1-E6")
OLD = ROOT / "output/rcore-E7-12"
PLAN = ROOT / "output/rcore-plan"
SEED = 20270102
REPS = 10000


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def copy_file(src: Path, dst: Path):
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, dst)
    return dst


def bootstrap_ci(diffs, seed=SEED, reps=REPS):
    d = [float(x) for x in diffs]
    n = len(d)
    assert n >= 1
    rng = random.Random(seed)
    boot = sorted(statistics.median(rng.choices(d, k=n)) for _ in range(reps))
    return boot[int(0.025 * reps) - 1], boot[int(0.975 * reps) - 1]


def paired_summary(pairs: pd.DataFrame, *, experiment_id, baseline, trial, metric,
                   scenario_col="scenario", block_col="block_id", batch, unit="",
                   timing_scope="guest_clock", seed=SEED):
    """pairs: columns block_id, scenario, base, trial."""
    out = []
    for (scenario,), g in pairs.groupby([scenario_col], dropna=False):
        g = g.dropna(subset=["base", "trial"])
        if len(g) < 2:
            continue
        b, t = g["base"].astype(float), g["trial"].astype(float)
        diff = (t - b).tolist()
        lo, hi = bootstrap_ci(diff, seed=seed)
        out.append(dict(
            experiment_id=experiment_id, contrast=f"{trial} vs {baseline}",
            baseline=baseline, trial=trial, scenario=scenario, metric=metric,
            unit=unit, n_blocks=len(g), base_median=float(b.median()),
            trial_median=float(t.median()), paired_delta=float(statistics.median(diff)),
            low=lo, high=hi, faster=int(sum(x < 0 for x in diff)),
            higher=int(sum(x > 0 for x in diff)), ties=int(sum(x == 0 for x in diff)),
            ci_source=f"paired_block_bootstrap_10000_seed{seed}", seed=seed,
            batch=batch, timing_scope=timing_scope,
        ))
    return pd.DataFrame(out)


def _boot(diffs):
    rng = random.Random(SEED)
    d = [float(x) for x in diffs]
    boot = sorted(statistics.median(rng.choices(d, k=len(d))) for _ in range(REPS))
    return boot[int(0.025 * REPS) - 1], boot[int(0.975 * REPS) - 1]


def write_df(df: pd.DataFrame, path: Path):
    path.parent.mkdir(parents=True, exist_ok=True)
    df.to_csv(path, index=False, encoding="utf-8-sig")


def archive_e01():
    e = P18 / "E01"
    bm = pd.read_csv(PKG / "data/p11/results/52841a889272/block_medians.csv")
    copy_file(PKG / "data/p11/results/52841a889272/block_medians.csv", e / "raw/block_medians.csv")
    copy_file(PKG / "summary.csv", e / "raw/existing_summary.csv")
    d = bm[bm.experiment == "E1"]
    w = (d.pivot_table(index=["block", "case_id", "metric"], columns="variant",
                       values="value").reset_index())
    w = w.dropna(subset=["flat", "fair"]).rename(columns={"block": "block_id", "case_id": "scenario"})
    w["experiment_id"] = "E01"
    w["baseline"] = "flat"
    w["trial"] = "fair"
    w["batch"] = "P11_historical_10blocks"
    w = w.rename(columns={"flat": "base_value", "fair": "trial_value"})
    w["delta"] = w["trial_value"] - w["base_value"]
    write_df(w[["experiment_id", "batch", "block_id", "scenario", "metric",
                "baseline", "trial", "base_value", "trial_value", "delta"]],
             e / "samples.csv")
    rows = []
    for (scenario, metric), g in w.groupby(["scenario", "metric"]):
        unit = {"jain": "index", "max_wait_b_ms": "ms"}.get(metric, "%")
        rows.append(paired_summary(
            g[["block_id", "scenario", "base_value", "trial_value"]].rename(
                columns={"base_value": "base", "trial_value": "trial"}),
            experiment_id="E01", baseline="flat", trial="fair",
            metric=metric, batch="P11_historical_10blocks", unit=unit))
    summ = pd.concat(rows, ignore_index=True) if rows else pd.DataFrame()
    write_df(summ, e / "summary.csv")
    # plan.csv
    write_df(pd.DataFrame([
        dict(experiment_id="E01", baseline="B0", impl="flat", status="historical",
             scenario="B1..B64 x W1 burn/yield", n_blocks=10, source="P11 block_medians.csv"),
        dict(experiment_id="E01", baseline="Ours", impl="fair", status="historical",
             scenario="B1..B64 x W1 burn/yield", n_blocks=10, source="P11 block_medians.csv"),
        dict(experiment_id="E01", baseline="B1", impl="static_weight", status="not_run",
             scenario="—", n_blocks=0, source="missing"),
    ]), e / "plan.csv")
    main = summ[summ.scenario.isin(["E1-burn-B64-W1", "E1-yield-B64-W1"]) &
                summ.metric.isin(["jain", "b_pct"])]
    report = ["# E01 执行域调度公平性（PARTIAL）", "",
              "历史证据：P11 实验 E1，10 块（历史 10 块，非 30 块正式新批）；"
              "仅 flat（任务调度）vs fair（域公平调度），缺 B1 静态权重基线与 P95/P99 等指标。",
              "", "## 复算摘要（配对块 bootstrap 10,000 次，种子 20270102）", "",
              "| 场景 | 指标 | flat 中位数 | fair 中位数 | 配对差 | 95% CI | n |",
              "|---|---|---:|---:|---:|---|---:|"]
    for _, r in main.iterrows():
        report.append(f"| {r.scenario} | {r.metric} | {r.base_median:.4g} | {r.trial_median:.4g} | "
                      f"{r.paired_delta:+.4g} | [{r.low:+.4g}, {r.high:+.4g}] | {int(r.n_blocks)} |")
    report += ["", "全部 B 组规模的主表见 `summary.csv`（含 12 个可配对配置×5 指标）。",
               "原始逐块数据：`raw/block_medians.csv`（P11 results/52841a889272 原文件副本）。",
               "边界：P11 的 block_medians 是逐块中位数；无原始逐轮等待分布，不能报告 P95/P99。"]
    (e / "report.md").write_text("\n".join(report) + "\n", encoding="utf-8")


def archive_e02():
    e = P18 / "E02"
    bm = pd.read_csv(PKG / "data/p11/results/52841a889272/block_medians.csv")
    copy_file(PKG / "data/p11/results/52841a889272/block_medians.csv", e / "raw/block_medians.csv")
    d = bm[bm.experiment == "E3"]
    w = (d.pivot_table(index=["block", "case_id", "metric"], columns="variant",
                       values="value").reset_index())
    w = w.dropna(subset=["copy", "cow"]).rename(columns={"block": "block_id", "case_id": "scenario"})
    w = w.rename(columns={"copy": "base_value", "cow": "trial_value"})
    w["experiment_id"] = "E02"
    w["batch"] = "P11_historical_10blocks"
    w["baseline"] = "copy"
    w["trial"] = "cow"
    w["delta"] = w["trial_value"] - w["base_value"]
    write_df(w[["experiment_id", "batch", "block_id", "scenario", "metric",
                "baseline", "trial", "base_value", "trial_value", "delta"]], e / "samples.csv")
    rows = []
    for (scenario, metric), g in w.groupby(["scenario", "metric"]):
        unit = "ms" if "ms" in metric else "frames"
        rows.append(paired_summary(
            g[["block_id", "scenario", "base_value", "trial_value"]].rename(
                columns={"base_value": "base", "trial_value": "trial"}),
            experiment_id="E02", baseline="copy", trial="cow",
            metric=metric, batch="P11_historical_10blocks", unit=unit))
    summ = pd.concat(rows, ignore_index=True)
    write_df(summ, e / "summary.csv")
    write_df(pd.DataFrame([
        dict(experiment_id="E02", baseline="B0", impl="copy", status="historical",
             scenario="P8-B4 d0/1/4/8", n_blocks=10, source="P11 E3 block_medians.csv"),
        dict(experiment_id="E02", baseline="Ours", impl="cow", status="historical",
             scenario="P8-B4 d0/1/4/8", n_blocks=10, source="P11 E3 block_medians.csv"),
        dict(experiment_id="E02", baseline="B1", impl="serialize_ipc", status="not_run",
             scenario="—", n_blocks=0, source="missing"),
    ]), e / "plan.csv")
    key = summ[(summ.scenario.isin(["E3-P8-B4-d0", "E3-P8-B4-d1", "E3-P8-B4-d4", "E3-P8-B4-d8"])) &
               (summ.metric.isin(["frames_written", "elapsed_ms"]))]
    report = ["# E02 上下文共享与内存复制（PARTIAL）", "",
              "历史证据：P11 实验 E3（P8-B4 等 30 个配置 ×10 块）；copy vs cow。"
              "缺 B1 序列化+IPC 与不可变快照基线；10 块历史样本。", "",
              "## 关键摘要（配对块 bootstrap 10,000 次，种子 20270102）", "",
              "| 配置 | 指标 | copy 中位数 | cow 中位数 | 配对差 | 95% CI | n |",
              "|---|---|---:|---:|---:|---|---:|"]
    for _, r in key.iterrows():
        report.append(f"| {r.scenario} | {r.metric} | {r.base_median:.4g} | {r.trial_median:.4g} | "
                      f"{r.paired_delta:+.4g} | [{r.low:+.4g}, {r.high:+.4g}] | {int(r.n_blocks)} |")
    report += ["", "全部 30 个配置×6 指标见 `summary.csv`。注意：写入帧数反映复制工作量，不是峰值内存；"
               "峰值物理页占用与回收后残留页帧未在当前主表采集，留空。"]
    (e / "report.md").write_text("\n".join(report) + "\n", encoding="utf-8")


def archive_e03():
    e = P18 / "E03"
    dl = pd.read_csv(PKG / "data/p15/delay/delay.csv")
    copy_file(PKG / "data/p15/delay/delay.csv", e / "raw/delay.csv")
    copy_file(PKG / "data/p15/main/samples.csv", e / "raw/p15_main_samples.csv")
    w = dl.pivot(index="block", columns="mode", values=["misses", "delivery_us"])
    w = w.sort_index()
    rows = []
    for b in w.index:
        rows.append(dict(study="delay_chain", block_id=int(b), scenario="chain-delay",
                         metric="misses", baseline="poll", trial="blocking",
                         base_value=w.loc[b, ("misses", "poll")],
                         trial_value=w.loc[b, ("misses", "b2")],
                         delta=w.loc[b, ("misses", "b2")] - w.loc[b, ("misses", "poll")]))
        rows.append(dict(study="delay_chain", block_id=int(b), scenario="chain-delay",
                         metric="delivery_us", baseline="poll", trial="blocking",
                         base_value=w.loc[b, ("delivery_us", "poll")],
                         trial_value=w.loc[b, ("delivery_us", "b2")],
                         delta=w.loc[b, ("delivery_us", "b2")] - w.loc[b, ("delivery_us", "poll")]))
    main = pd.read_csv(PKG / "data/p15/main/samples.csv")
    for case in ("chain", "strict"):
        sub = main[(main["case"] == case) & (main["mode"].isin(["poll", "b2"]))]
        pv = sub.pivot(index="block", columns="mode", values="ms").sort_index()
        for b in pv.index:
            rows.append(dict(study="whole_graph", block_id=int(b), scenario=case, metric="ms",
                             baseline="poll", trial="blocking", base_value=pv.loc[b, "poll"],
                             trial_value=pv.loc[b, "b2"], delta=pv.loc[b, "b2"] - pv.loc[b, "poll"]))
    samples = pd.DataFrame(rows)
    samples["experiment_id"] = "E03"
    samples["batch"] = "P15_main_and_delay_30blocks"
    write_df(samples[["experiment_id", "batch", "study", "block_id", "scenario", "metric",
                      "baseline", "trial", "base_value", "trial_value", "delta"]],
             e / "samples.csv")
    summ = []
    for (study, scenario, metric), g in samples.groupby(["study", "scenario", "metric"]):
        unit = "us" if metric == "delivery_us" else ("ms" if metric == "ms" else "count")
        s = paired_summary(
            g[["block_id", "scenario", "base_value", "trial_value"]].rename(
                columns={"base_value": "base", "trial_value": "trial"}),
            experiment_id="E03", baseline="poll", trial="blocking",
            metric=metric, batch="P15_main_and_delay_30blocks", unit=unit)
        s["study"] = study
        summ.append(s)
    summ = pd.concat(summ, ignore_index=True)
    write_df(summ, e / "summary.csv")
    copy_file(PKG / "data/p15/tuning/results/main/samples.csv", e / "raw/p15_tuning_main_samples.csv")
    copy_file(PKG / "data/p15/tuning/results/follow/follow.csv", e / "raw/p15_tuning_follow.csv")
    report = ["# E03 消息等待与通信（PARTIAL）", "",
              "证据：P15 delay 30 块（poll-with-yield vs blocking wait）的 misses 与 delivery_us；"
              "P15 main 30 块 chain/strict 的整图 ms。P15 tuning 的 hand/slow 补测原样归档于 raw/。", "",
              "缺失：B0 忙轮询与 B2 定时退避基线未采集；无 CPU 时间测量（不得由 misses 换算）；"
              "无 0/1/5/10/20/50 ms 消息间隔与 1/2/4/8 发送者规模扫描；无 P95/P99 消息延迟。", "",
              "## 复算摘要（10,000 次 bootstrap，种子 20270102）", "",
              "| 研究 | 场景 | 指标 | poll 中位数 | blocking 中位数 | 配对差 | 95% CI | n |",
              "|---|---|---|---:|---:|---:|---|---:|"]
    for _, r in summ.iterrows():
        report.append(f"| {r.study} | {r.scenario} | {r.metric} | {r.base_median:.4g} | {r.trial_median:.4g} | "
                      f"{r.paired_delta:+.4g} | [{r.low:+.4g}, {r.high:+.4g}] | {int(r.n_blocks)} |")
    (e / "report.md").write_text("\n".join(report) + "\n", encoding="utf-8")


def _load_p18_batch():
    for cand in (P18 / "E06/raw/p18_batch", P18 / "E04/raw/p18_batch"):
        f = cand / "samples.csv"
        if f.exists():
            return cand, pd.read_csv(f)
    return None, None


def archive_e04_e06():
    batch_dir, df = _load_p18_batch()
    e4, e6 = P18 / "E04", P18 / "E06"
    # historical evidence copies for both
    for e in (e4, e6):
        copy_file(PKG / "data/p15/main/samples.csv", e / "raw/p15_main_samples.csv")
        copy_file(PKG / "data/p15/tuning/results/main/samples.csv", e / "raw/p15_tuning_main_samples.csv")
        copy_file(PKG / "data/p15/tuning/results/follow/follow.csv", e / "raw/p15_tuning_follow.csv")
        copy_file(PKG / "data/p15/reuse/results/main/samples.csv", e / "raw/p15_reuse_main_samples.csv")
        copy_file(PKG / "summary.csv", e / "raw/existing_summary.csv")
    if df is None:
        # no new batch yet: archive historical only, write placeholder reports
        for e in (e4, e6):
            (e / "report.md").write_text("# pending P18 batch\n", encoding="utf-8")
        return
    rid_file = batch_dir / "RUN_ID.txt"
    batch_id = ("P18_batch_" + rid_file.read_text(encoding="utf-8-sig").strip().splitlines()[0].strip()
                if rid_file.exists() else "P18_batch_" + batch_dir.name)
    if batch_dir != e6 / "raw/p18_batch":
        copy_file(batch_dir / "samples.csv", e6 / "raw/p18_batch/samples.csv")
    else:
        pass
    # copy full batch evidence into E06/raw/p18_batch (if already there skip)
    src_batch = batch_dir
    dst_batch = e6 / "raw/p18_batch"
    if src_batch.resolve() != dst_batch.resolve():
        dst_batch.mkdir(parents=True, exist_ok=True)
        for item in src_batch.iterdir():
            if item.is_dir():
                shutil.copytree(item, dst_batch / item.name, dirs_exist_ok=True)
            else:
                shutil.copy2(item, dst_batch / item.name)
    core = df[df["study"] == "core"].copy()
    rtt = df[df["study"] == "rtt"].copy()
    # canonical attempt-level samples for E04 and E06
    cols = ["block", "study", "case", "mode", "ms", "wall_ms", "exchanges", "waits",
            "joins", "spawned", "prep_ms", "delivery_us", "misses", "result", "rtt_ms", "code"]
    for e, exp in ((e4, "E04"), (e6, "E06")):
        c = core.copy()
        c.insert(0, "experiment_id", exp)
        c.insert(1, "batch", batch_id)
        c = c.rename(columns={"block": "block_id", "case": "scenario", "mode": "variant"})
        c["timing_scope"] = "guest_clock_ms_from_workload_init_to_graph_return"
        write_df(c[[x for x in ["experiment_id", "batch", "block_id", "study", "scenario",
                                "variant", "code", "ms", "wall_ms", "prep_ms", "exchanges",
                                "waits", "joins", "spawned", "result", "timing_scope"] if x in c]],
                 e / "samples.csv")
    # RTT long table under E06
    r = rtt.copy()
    r.insert(0, "experiment_id", "E06")
    r = r.rename(columns={"block": "block_id", "case": "scenario", "mode": "variant"})
    write_df(r, e6 / "rtt_samples.csv")

    # summaries: pair every mode against serial for E04, and a selected set for E06
    def pair_two(dfx, base_mode, trial_mode, metric="ms"):
        out = []
        for case in sorted(dfx["case"].unique()):
            a = dfx[(dfx["case"] == case) & (dfx["mode"] == base_mode)].set_index("block")[metric]
            b = dfx[(dfx["case"] == case) & (dfx["mode"] == trial_mode)].set_index("block")[metric]
            idx = a.index.intersection(b.index)
            if len(idx) < 2:
                continue
            p = pd.DataFrame({"block_id": idx, "scenario": case, "base": a.loc[idx].values,
                              "trial": b.loc[idx].values})
            out.append(paired_summary(p, experiment_id="", baseline=base_mode, trial=trial_mode,
                                      metric=metric, batch=batch_id,
                                      unit="ms", timing_scope="guest_clock"))
        return pd.concat(out, ignore_index=True) if out else pd.DataFrame()

    summaries4 = []
    for base, trial in [("serial", "host"), ("serial", "pack"), ("serial", "inline"),
                        ("serial", "b2"), ("serial", "k"), ("b2", "k"),
                        ("host", "pack"), ("pack", "b2"), ("b2", "inline"), ("host", "inline")]:
        s = pair_two(core, base, trial)
        if len(s):
            s["experiment_id"] = "E04"
            summaries4.append(s)
    summ4 = pd.concat(summaries4, ignore_index=True) if summaries4 else pd.DataFrame()
    # E04 also historical p15 reuse (30 blocks) summary from pairs.csv if available
    copy_file(PKG / "data/p15/reuse/results/main/pairs.csv", e4 / "raw/p15_reuse_pairs.csv")
    write_df(summ4, e4 / "summary.csv")

    # E06: focus pairs for host->pack->b2, b2->k, b2->inline, plus RTT deltas vs rtt=0
    summaries6 = []
    for base, trial in [("host", "pack"), ("pack", "b2"), ("host", "b2"),
                        ("b2", "k"), ("b2", "inline"), ("serial", "inline"),
                        ("serial", "host"), ("serial", "b2")]:
        s = pair_two(core, base, trial)
        if len(s):
            s["experiment_id"] = "E06"
            summaries6.append(s)
    summ6 = pd.concat(summaries6, ignore_index=True) if summaries6 else pd.DataFrame()
    write_df(summ6, e6 / "summary.csv")
    # RTT summary: each mode at each rtt vs same mode at 0 ms (paired blocks; exploratory n<=10)
    rtt_summaries = []
    for mode in sorted(rtt["mode"].unique()):
        ref = rtt[(rtt["mode"] == mode) & (rtt["rtt_ms"] == 0)].set_index("block")["ms"]
        wref = rtt[(rtt["mode"] == mode) & (rtt["rtt_ms"] == 0)].set_index("block")["wall_ms"]
        for level in sorted(rtt["rtt_ms"].unique()):
            if level == 0:
                continue
            cur = rtt[(rtt["mode"] == mode) & (rtt["rtt_ms"] == level)].set_index("block")
            idx = ref.index.intersection(cur.index)
            if len(idx) < 2:
                continue
            for metric, series, refs in (("guest_ms", cur["ms"], ref), ("wall_ms", cur["wall_ms"], wref)):
                p = pd.DataFrame({"block_id": idx, "scenario": "strict",
                                  "base": refs.loc[idx].values, "trial": series.loc[idx].values})
                s = paired_summary(p, experiment_id="E06", baseline=f"{mode}@0ms",
                                   trial=f"{mode}@{int(level)}ms", metric=metric,
                                   batch="P18_rtt_sensitivity", unit="ms",
                                   timing_scope="guest_clock" if metric == "guest_ms" else "host_wall_incl_3ms_per_byte_and_injected_rtt")
                s["rtt_ms"] = int(level)
                s["mode"] = mode
                rtt_summaries.append(s)
    if rtt_summaries:
        write_df(pd.concat(rtt_summaries, ignore_index=True), e6 / "rtt_summary.csv")

    write_df(pd.DataFrame([
        dict(experiment_id="E04", baseline="B0", impl="serial", status="partial", scenario="5 DAGs", n_blocks=30, source=batch_id),
        dict(experiment_id="E04", baseline="B1", impl="host_per_batch", status="partial", scenario="5 DAGs", n_blocks=30, source=batch_id),
        dict(experiment_id="E04", baseline="B2", impl="pack_once", status="partial", scenario="5 DAGs", n_blocks=30, source=batch_id),
        dict(experiment_id="E04", baseline="B3", impl="b2_userspace / pool", status="partial", scenario="5 DAGs", n_blocks=30, source=batch_id + "; P15 reuse"),
        dict(experiment_id="E04", baseline="Ours", impl="k_wait_all / inline", status="partial", scenario="5 DAGs", n_blocks=30, source=batch_id),
    ]), e4 / "plan.csv")
    write_df(pd.DataFrame([
        dict(experiment_id="E06", baseline="B0", impl="serial", status="pass", scenario="5 DAGs", n_blocks=30, source=batch_id),
        dict(experiment_id="E06", baseline="B1", impl="host_per_batch", status="pass", scenario="5 DAGs", n_blocks=30, source=batch_id),
        dict(experiment_id="E06", baseline="B2", impl="pack_once", status="pass", scenario="5 DAGs", n_blocks=30, source=batch_id),
        dict(experiment_id="E06", baseline="B3", impl="b2_guest_local", status="pass", scenario="5 DAGs", n_blocks=30, source=batch_id),
        dict(experiment_id="E06", baseline="Ours", impl="k_wait_all / inline", status="pass", scenario="5 DAGs + RTT sensitivity", n_blocks=30, source=batch_id + " + rtt n=10"),
    ]), e6 / "plan.csv")

    # reports
    def report_table(summ, cols=("scenario", "contrast", "metric", "base_median", "trial_median",
                                 "paired_delta", "low", "high", "n_blocks")):
        lines = ["| 场景 | 对比 | 指标 | 基线中位数 | 实验中位数 | 配对差 | 95% CI | n |",
                 "|---|---|---|---:|---:|---:|---|---:|"]
        for _, row in summ.iterrows():
            lines.append(
                f"| {row.scenario} | {row.contrast} | {row.metric} | {row.base_median:.4g} | "
                f"{row.trial_median:.4g} | {row.paired_delta:+.4g} | [{row.low:+.4g}, {row.high:+.4g}] | {int(row.n_blocks)} |")
        return lines

    lines = ["# E04 ACG 协作调度多基线（新批 + 历史补充）", "",
             f"P18 新批：`{batch_id}`，同一内核构建（COLLAB_FLAGS=--features collab-metrics,acg-wait-all），"
             "30 个冷启动 block ×5 图 ×6 模式（serial/host/pack/inline/b2/k），单 hart RV64 QEMU。", "",
             "映射：serial=B0；host=B1 宿主逐批；pack=B2 宿主一次下发计划；b2=B3 Guest 用户态按高度分批；"
             "k=Ours 内核辅助集合等待；inline=Guest 本地计划解析+校验（额外 Ours 变体）。"
             "历史 P15 reuse（30 块）提供 b2/pool/cache/both 的 Worker 复用对照，原始文件见 raw/。", "",
             "## 配对摘要（实验减基线，bootstrap 10,000 次，种子 20270102）", ""] + report_table(summ4)
    lines += ["", "## 严格配对覆盖与限制", "",
              "- 已覆盖：不复用 Worker 时用户态等待（b2）vs 内核辅助等待（k）；同等待机制下 Worker 复用"
              "（P15 reuse b2→pool，历史 30 块，另表）。",
              "- 未覆盖：复用 Worker 同时比较用户态/内核等待的严格配对（当前实现无 pool+kernel-wait 模式）；"
              "多层扇出与负载不均衡图未加入；因此 E04 状态记 PARTIAL。",
              "- 所有结论限于单 hart；不把任务并发解释为多核并行加速。"]
    (e4 / "report.md").write_text("\n".join(lines) + "\n", encoding="utf-8")

    lines = ["# E06 协作能力下沉与通信成本（新批 P18）", "",
             f"P18 新批：`{batch_id}`，30 块 ×5 图 ×6 模式（B0 serial；B1 host 逐批；B2 pack 一次计划；"
             "B3 b2 Guest 本地推进；Ours k 内核集合等待；Ours 变体 inline 本地计划校验）。"
             "另含 10 块 × strict 图 ×3 模式（host/pack/inline）×6 个 Bridge 附加 RTT（0/1/5/10/20/50 ms）"
             "的模拟敏感性研究，单独存于 `rtt_samples.csv` 与 `rtt_summary.csv`。", "",
             "## 核心配对（实验减基线，bootstrap 10,000 次，种子 20270102）", ""] + report_table(summ6)
    if rtt_summaries:
        rs = pd.concat(rtt_summaries, ignore_index=True)
        lines += ["", "## Bridge RTT 敏感性（探索性，n=10 块；与核心批分开）", "",
                  "人工延迟注入：宿主每次向 Guest 写命令或响应 NEXT 时额外 sleep(rtt_ms)，"
                  "wall_ms 包含注入延迟与 3 ms/字节命令节流；guest_ms 为 Guest 时钟。", "",
                  "| 模式 | RTT(ms) | 指标 | 0ms 中位数 | 该档中位数 | 配对差 | 95% CI | n |",
                  "|---|---:|---|---:|---:|---:|---|---:|"]
        for _, row in rs.iterrows():
            lines.append(f"| {row['mode']} | {int(row['rtt_ms'])} | {row.metric} | {row.base_median:.4g} | "
                         f"{row.trial_median:.4g} | {row.paired_delta:+.4g} | [{row.low:+.4g}, {row.high:+.4g}] | {int(row.n_blocks)} |")
    lines += ["", "## 边界", "",
              "- 主批结论仅限五张内置静态图与单 hart；RTT 敏感性只有 10 个 block，为探索性，不冒充 30 块正式结果。",
              "- 计时不包含 shell/模型；Guest ms 与宿主 wall_ms 分开报告；串口/Bridge 往返收益不归因于内核机制。",
              "- `prep_ms` 为建管道、fork、身份查询与发送请求（止于放行信号前），不是 fork 独占时间。",
              "- 负向协议检查输出见 `raw/p18_batch/checks.log`。"]
    (e6 / "report.md").write_text("\n".join(lines) + "\n", encoding="utf-8")


def archive_e05():
    e = P18 / "E05"
    p = pd.read_csv(PKG / "data/p15/p1417.csv")
    copy_file(PKG / "data/p15/p1417.csv", e / "raw/p1417.csv")
    rows = []
    for case in ("healthy", "mixed"):
        sub = p[p["case"] == case]
        for metric in ("elapsed_ms", "launches"):
            w = sub.pivot(index="block", columns="policy", values=metric).sort_index()
            rows += [dict(experiment_id="E05", batch="P15_p1417_6blocks", block_id=int(b),
                          scenario=case, metric=metric, baseline="fixed", trial="auto",
                          base_value=w.loc[b, "fixed"], trial_value=w.loc[b, "auto"],
                          delta=w.loc[b, "auto"] - w.loc[b, "fixed"]) for b in w.index]
    write_df(pd.DataFrame(rows), e / "samples.csv")
    sm = pd.read_csv(e / "samples.csv")
    out = []
    for (case, metric), g in sm.groupby(["scenario", "metric"]):
        s = paired_summary(
            g[["block_id", "scenario", "base_value", "trial_value"]].rename(
                columns={"base_value": "base", "trial_value": "trial"}),
            experiment_id="E05", baseline="fixed", trial="auto", metric=metric,
            batch="P15_p1417_6blocks", unit="ms" if metric == "elapsed_ms" else "instances",
            timing_scope="from_Patrol_start_excluding_image_and_input_setup")
        out.append(s)
    summ = pd.concat(out, ignore_index=True)
    write_df(summ, e / "summary.csv")
    lines = ["# E05 动态异构智能体组装（PARTIAL）", "",
             "复用 P15 P14-17 配对（6 块 × healthy/mixed × fixed/auto）。"
             "旧 E12 的 single/fixed/dynamic 结果归档于 E12；新 P18 E12 的 dynamic vs fixed 可用于告警业务 L5。", "",
             "## 复算摘要（bootstrap 10,000 次，种子 20270102）", "",
             "| 场景 | 指标 | fixed 中位数 | auto 中位数 | 配对差 | 95% CI | n |",
             "|---|---|---:|---:|---:|---|---:|"]
    for _, r in summ.iterrows():
        lines.append(f"| {r.scenario} | {r.metric} | {r.base_median:.4g} | {r.trial_median:.4g} | "
                     f"{r.paired_delta:+.4g} | [{r.low:+.4g}, {r.high:+.4g}] | {int(r.n_blocks)} |")
    lines += ["", "边界：6 个配对块；耗时从 Patrol 启动到完成，排除镜像启动与输入准备；"
              "缺静态规则组队基线与 L1–L5 五级任务覆盖；没有 Token/准确率指标（该数据是固定模型回复，不产生真实 Token）。", "",
              "报告哈希逐对相同与全部成员释放的原始要求见 P15 p1417 与 P14-17 报告。"]
    (e / "report.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    # plan
    write_df(pd.DataFrame([
        dict(experiment_id="E05", baseline="B0", impl="fixed_full_team", status="partial",
             scenario="healthy/mixed", n_blocks=6, source="P15 p1417.csv; E12 fixed"),
        dict(experiment_id="E05", baseline="B1", impl="static_rule_team", status="not_run",
             scenario="L1-L5", n_blocks=0, source="missing"),
        dict(experiment_id="E05", baseline="Ours", impl="dynamic_assembly", status="partial",
             scenario="healthy/mixed; E12 dynamic", n_blocks=6, source="P15 p1417.csv; E12"),
    ]), e / "plan.csv")


def copy_existing_host_jsonl():
    e7, e8, e9, e10, e11, e12 = [P18 / f"E{i:02d}" for i in (7, 8, 9, 10, 11, 12)]
    for name in ("e7", "e7pool", "e9", "faults", "e11", "stress", "e12", "noexample"):
        src = OLD / f"{name}.jsonl"
        if src.exists():
            target = {"e7": e7, "e7pool": e7, "e9": e9, "faults": e9,
                      "e11": e11, "stress": e11, "e12": e12, "noexample": e12}[name]
            copy_file(src, target / "raw" / f"{name}.jsonl")
    copy_file(OLD / "e8.csv", e8 / "raw/e8.csv")
    for name in ("report.md", "e12-summary.csv", "README.md", "images.txt"):
        src = OLD / name
        if src.exists():
            copy_file(src, e12 / "raw/old_" / name)
    # E10 directory
    e10raw = e10 / "raw/e10"
    e10raw.mkdir(parents=True, exist_ok=True)
    for item in sorted((OLD / "e10").iterdir()):
        if item.is_dir():
            shutil.copytree(item, e10raw / item.name, dirs_exist_ok=True)
        elif item.name.endswith(".log") or item.name == "isolate.sh":
            copy_file(item, e10raw / item.name)
    # plan evidence
    for name in ("alerts.jsonl", "checklist.jsonl", "search.jsonl", "summary.csv", "report.md"):
        src = PLAN / name
        if src.exists():
            copy_file(src, e7 / "raw/rcore-plan" / name)


def summarize_e07():
    e = P18 / "E07"
    rows = []
    for label, fn in (("round1_direct", "e7.jsonl"), ("round2_pooled", "e7pool.jsonl")):
        p = e / "raw" / fn
        data = [json.loads(x) for x in p.read_text(encoding="utf-8").splitlines() if x.strip()]
        for r in data:
            rows.append(dict(experiment_id="E07", batch=label, case=r.get("case"),
                             field=r.get("field"), ok=bool(r.get("ok")),
                             ms=float(r.get("ms") or 0), model=r.get("model"),
                             expected=r.get("expected"), actual=r.get("actual"),
                             error=r.get("error", ""), detail=str(r.get("detail", ""))[:120]))
    df = pd.DataFrame(rows)
    write_df(df, e / "samples.csv")
    summ = []
    for (batch,), g in df.groupby(["batch"]):
        ms_ok = g[g.ok]["ms"]
        summ.append(dict(experiment_id="E07", batch=batch, variant="model_planning",
                         attempts=len(g), success=int(g.ok.sum()),
                         success_rate=round(g.ok.mean(), 4), median_ms_success=float(ms_ok.median()) if len(ms_ok) else None,
                         timeouts=int((g.error == "TimeoutError").sum())))
    write_df(pd.DataFrame(summ), e / "summary.csv")
    lines = ["# E07 自然语言组队（PARTIAL）", "",
             "复用 E7 两轮真实 DeepSeek 规划（各 60 次）与 rcore-plan 规划消融原始文件。"
             "两轮服务时段、超时/重试设置不同，不能把差异单独归因于连接复用。", "",
             "| 批次 | 尝试 | 正确 | 成功率 | 成功请求中位 ms | 超时 |", "|---|---:|---:|---:|---:|---:|"]
    for r in summ:
        lines.append(f"| {r['batch']} | {r['attempts']} | {r['success']} | {r['success_rate']:.1%} | "
                     f"{r['median_ms_success']:.1f} | {r['timeouts']} |")
    lines += ["", "缺失：B0 关键词规则解析、B1 纯模型+静态目录的干净对照、新增 NL 改写测试集（语序/同义/标点/无关描述/只读约束/核验要求/预算/多义/能力不可用）。",
              "rcore-plan 原始证据（模型规划 vs 确定性规划，alerts/checklist/search）保留在 `raw/rcore-plan/`。"]
    (e / "report.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    write_df(pd.DataFrame([
        dict(experiment_id="E07", baseline="B0", impl="keyword_rules", status="not_run", scenario="NL rewrite set", n_blocks=0, source="missing"),
        dict(experiment_id="E07", baseline="B1", impl="pure_model_static_catalog", status="partial", scenario="6 goals x10 fields", n_blocks=60, source="e7.jsonl"),
        dict(experiment_id="E07", baseline="Ours", impl="dynamic_planning", status="partial", scenario="6 goals x10 fields", n_blocks=60, source="e7pool.jsonl + rcore-plan"),
    ]), e / "plan.csv")


def summarize_e08_e09_e11():
    # E08
    e = P18 / "E08"
    raw = pd.read_csv(e / "raw/e8.csv")
    rows = []
    for case in ("healthy", "mixed"):
        for metric in ("elapsed_ms", "launches"):
            w = raw[raw.case == case].pivot(index="block", columns="policy", values=metric).sort_index()
            rows += [dict(experiment_id="E08", batch="P15_p1417_6blocks", block_id=int(b),
                          scenario=case, metric=metric, baseline="fixed", trial="auto",
                          base_value=w.loc[b, "fixed"], trial_value=w.loc[b, "auto"],
                          delta=w.loc[b, "auto"] - w.loc[b, "fixed"]) for b in w.index]
    samples = pd.DataFrame(rows)
    write_df(samples, e / "samples.csv")
    outs = []
    for (case, metric), g in samples.groupby(["scenario", "metric"]):
        p = pd.DataFrame({"block_id": g["block_id"], "scenario": case,
                          "base": g["base_value"], "trial": g["trial_value"]})
        outs.append(paired_summary(p, experiment_id="E08", baseline="fixed", trial="auto",
                                   metric=metric, batch="P15_p1417_6blocks",
                                   unit="ms" if metric == "elapsed_ms" else "instances",
                                   timing_scope="from_Patrol_start_excluding_image_and_input_setup"))
    summ = pd.concat(outs, ignore_index=True)
    write_df(summ, e / "summary.csv")
    lines = ["# E08 智能体自主协商与委派（PARTIAL）", "",
             "复用 P15 P14-17 配对 6 块（fixed vs auto）与旧 E12 固定/动态团队 30 次。", "",
             "| 场景 | 指标 | fixed | auto | 配对差 | 95% CI | n |", "|---|---|---:|---:|---:|---|---:|"]
    for _, r in summ.iterrows():
        lines.append(f"| {r.scenario} | {r.metric} | {r.base_median:.4g} | {r.trial_median:.4g} | {r.paired_delta:+.4g} | [{r.low:+.4g}, {r.high:+.4g}] | {int(r.n_blocks)} |")
    lines += ["", "缺失：B1 宿主集中判断是否委派；单条/多条异常、未知记录、强制核验、预算不足等完整场景矩阵。"]
    (e / "report.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    write_df(pd.DataFrame([
        dict(experiment_id="E08", baseline="B0", impl="fixed_flow", status="partial", scenario="healthy/mixed", n_blocks=6, source="e8.csv"),
        dict(experiment_id="E08", baseline="B1", impl="host_central_delegation", status="not_run", scenario="—", n_blocks=0, source="missing"),
        dict(experiment_id="E08", baseline="Ours", impl="guest_runtime_delegation", status="partial", scenario="healthy/mixed", n_blocks=6, source="e8.csv"),
    ]), e / "plan.csv")

    # E09
    e = P18 / "E09"
    rows = [json.loads(x) for x in (e / "raw/e9.jsonl").read_text(encoding="utf-8").splitlines() if x.strip()]
    long = []
    for r in rows:
        long.append(dict(experiment_id="E09", batch="P15_P14-17_6pairs", block_id=r["block"],
                         case=r["case"], total_ms=r["total"], ok=r["ok"],
                         runs=json.dumps(r.get("runs", []), ensure_ascii=False)))
    attempts = pd.DataFrame(long)
    w = attempts.pivot(index="block_id", columns="case", values="total_ms")
    samples = pd.DataFrame({
        "experiment_id": "E09", "batch": "P15_P14-17_6pairs",
        "block_id": w.index, "scenario": "recovery", "metric": "total_ms",
        "baseline": "restart", "trial": "local",
        "base_value": w["restart"].values, "trial_value": w["local"].values,
    })
    samples["delta"] = samples["trial_value"] - samples["base_value"]
    write_df(samples, e / "samples.csv")
    write_df(attempts, e / "raw/attempt_totals.csv")
    p = pd.DataFrame({"block_id": w.index, "scenario": "recovery",
                      "base": w["restart"].values, "trial": w["local"].values})
    summ = paired_summary(p, experiment_id="E09", baseline="restart", trial="local",
                          metric="total_ms", batch="P15_P14-17_6pairs", unit="ms",
                          timing_scope="includes_docker_restart_and_setup_unequal_budget")
    faults = [json.loads(x) for x in (e / "raw/faults.jsonl").read_text(encoding="utf-8").splitlines() if x.strip()]
    fdf = pd.DataFrame(faults)
    fs = fdf.groupby("case").agg(attempts=("ok", "size"), ok=("ok", "sum"),
                                 released=("released", "sum"), members=("members", "sum")).reset_index()
    write_df(fs, e / "faults_summary.csv")
    write_df(summ, e / "summary.csv")
    lines = ["# E09 故障恢复（PARTIAL）", "",
             "复用 E9/P14-17 恢复对照（6 对 local vs restart，包含 Docker 启停与不同预算）与 100 条故障治理记录。", "",
             "| 对比 | 场景 | 基线中位数 ms | 实验中位数 ms | 配对差 ms | 95% CI | n |", "|---|---|---:|---:|---:|---|---:|"]
    for _, r in summ.iterrows():
        lines.append(f"| local - restart | {r.scenario} | {r.base_median:.1f} | {r.trial_median:.1f} | {r.paired_delta:+.1f} | [{r.low:+.1f}, {r.high:+.1f}] | {int(r.n_blocks)} |")
    lines += ["", "故障治理（全部安全停止/无报告写入）：", "", "| 故障条件 | 尝试 | 符合预期 | 释放实例 |", "|---|---:|---:|---:|"]
    for _, r in fs.iterrows():
        lines.append(f"| {r['case']} | {int(r.attempts)} | {int(r.ok)} | {int(r.released)} |")
    lines += ["", "缺失：B1 宿主/用户态失败节点重试；排除容器启动成本的执行阶段等价计时；恢复检测/替补启动分段时间未单列。"]
    (e / "report.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    write_df(pd.DataFrame([
        dict(experiment_id="E09", baseline="B0", impl="full_restart", status="partial", scenario="fault recovery", n_blocks=6, source="e9.jsonl"),
        dict(experiment_id="E09", baseline="B1", impl="host_node_retry", status="not_run", scenario="—", n_blocks=0, source="missing"),
        dict(experiment_id="E09", baseline="Ours", impl="local_fallback", status="partial", scenario="fault recovery; 5 fault classes", n_blocks=6, source="e9.jsonl; faults.jsonl"),
    ]), e / "plan.csv")

    # E11
    e = P18 / "E11"
    rows = [json.loads(x) for x in (e / "raw/e11.jsonl").read_text(encoding="utf-8").splitlines() if x.strip()]
    long = []
    for r in rows:
        roles = r.get("roles")
        long.append(dict(experiment_id="E11", batch="P15_continuous_3boots",
                         case=r.get("case"), block_id=r.get("block"), n=r.get("n"),
                         rep=r.get("rep"), boot=r.get("boot"), index=r.get("index"),
                         ms=r.get("ms"), ok=r.get("ok"),
                         roles=len(roles) if isinstance(roles, list) else roles,
                         team=r.get("team")))
    df = pd.DataFrame(long)
    write_df(df, e / "samples.csv")
    g = df.groupby(["case", "n"]).agg(tasks=("ok", "size"), ok=("ok", "sum"),
                                      median_ms=("ms", "median")).reset_index()
    stress = [json.loads(x) for x in (e / "raw/stress.jsonl").read_text(encoding="utf-8").splitlines() if x.strip()]
    sdf = pd.DataFrame(stress)
    ss = []
    for _, r in sdf.iterrows():
        busy = r.get("busy_ms")
        if not isinstance(busy, list):
            continue
        for t in busy:
            ss.append(dict(block=r.get("block"), size=r.get("size"), ms=t, ok=r.get("ok")))
    write_df(pd.DataFrame(ss), e / "stress_samples.csv")
    write_df(g, e / "summary.csv")
    lines = ["# E11 资源治理与连续运行（PARTIAL）", "",
             "复用 P15/P14 连续团队 108 个（3 次启动 ×36）与准入压力（55 次额外请求均 TEAM_BUSY）。"
             "当前 Bridge 单活动团队限制保留；不把顺序请求的 TEAM_BUSY 当作并发吞吐。", "",
             "| 角色规模/场景 | 文件数 | 任务数 | 成功 | 中位 ms |", "|---|---:|---:|---:|---:|"]
    for _, r in g.iterrows():
        lines.append(f"| {r['case']} | {int(r['n'])} | {int(r['tasks'])} | {int(r['ok'])} | {r['median_ms']:.1f} |")
    lines += ["", f"准入压力记录 {len(ss)} 个 busy 请求，均返回 TEAM_BUSY；中位拒绝耗时 "
              f"{statistics.median([x['ms'] for x in ss]):.1f} ms。" if ss else "",
              "", "缺失：B0 固定成员上限、B1 用户态团队资源管理基线；连续 300 轮稳定性测试未做（仅 108 团队）。"]
    (e / "report.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    write_df(pd.DataFrame([
        dict(experiment_id="E11", baseline="B0", impl="fixed_member_cap", status="not_run", scenario="continuous", n_blocks=0, source="missing"),
        dict(experiment_id="E11", baseline="B1", impl="userspace_team_resource_mgmt", status="not_run", scenario="continuous", n_blocks=0, source="missing"),
        dict(experiment_id="E11", baseline="Ours", impl="domain_lifecycle_governance", status="partial", scenario="108 teams; 55 busy", n_blocks=108, source="e11.jsonl; stress.jsonl"),
    ]), e / "plan.csv")


def summarize_e10():
    e = P18 / "E10"
    logs = sorted((e / "raw/e10").glob("[0-9]/serial.log"))
    rows = []
    for f in logs:
        text = f.read_text(encoding="utf-8", errors="replace")
        rows.append(dict(experiment_id="E10", boot=f.parent.name, file=f.name,
                         cap_smoke=("cap_smoke" in text), context_smoke=("context_smoke" in text),
                         sha256=sha256(f)))
    df = pd.DataFrame(rows)
    write_df(df, e / "summary.csv")
    lines = ["# E10 权限与隔离（PARTIAL）", "",
             f"复用既有 E10：{len(df)} 次独立 QEMU 启动的串口日志（cap_smoke/context_smoke）；"
             "宿主 pytest `mission.xml`、`govern.xml` 原样引用。", "",
             "| 启动 | cap_smoke 出现 | context_smoke 出现 |", "|---|---|---|"]
    for _, r in df.iterrows():
        lines.append(f"| {r['boot']} | {r['cap_smoke']} | {r['context_smoke']} |")
    lines += ["", "缺失：B0 普通进程/文件访问规则、B1 用户态工具权限检查基线（信任边界与授权语义不同，未实现对照）；"
              "有限用例通过不能解释为全面安全证明。"]
    (e / "report.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    write_df(pd.DataFrame([
        dict(experiment_id="E10", baseline="B0", impl="unix_process_rules", status="not_run", scenario="permission suite", n_blocks=0, source="missing"),
        dict(experiment_id="E10", baseline="B1", impl="userspace_tool_check", status="not_run", scenario="permission suite", n_blocks=0, source="missing"),
        dict(experiment_id="E10", baseline="Ours", impl="kernel_capability_agentdomain", status="partial", scenario="10 boots + host tests", n_blocks=10, source="e10 logs + xml"),
    ]), e / "plan.csv")


def summarize_e12():
    e = P18 / "E12"
    formal = e / "raw/formal.jsonl"
    pilot = e / "raw/pilot.jsonl"
    rows = []
    source = None
    if formal.exists():
        rows = [json.loads(x) for x in formal.read_text(encoding="utf-8").splitlines() if x.strip()]
        source = "P18_formal"
    elif (e / "raw/e12.jsonl").exists():
        rows = [json.loads(x) for x in (e / "raw/e12.jsonl").read_text(encoding="utf-8").splitlines() if x.strip()]
        source = "old_E12"
    if not rows:
        (e / "report.md").write_text("# E12 pending\n", encoding="utf-8")
        return
    norm = []
    for r in rows:
        roles = r.get("role_names", r.get("roles"))
        role_count = len(roles) if isinstance(roles, list) else (int(roles) if isinstance(roles, (int, float)) else 0)
        norm.append(dict(
            experiment_id="E12", batch=source, run_id=r.get("run_id", f"{r.get('block')}-{r.get('case')}-{r.get('arm')}"),
            block_id=r.get("block", r.get("block_id")), scenario=r.get("case", r.get("scenario")),
            arm=r.get("arm"), baseline_code={"single": "B0", "fixed": "B1", "python_dag": "B2", "langgraph": "B3", "dynamic": "Ours", "noexample": "B0"}.get(r.get("arm"), ""),
            boot_id=r.get("boot", ""), success=bool(r.get("ok")), failure_reason=r.get("failure_reason", "") or r.get("error", ""),
            duration_ms=r.get("ms", r.get("duration_ms")), calls=r.get("calls"), total_tokens=r.get("tokens", r.get("total_tokens")),
            input_tokens=r.get("input_tokens"), output_tokens=r.get("output_tokens"),
            rpc_count=r.get("rpc_count", r.get("rpc")), role_count=role_count,
            released=r.get("released", 0), model=r.get("model", ""), image_id=r.get("image_id", r.get("image", "")),
            status=json.dumps(r.get("status"), ensure_ascii=False) if r.get("status") is not None else "",
            queue=json.dumps(r.get("queue"), ensure_ascii=False) if r.get("queue") is not None else "",
            report_sha256=r.get("digest", r.get("body_sha256", "")),
            timing_scope="after_input_setup_to_report_readback_including_network_model",
        ))
    df = pd.DataFrame(norm)
    write_df(df, e / "samples.csv")
    summ = []
    for (arm,), g in df.groupby(["arm"]):
        ms = g["duration_ms"].astype(float)
        summ.append(dict(experiment_id="E12", batch=source, variant=arm,
                         attempts=len(g), success=int(g.success.sum()),
                         success_rate=round(g.success.mean(), 4), median_ms=float(ms.median()),
                         p95_ms=float(ms.quantile(0.95)), mean_ms=float(ms.mean()),
                         mean_tokens=float(g.total_tokens.fillna(0).mean()),
                         total_tokens=int(g.total_tokens.fillna(0).sum()),
                         mean_calls=float(g.calls.fillna(0).mean()),
                         mean_rpc=float(g.rpc_count.fillna(0).mean()),
                         mean_roles=float(g.role_count.fillna(0).mean()),
                         released_total=int(g.released.fillna(0).sum())))
    summary = pd.DataFrame(summ)
    summary["c_token_per_success"] = summary.apply(
        lambda r: (r["total_tokens"] / r["success"]) if r["success"] else float("nan"), axis=1)
    summary["c_time_per_success_ms"] = summary.apply(
        lambda r: (r["mean_ms"] * r["attempts"] / r["success"]) if r["success"] else float("nan"), axis=1)
    write_df(summary, e / "summary.csv")
    # paired effects for arms on identical (block,case)
    effects = []
    arms = list(df["arm"].unique())
    base_arm = "fixed" if "fixed" in arms else arms[0]
    for arm in arms:
        if arm == base_arm:
            continue
        for metric in ("duration_ms", "total_tokens"):
            a = df[df.arm == base_arm].set_index(["block_id", "scenario"])[metric]
            b = df[df.arm == arm].set_index(["block_id", "scenario"])[metric]
            idx = a.index.intersection(b.index)
            if len(idx) < 2:
                continue
            p = pd.DataFrame({"block_id": [f"{x[0]}-{x[1]}" for x in idx],
                              "scenario": [x[1] for x in idx],
                              "base": a.loc[idx].values.astype(float),
                              "trial": b.loc[idx].values.astype(float)})
            s = paired_summary(p, experiment_id="E12", baseline=base_arm, trial=arm,
                               metric=metric, batch=source, unit="ms" if metric == "duration_ms" else "tokens",
                               timing_scope="after_input_setup_to_report_readback_including_network_model")
            effects.append(s)
    eff = pd.concat(effects, ignore_index=True) if effects else pd.DataFrame()
    write_df(eff, e / "paired_effects.csv")
    # overall arm contrasts across all 30 matched (block, case) cells
    over = []
    for base_arm2, trial_arm in (("fixed", "dynamic"), ("fixed", "single"),
                                 ("fixed", "python_dag"), ("fixed", "langgraph"),
                                 ("single", "langgraph"), ("python_dag", "langgraph"),
                                 ("single", "python_dag")):
        a0 = df[df.arm == base_arm2].set_index(["block_id", "scenario"])
        b0 = df[df.arm == trial_arm].set_index(["block_id", "scenario"])
        idx = a0.index.intersection(b0.index)
        if len(idx) < 2:
            continue
        for metric in ("duration_ms", "total_tokens", "rpc_count"):
            xs = a0.loc[idx, metric].astype(float).tolist()
            ys = b0.loc[idx, metric].astype(float).tolist()
            diffs = [y - x for x, y in zip(xs, ys)]
            lo, hi = _boot(diffs)
            over.append(dict(
                experiment_id="E12", batch=source, baseline=base_arm2, trial=trial_arm,
                metric=metric, n_pairs=len(idx), base_median=float(statistics.median(xs)),
                trial_median=float(statistics.median(ys)),
                paired_delta=float(statistics.median(diffs)), low=lo, high=hi,
                ci_source=f"paired_block_bootstrap_10000_seed{SEED}", seed=SEED))
    write_df(pd.DataFrame(over), e / "overall_effects.csv")
    # failures
    fails = df[~df.success].copy()
    write_df(fails, e / "failures.csv")
    lines = ["# E12 真实大模型与外部框架端到端对照", "",
             f"数据来源：`{source}`。DeepSeek Flash；每次尝试使用独立临时 Guest；"
             "计时从输入准备完成到报告回读，包含真实网络模型请求，不含 Guest 启动与建数。", "",
             "## 各臂汇总", "",
             "| 臂 | 基线 | 尝试 | 成功 | 成功率 | 中位 ms | P95 ms | 平均 Token | 平均调用 | 平均 RPC | 角色均值 | C_token/成功 | C_time/成功 ms |",
             "|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|"]
    for _, r in summary.iterrows():
        code = {"single": "B0", "fixed": "B1", "python_dag": "B2", "langgraph": "B3", "dynamic": "Ours"}.get(r.variant, "")
        lines.append(f"| {r.variant} | {code} | {int(r.attempts)} | {int(r.success)} | {r.success_rate:.1%} | "
                     f"{r.median_ms:.1f} | {r.p95_ms:.1f} | {r.mean_tokens:.1f} | {r.mean_calls:.2f} | "
                     f"{r.mean_rpc:.2f} | {r.mean_roles:.2f} | {r.c_token_per_success:.1f} | {r.c_time_per_success_ms:.1f} |")
    if over:
        lines += ["", "## 总体配对效应（按 block×case 配对，n=30；bootstrap 10,000 次，种子 20270102）", "",
                  "| 基线 → 实验 | 指标 | 基线中位数 | 实验中位数 | 配对差 | 95% CI | n |", "|---|---|---:|---:|---:|---|---:|"]
        for r in over:
            lines.append(f"| {r['baseline']} → {r['trial']} | {r['metric']} | {r['base_median']:.4g} | {r['trial_median']:.4g} | "
                         f"{r['paired_delta']:+.4g} | [{r['low']:+.4g}, {r['high']:+.4g}] | {int(r['n_pairs'])} |")
        lines += ["", "逐场景（每格 5 对）配对效应见 `paired_effects.csv`；`overall_effects.csv` 为总体表。"]
    lines += ["", "## 各臂通过数按场景（每格 5 次）", "",
              "| 场景 | single | fixed | python_dag | langgraph | dynamic |",
              "|---|---:|---:|---:|---:|---:|"]
    pv = df.pivot_table(index="scenario", columns="arm", values="success", aggfunc="sum")
    for sc in ("healthy", "alert", "unknown", "mixed", "burst", "incomplete"):
        if sc in pv.index:
            lines.append(f"| {sc} | " + " | ".join(
                str(int(pv.loc[sc, a])) if a in pv.columns else "—"
                for a in ("single", "fixed", "python_dag", "langgraph", "dynamic")) + " |")
    if pilot.exists():
        pr = [json.loads(x) for x in pilot.read_text(encoding="utf-8").splitlines() if x.strip()]
        lines += ["", f"Pilot 文件存在：{len(pr)} 次（单独存放，不纳入上表正式统计）。"]
    lines += ["", "## 边界与不可比之处", "",
              "- `single/python_dag/langgraph` 共用同一分类 Prompt、同一模型与一次调用预算，可隔离宿主编排/框架开销；"
              "`fixed/dynamic` 使用 Guest 内置分类算子，模型只负责字段选择/规划，算法路径不同，不能把准确率差异单独归因于智能体数量。",
              "- 当前代码对标准告警 goal 的 `dynamic` 会由 `_determinate_plan` 走确定性本地规划，"
              "因此其模型调用次数/Token 与 fixed 相同，不包含规划模型调用；旧 E12（3 次、约 710 Token）是历史代码快照，不能与新批混算。",
              "- 失败尝试的时间与 Token 全部保留（失败样本仍产生费用）；成本指标按全部尝试汇总，不丢弃失败任务。",
              "- 旧 E12 批次（90 次 single/fixed/dynamic）与 P18 新批分开存放于 raw/，不合并统计。",
              "- 真实模型端到端时间受共享宿主与网络服务时段影响；失败原因见 failures.csv。"]
    (e / "report.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    write_df(pd.DataFrame([
        dict(experiment_id="E12", baseline="B0", impl="single_model", status="pass" if len(df[df.arm == "single"]) >= 30 else "partial",
             scenario="6 alert cases x5 blocks", n_blocks=len(df[df.arm == "single"]), source="E12/raw/formal.jsonl"),
        dict(experiment_id="E12", baseline="B1", impl="fixed_team", status="pass" if len(df[df.arm == "fixed"]) >= 30 else "partial",
             scenario="6 alert cases x5 blocks", n_blocks=len(df[df.arm == "fixed"]), source="E12/raw/formal.jsonl"),
        dict(experiment_id="E12", baseline="B2", impl="python_dag", status="pass" if len(df[df.arm == "python_dag"]) >= 30 else "partial",
             scenario="6 alert cases x5 blocks", n_blocks=len(df[df.arm == "python_dag"]), source="E12/raw/formal.jsonl"),
        dict(experiment_id="E12", baseline="B3", impl="langgraph", status="pass" if len(df[df.arm == "langgraph"]) >= 30 else "partial",
             scenario="6 alert cases x5 blocks", n_blocks=len(df[df.arm == "langgraph"]), source="E12/raw/formal.jsonl"),
        dict(experiment_id="E12", baseline="Ours", impl="dynamic_team", status="pass" if len(df[df.arm == "dynamic"]) >= 30 else "partial",
             scenario="6 alert cases x5 blocks", n_blocks=len(df[df.arm == "dynamic"]), source="E12/raw/formal.jsonl"),
    ]), e / "plan.csv")


def build_analysis():
    a = P18 / "analysis"
    a.mkdir(exist_ok=True)
    summaries = []
    for i in range(1, 7):
        f = P18 / f"E{i:02d}" / "summary.csv"
        if f.exists():
            s = pd.read_csv(f)
            if "experiment_id" in s:
                summaries.append(s)
    e12s = P18 / "E12" / "paired_effects.csv"
    if e12s.exists():
        summaries.append(pd.read_csv(e12s))
    combined = pd.concat(summaries, ignore_index=True, sort=False) if summaries else pd.DataFrame()
    write_df(combined, a / "comparisons.csv")
    pe_cols = [c for c in ["experiment_id", "batch", "scenario", "contrast", "baseline", "trial",
                           "metric", "unit", "n_blocks", "base_median", "trial_median",
                           "paired_delta", "low", "high", "faster", "higher", "ties"] if c in combined]
    write_df(combined[pe_cols], a / "paired_effects.csv")
    ci = combined[[c for c in ["experiment_id", "batch", "contrast", "metric", "paired_delta",
                               "low", "high", "n_blocks", "seed", "ci_source"] if c in combined]].copy()
    write_df(ci, a / "confidence_intervals.csv")
    # failures
    fails = []
    for e in ("E12",):
        for f in (P18 / e / "failures.csv", P18 / e / "raw/pilot_failures.csv"):
            if f.exists():
                d = pd.read_csv(f)
                if len(d):
                    if "experiment_id" not in d:
                        d.insert(0, "experiment_id", e)
                    fails.append(d)
    for i in (7, 8):
        f = P18 / f"E{i:02d}" / "samples.csv"
        if f.exists():
            d = pd.read_csv(f)
            okcol = "success" if "success" in d else "ok"
            if okcol in d:
                bad = d[~d[okcol].astype(bool)].copy()
                if len(bad):
                    if "experiment_id" not in bad:
                        bad.insert(0, "experiment_id", f"E{i:02d}")
                    fails.append(bad)
    fdf = pd.concat(fails, ignore_index=True, sort=False) if fails else pd.DataFrame()
    write_df(fdf, a / "failures.csv")
    # pareto: E12 arms (Token/time/success) + E3 comms tradeoff
    rows = []
    e12s = P18 / "E12" / "summary.csv"
    if e12s.exists():
        s = pd.read_csv(e12s)
        for _, r in s.iterrows():
            rows.append(dict(domain="E12", method=r["variant"], x_metric="mean_tokens",
                             x=r["mean_tokens"], y_metric="success_rate", y=r["success_rate"],
                             secondary_metric="median_ms", secondary=r["median_ms"],
                             n=int(r["attempts"]), note="real DeepSeek; after input setup"))
    e3s = P18 / "E03" / "summary.csv"
    if e3s.exists():
        s = pd.read_csv(e3s)
        for metric in ("misses", "delivery_us"):
            r = s[(s.scenario == "chain-delay") & (s.metric == metric)]
            if len(r):
                # represent trial (blocking) vs baseline (poll) as methods
                r = r.iloc[0]
                rows.append(dict(domain="E03", method="poll_with_yield", x_metric=metric,
                                 x=r.base_median, y_metric="paired_delta",
                                 y=r.paired_delta, secondary_metric="n_blocks",
                                 secondary=r.n_blocks, n=int(r.n_blocks),
                                 note="communication tradeoff; CPU time not measured"))
                rows.append(dict(domain="E03", method="blocking_wait", x_metric=metric,
                                 x=r.trial_median, y_metric="paired_delta",
                                 y=r.paired_delta, secondary_metric="n_blocks",
                                 secondary=r.n_blocks, n=int(r.n_blocks),
                                 note="communication tradeoff; CPU time not measured"))
    write_df(pd.DataFrame(rows), a / "pareto.csv")
    # plot_long: tidy long table for plotting
    long = []
    def add_long(exp, batch, block, scenario, series, metric, value, unit):
        long.append(dict(experiment_id=exp, batch=batch, block_id=block, scenario=scenario,
                         series=series, metric=metric, value=float(value), unit=unit))
    for exp in ("E01", "E02", "E03", "E05"):
        f = P18 / exp / "samples.csv"
        if not f.exists():
            continue
        d = pd.read_csv(f)
        for _, r in d.iterrows():
            unit = {"delivery_us": "us", "ms": "ms", "elapsed_ms": "ms",
                    "frames_written": "frames", "launches": "instances",
                    "jain": "index"}.get(r.metric, "%" if "_pct" in str(r.metric) else "")
            add_long(exp, r.get("batch", ""), r.get("block_id"), r.get("scenario"),
                     r.get("baseline"), r.metric, r.base_value, unit)
            add_long(exp, r.get("batch", ""), r.get("block_id"), r.get("scenario"),
                     r.get("trial"), r.metric, r.trial_value, unit)
    for exp in ("E04", "E06"):
        f = P18 / exp / "samples.csv"
        if f.exists():
            d = pd.read_csv(f)
            for _, r in d.iterrows():
                add_long(exp, r.get("batch", ""), r.get("block_id"), r.get("scenario"),
                         r.get("variant"), "ms", r.get("ms"), "ms")
                if pd.notna(r.get("wall_ms")):
                    add_long(exp, r.get("batch", ""), r.get("block_id"), r.get("scenario"),
                             r.get("variant"), "wall_ms", r.get("wall_ms"), "ms")
    for exp, f, armcol, metrics in (
        ("E12", P18 / "E12/samples.csv", "arm", [("duration_ms", "ms"), ("total_tokens", "tokens"),
                                                   ("calls", "calls"), ("rpc_count", "rpc")]),
    ):
        if f.exists():
            d = pd.read_csv(f)
            for _, r in d.iterrows():
                for m, u in metrics:
                    if m in d and pd.notna(r.get(m)):
                        add_long(exp, r.get("batch", ""), r.get("block_id"), r.get("scenario"),
                                 r.get(armcol), m, r.get(m), u)
    write_df(pd.DataFrame(long), a / "plot_long.csv")


def build_ablation():
    """Mechanism-level ablation map from existing paired evidence only.

    No unified end-to-end ablation is fabricated: each row states the isolated
    mechanism contrast, its metric and its own comparable scope.
    """
    out = []
    def add(aid, mech, exp, base, trial, scenario, metric, delta, low, high,
            n, batch, note=""):
        out.append(dict(ablation_id=aid, mechanism=mech, experiment_id=exp,
                        baseline=base, trial=trial, scenario=scenario, metric=metric,
                        effect_trial_minus_base=delta, low=low, high=high,
                        n_blocks=n, batch=batch, note=note))
    def pick(exp, scenario, metric, base, trial):
        s = pd.read_csv(P18 / exp / "summary.csv")
        hit = s[(s.scenario == scenario) & (s.metric == metric) &
                (s.baseline == base) & (s.trial == trial)]
        return hit.iloc[0] if len(hit) else None
    # A1 domain-fair scheduling off (flat vs fair)
    for sc, metric, note in [
        ("E1-burn-B64-W1", "jain", "CPU-bound B64 W1 Jain; yield shows same direction"),
        ("E1-burn-B64-W1", "b_pct", "B domain CPU share (%)"),
        ("E1-yield-B64-W1", "jain", "yield workload"),
    ]:
        r = pick("E01", sc, metric, "flat", "fair")
        if r is not None:
            add("A1", "Domain-fair scheduling", "E01", "flat(B0)", "fair(Ours)", sc, metric,
                r.paired_delta, r.low, r.high, r.n_blocks, "P11_historical_10blocks",
                note + "; historical 10 blocks only")
    # A2 Context Path COW off (copy vs cow)
    for sc, metric, note in [
        ("E3-P8-B4-d0", "frames_written", "0 pages modified"),
        ("E3-P8-B4-d4", "frames_written", "4 pages modified"),
        ("E3-P8-B4-d0", "elapsed_ms", "no significant elapsed change (CI crosses 0)"),
    ]:
        r = pick("E02", sc, metric, "copy", "cow")
        if r is not None:
            add("A2", "Context Path COW", "E02", "copy(B0)", "cow(Ours)", sc, metric,
                r.paired_delta, r.low, r.high, r.n_blocks, "P11_historical_10blocks",
                note + "; historical 10 blocks only")
    # A3 kernel message wait off (poll vs blocking)
    for sc, metric, note in [
        ("chain-delay", "misses", "empty polls eliminated; CPU time not measured"),
        ("chain-delay", "delivery_us", "latency cost of blocking wait (us)"),
        ("strict", "ms", "strict join end-to-end gets slower; chain CI crosses 0"),
    ]:
        r = pick("E03", sc, metric, "poll", "blocking")
        if r is not None:
            add("A3", "Kernel message wait (reply-yield/blocking)", "E03", "poll(B1)", "blocking(Ours)",
                sc, metric, r.paired_delta, r.low, r.high, r.n_blocks,
                "P15_main_delay_30blocks", note)
    # A4 Worker reuse off (b2 vs pool, total)
    reuse = P18 / "E04/raw/p15_reuse_pairs.csv"
    if reuse.exists():
        r = pd.read_csv(reuse)
        sel = r[(r.metric == "total") & (r.baseline == "b2") & (r.trial == "pool")]
        for _, x in sel.iterrows():
            add("A4", "Worker reuse (pool)", "E04", "b2(B3)", "pool(B3)", x["case"], "total_ms",
                x["delta"], x["low"], x["high"], int(x["n"]), "P15_reuse_30blocks",
                f"reduction {x['reduction_pct']:.1f}%; faster {int(x['faster'])}/{int(x['n'])}; "
                "Worker reuse changes process creation/start/IPC/context transfer; not kernel-only gain")
    # A5 on-demand delegation off (fixed vs auto)
    for sc, metric, note in [
        ("healthy", "elapsed_ms", "elapsed saved by skipping verification"),
        ("healthy", "launches", "one fewer launched instance"),
        ("mixed", "elapsed_ms", "mixed input keeps verification; CI direction in P18 seed recompute"),
    ]:
        r = pick("E05", sc, metric, "fixed", "auto")
        if r is not None:
            add("A5", "On-demand verification/delegation", "E05", "fixed(B0)", "auto(Ours)",
                sc, metric, r.paired_delta, r.low, r.high, r.n_blocks,
                "P15_p1417_6blocks", note + "; only 6 pairs")
    # A6 local fault fallback off (restart vs local)
    r = pick("E09", "recovery", "total_ms", "restart", "local")
    if r is not None:
        add("A6", "Local fault fallback", "E09", "restart(B0)", "local(Ours)", "recovery",
            "total_ms", r.paired_delta, r.low, r.high, r.n_blocks,
            "P15_P14-17_6pairs",
            "includes Docker restart/setup and unequal budget; not pure rescheduling cost")
    # A7 deterministic local planning off: model vs local planning (from rcore-plan summary.csv)
    plan_sum = P18 / "E07/raw/rcore-plan/summary.csv"
    if plan_sum.exists():
        ps = pd.read_csv(plan_sum)
        for _, x in ps.iterrows():
            model = ps[(ps["任务"] == x["任务"]) & (ps["规划方式"] == "模型规划")]
            local = ps[(ps["任务"] == x["任务"]) & (ps["规划方式"] == "本地规划")]
            if len(model) and len(local):
                add("A7", "Deterministic local planning", "E07",
                    "model_planning(B1)", "local_planning(Ours)", x["任务"], "median_ms",
                    float(local.iloc[0]["中位ms"]) - float(model.iloc[0]["中位ms"]),
                    None, None,
                    int(str(model.iloc[0]["通过"]).split("/")[1]),
                    "P15_rcore_plan_30or15_pairs",
                    f"tokens {model.iloc[0]['平均Token']} -> {local.iloc[0]['平均Token']}; "
                    f"planning ms {model.iloc[0]['规划中位ms']} -> {local.iloc[0]['规划中位ms']}; "
                    "source report CI: alerts delta 1014.7 [844.2,1348.3], checklist 791.6 [620.0,1374.6]")
    # A8 kernel-assisted set wait off (b2 vs k) from P18 new batch
    for sc in ("chain", "diamond", "strict", "wide", "patrol"):
        r = pick("E06", sc, "ms", "b2", "k")
        if r is not None:
            add("A8", "Kernel-assisted set wait", "E06", "b2(B3)", "k(Ours)", sc, "ms",
                r.paired_delta, r.low, r.high, r.n_blocks, "P18_batch_vBZeVAYx",
                "P18 new batch; all five CIs include zero (no stable benefit)")
    df = pd.DataFrame(out)
    write_df(df, P18 / "ablation/ablation_map.csv")
    lines = ["# P18 消融与机制级证据映射", "",
             "P18 不伪造统一端到端消融：A0（完整系统）没有在同一批次内逐项关闭所有机制，因此下表按机制列出"
             "现有最接近的独立配对证据；每行注明其批次、样本数与可比范围。区间为配对块 bootstrap 95% CI"
             "（P18 统一种子 20270102 复算；A7 的区间来自原 rcore-plan 报告，另行标注）。", "",
             "| 消融 | 机制 | 实验 | 对比（基线→实验） | 场景 | 指标 | 效应（实验−基线） | 95% CI | n | 批次 | 备注 |",
             "|---|---|---|---|---|---|---:|---|---:|---|---|"]
    for _, r in df.iterrows():
        ci = "—" if pd.isna(r["low"]) else f"[{r['low']:+.4g}, {r['high']:+.4g}]"
        lines.append(f"| {r.ablation_id} | {r.mechanism} | {r.experiment_id} | {r.baseline} → {r.trial} | "
                     f"{r.scenario} | {r.metric} | {r.effect_trial_minus_base:+.4g} | {ci} | "
                     f"{int(r.n_blocks)} | {r.batch} | {r.note} |")
    lines += ["", "## 未完成/不存在的消融", "",
              "- A0 统一端到端全系统消融：未运行（需要同一批次内逐项关闭域调度/COW/消息等待/Worker 复用/"
              "按需委派/故障替补/本地规划/集合等待，当前基础设施不支持无副作用逐项切换；不拼凑）。",
              "- A1/A2 仅有 P11 历史 10 块；A4 为 P15 reuse 30 块但含进程创建/启动/上下文传递耦合；"
              "A8 为 P18 新批 30 块，结论为内核集合等待相对 b2 无稳定收益（区间全部跨 0）。"]
    (P18 / "ablation/README.md").write_text("\n".join(lines) + "\n", encoding="utf-8")


def main():
    for i in range(1, 13):
        (P18 / f"E{i:02d}").mkdir(parents=True, exist_ok=True)
    archive_e01()
    archive_e02()
    archive_e03()
    archive_e04_e06()
    archive_e05()
    copy_existing_host_jsonl()
    summarize_e07()
    summarize_e08_e09_e11()
    summarize_e10()
    summarize_e12()
    build_analysis()
    build_ablation()
    print("archive updated:", P18)


if __name__ == "__main__":
    main()
