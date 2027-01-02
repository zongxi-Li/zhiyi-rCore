#!/usr/bin/env python3
"""P18 result figures (Python / matplotlib backend, nature-figure workflow).

Figures (183 mm double-column, Arial, editable SVG/PDF, 600 dpi PNG/TIFF):
  Fig1  E4/E6 paired effects: Guest-local gains and residual mechanism contrasts
  Fig2  E4/E6 absolute median elapsed time by execution mode
  Fig3  E12 five-arm real-DeepSeek comparison (success, duration, cost/success)
  Fig4  E6 Bridge RTT sensitivity (exploratory, 10 blocks, strict graph)
  Fig5  Historical E1 domain-fair scheduling (P11, 10 blocks)
  Fig6  Historical E2 copy-on-write context (P11, 10 blocks)
  Fig7  Historical E3 message waiting (P15, 30 blocks)
  Fig8  Historical E11 continuous run and admission governance (P15, 108 teams)
  Fig9  Historical E5 dynamic heterogeneous agent assembly (P15, 6 pairs)
  Fig10 Historical E7 natural-language team formation (P15)
  Fig11 Historical E8 autonomous negotiation / delegation (P15, 6 pairs)
  Fig12 Historical E9 fault recovery and containment (P15)
  Fig13 Historical E10 kernel capability / isolation checks (10 boots)

All values are read from output/rcore-P18 canonical tables (bootstrap seed
20270102, 10,000 resamples, 95% exploratory intervals, no multiplicity
correction).  Multi-panel alignment and final PDF collision/glyph QA are run
inside this script via the nature-figure helper scripts.
"""
from __future__ import annotations

import argparse
import json
import math
import re
import subprocess
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

import numpy as np
import pandas as pd
import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt  # noqa: E402
from matplotlib.lines import Line2D  # noqa: E402
from matplotlib.ticker import MaxNLocator  # noqa: E402
from matplotlib.transforms import ScaledTranslation  # noqa: E402

plt.rcParams["font.family"] = "sans-serif"
plt.rcParams["font.sans-serif"] = ["Arial", "DejaVu Sans", "Liberation Sans"]
plt.rcParams.update({"svg.fonttype": "none", "pdf.fonttype": 42})
plt.rcParams.update({
    "font.size": 7,
    "axes.titlesize": 8,
    "axes.labelsize": 7,
    "xtick.labelsize": 6.6,
    "ytick.labelsize": 6.8,
    "legend.fontsize": 6.8,
    "axes.titlepad": 4,
    "axes.linewidth": 0.6,
    "axes.spines.right": False,
    "axes.spines.top": False,
    "axes.edgecolor": "#3F4850",
    "axes.labelcolor": "#1F2937",
    "text.color": "#1F2937",
    "xtick.color": "#3F4850",
    "ytick.color": "#3F4850",
    "xtick.major.size": 2.4,
    "ytick.major.size": 2.4,
    "xtick.major.width": 0.6,
    "ytick.major.width": 0.6,
    "xtick.major.pad": 2.2,
    "ytick.major.pad": 2.2,
    "legend.frameon": False,
    "axes.unicode_minus": True,
    "savefig.facecolor": "white",
    "figure.facecolor": "white",
})

MM = 1.0 / 25.4
WIDTH_MM = 183.0

INK = "#1F2937"
MUTED = "#5B6470"
NEUTRAL = "#8C9199"
SERIAL = "#B9BEC5"
HOST = "#5B6470"
PACK = "#B08968"
B2 = "#2F6DB3"
KWAIT = "#0F4D92"
INLINE = "#42949E"
LG = "#7A6A9E"
DASH = (0, (4.0, 2.5))

# Aliases used by the historical figures (same semantic palette as Fig1-4).
BASELINE = NEUTRAL
OURS = KWAIT
OURS_DOT = B2

GRAPHS = ["chain", "diamond", "strict", "wide", "patrol"]
GRAPH_LABELS = {"chain": "Chain", "diamond": "Diamond", "strict": "Strict join",
                "wide": "Wide", "patrol": "File patrol"}


def add_panel_label(ax, letter):
    offset = ScaledTranslation(-4 / 72, 4 / 72, ax.figure.dpi_scale_trans)
    ax.text(0, 1, letter, transform=ax.transAxes + offset, fontsize=9,
            fontweight="bold", ha="left", va="bottom", color=INK,
            clip_on=False, zorder=30)


def top_legend(fig, entries, ncol=None, y=0.985, columnspacing=1.4):
    handles = []
    for label, color, marker, ms in entries:
        handles.append(Line2D([], [], linestyle="none", marker=marker,
                              markerfacecolor=color, markeredgecolor="none",
                              markersize=ms, label=label))
    fig.legend(handles=handles, loc="upper center", bbox_to_anchor=(0.5, y),
               ncol=ncol or len(entries), frameon=False, fontsize=6.8,
               handletextpad=0.35, columnspacing=columnspacing,
               borderaxespad=0.0)


def clean_horizontal(ax):
    ax.spines["left"].set_visible(False)
    ax.spines["bottom"].set_visible(True)
    ax.tick_params(axis="y", length=0, pad=3.0)
    ax.tick_params(axis="x", length=2.4)


def clean_vertical(ax):
    ax.spines["left"].set_visible(True)
    ax.spines["bottom"].set_visible(True)
    ax.tick_params(axis="y", length=2.4, pad=2.2)
    ax.tick_params(axis="x", length=2.4, pad=2.2)


def spread_offsets(n, amp):
    if n <= 1:
        return np.zeros(n)
    for mult in (7, 11, 13, 17, 19, 23, 29, 3, 5):
        if math.gcd(mult, n) == 1:
            order = (np.arange(n) * mult) % n
            return (order / (n - 1) - 0.5) * 2.0 * amp
    return np.linspace(-amp, amp, n)


def fmt_delta(v, nd=2):
    s = f"{v:.{nd}f}"
    return ("\u2212" + s[1:]) if s.startswith("-") else ("+" + s if v > 0 else s)


def finalize(fig, stem, scripts, panel_labels=True):
    from audit_panel_alignment import require_matplotlib_panel_alignment
    from figure_safety import apply_journal_suptitle_spacing

    apply_journal_suptitle_spacing(fig)
    require_matplotlib_panel_alignment(
        fig, json_out=f"{stem}.alignment.json", overlay_svg=f"{stem}.alignment.svg",
        tolerance_pt=1.5, gutter_tolerance_pt=1.5,
        require_panel_labels=panel_labels, strict=True,
    )
    fig.savefig(f"{stem}.svg")
    fig.savefig(f"{stem}.pdf")
    fig.savefig(f"{stem}.png", dpi=600)
    fig.savefig(f"{stem}.tiff", dpi=600, pil_kwargs={"compression": "tiff_lzw"})
    plt.close(fig)
    ta = subprocess.run([sys.executable, str(scripts / "audit_pdf_text.py"),
                         f"{stem}.pdf", "--min-pt", "5", "--json"],
                        capture_output=True, text=True, encoding="utf-8")
    Path(f"{stem}.text-audit.json").write_text(ta.stdout or ta.stderr, encoding="utf-8")
    co = subprocess.run([sys.executable, str(scripts / "audit_figure_collisions.py"),
                         f"{stem}.pdf", "--json-out", f"{stem}.collision-audit.json",
                         "--overlay-pdf", f"{stem}.collision-audit.pdf"],
                        capture_output=True, text=True, encoding="utf-8")
    verdict = "n/a"
    try:
        verdict = json.loads(Path(f"{stem}.collision-audit.json").read_text(encoding="utf-8")).get("verdict", "n/a")
    except Exception:
        pass
    print(f"[{stem.name}] text-audit rc={ta.returncode} collision rc={co.returncode} verdict={verdict}", flush=True)
    if ta.returncode not in (0,) or co.returncode not in (0,):
        print(ta.stdout[-1200:], co.stdout[-2000:], file=sys.stderr)


def load_data(root):
    e06_sum = pd.read_csv(root / "E06/summary.csv")
    e06 = pd.read_csv(root / "E06/samples.csv")
    rtt = pd.read_csv(root / "E06/rtt_summary.csv")
    e12_sum = pd.read_csv(root / "E12/summary.csv")
    e12 = pd.read_csv(root / "E12/samples.csv")
    return e06_sum, e06, rtt, e12_sum, e12


def wilson(k, n, z=1.959963984540054):
    p = k / n
    den = 1 + z * z / n
    centre = (p + z * z / (2 * n)) / den
    half = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / den
    return max(0.0, centre - half), min(1.0, centre + half)


# --------------------------------------------------------------------------
# Fig1  E4/E6 paired effects
# --------------------------------------------------------------------------
def figure_1(root, out, source, scripts):
    e06_sum, e06, _, _, _ = load_data(root)
    wanted = [("b2", "host"), ("b2", "pack"), ("pack", "host"), ("k", "b2"), ("inline", "b2")]
    sub = e06_sum[e06_sum.apply(lambda r: (r.trial, r.baseline) in wanted, axis=1)].copy()
    sub["contrast_key"] = sub.trial + "|" + sub.baseline
    sub = sub[sub.scenario.isin(GRAPHS)]
    sub["graph_label"] = sub.scenario.map(GRAPH_LABELS)
    sub.to_csv(source / "F1_paired_effects.csv", index=False)

    wide = e06.pivot_table(index=["scenario", "block_id"], columns="variant",
                           values="ms").reset_index()
    for trial, base in wanted:
        wide[f"d|{trial}|{base}"] = wide[trial] - wide[base]
    wide = wide[wide.scenario.isin(GRAPHS)].copy()
    wide.to_csv(source / "F1_paired_block_deltas.csv", index=False)

    fig, (ax_a, ax_b) = plt.subplots(1, 2, figsize=(WIDTH_MM * MM, 88 * MM))
    fig.subplots_adjust(left=0.105, right=0.985, bottom=0.16, top=0.845, wspace=0.20)
    ymap = {g: 4 - i for i, g in enumerate(GRAPHS)}
    yticks = list(range(5))

    def block_cloud(ax, trial, base, yoff, color, amp=0.085, s=4.6, alpha=0.27):
        col = f"d|{trial}|{base}"
        for i, g in enumerate(GRAPHS):
            vals = wide[wide.scenario == g][col].to_numpy(dtype=float)
            ax.scatter(vals, ymap[g] + yoff + spread_offsets(len(vals), amp),
                       s=s, color=color, alpha=alpha, edgecolors="none",
                       linewidths=0, zorder=3)

    def med_ci(ax, trial, base, yoff, color, marker, ms):
        for _, r in sub[(sub.trial == trial) & (sub.baseline == base)].iterrows():
            y = ymap[r.scenario] + yoff
            ax.errorbar(r.paired_delta, y,
                        xerr=[[r.paired_delta - r.low], [r.high - r.paired_delta]],
                        fmt=marker, color=color, ecolor=color, ms=ms, elinewidth=1.2,
                        capsize=2.0, capthick=1.1, markerfacecolor=color,
                        markeredgecolor="white", markeredgewidth=0.5, zorder=8)

    # ---- panel a: locality contrasts + per-block clouds + median labels ----
    ax_a.axvline(0, color=MUTED, lw=0.8, ls=DASH, zorder=1)
    off_a = {("b2", "host"): +0.13, ("b2", "pack"): -0.13}
    styles_a = {
        ("b2", "host"): (KWAIT, "s", 4.4),
        ("b2", "pack"): (INLINE, "o", 4.4),
    }
    for key, (color, marker, ms) in styles_a.items():
        trial, base = key
        block_cloud(ax_a, trial, base, off_a[key], color)
        med_ci(ax_a, trial, base, off_a[key], color, marker, ms)
        rows = sub[(sub.trial == trial) & (sub.baseline == base)]
        for _, r in rows.iterrows():
            ax_a.text(25.0, ymap[r.scenario] + off_a[key],
                      fmt_delta(r.paired_delta, 1), ha="right", va="center",
                      fontsize=6.4, color=color, zorder=12)
    ax_a.text(25.0, 4.57, "median (ms)", ha="right", va="center",
              fontsize=6.0, color=MUTED, zorder=12)
    ax_a.set_xlim(-108, 27)
    ax_a.set_ylim(-0.62, 4.68)
    ax_a.set_xticks([-90, -60, -30, 0])
    ax_a.set_yticks(yticks)
    ax_a.set_yticklabels([GRAPH_LABELS[g] for g in reversed(GRAPHS)])
    ax_a.set_xlabel("Paired difference in elapsed time (ms)")
    ax_a.set_title("Guest-local execution")
    clean_horizontal(ax_a)

    # ---- panel b: residual mechanism contrasts with per-block clouds ----
    ax_b.axvline(0, color=MUTED, lw=0.8, ls=DASH, zorder=1)
    for trial, base, off, color, marker, ms in [
        ("pack", "host", +0.22, PACK, "^", 4.4),
        ("k", "b2", 0.0, NEUTRAL, "D", 3.8),
        ("inline", "b2", -0.22, LG, "v", 4.2),
    ]:
        block_cloud(ax_b, trial, base, off, color, amp=0.080, s=4.2, alpha=0.25)
        med_ci(ax_b, trial, base, off, color, marker, ms)
    ax_b.set_xlim(-50, 48)
    ax_b.set_ylim(-0.62, 4.62)
    ax_b.set_xticks([-40, -20, 0, 20, 40])
    ax_b.set_yticks(yticks)
    ax_b.set_yticklabels([])
    ax_b.set_xlabel("Paired difference in elapsed time (ms)")
    ax_b.set_title("Residual mechanism contrasts")
    clean_horizontal(ax_b)

    add_panel_label(ax_a, "a")
    add_panel_label(ax_b, "b")
    top_legend(fig, [
        ("b2 \u2212 host", KWAIT, "s", 4.4),
        ("b2 \u2212 pack", INLINE, "o", 4.4),
        ("pack \u2212 host", PACK, "^", 4.4),
        ("k \u2212 b2", NEUTRAL, "D", 3.8),
        ("inline \u2212 b2", LG, "v", 4.2),
    ], ncol=5, columnspacing=1.6)
    finalize(fig, out / "P18_Fig1_dispatch_execution_effects", scripts)


# --------------------------------------------------------------------------
# Fig2  Absolute median elapsed time by mode
# --------------------------------------------------------------------------
def figure_2(root, out, source, scripts):
    _, e06, _, _, _ = load_data(root)
    piv = e06.groupby(["scenario", "variant"])["ms"].median().reset_index()
    piv["graph_label"] = piv.scenario.map(GRAPH_LABELS)
    piv.to_csv(source / "F2_median_elapsed_by_mode.csv", index=False)

    fig, ax = plt.subplots(1, 1, figsize=(WIDTH_MM * MM, 84 * MM))
    fig.subplots_adjust(left=0.105, right=0.975, bottom=0.155, top=0.825)
    modes = [("serial", SERIAL, "o", 4.0), ("host", HOST, "s", 4.2),
             ("pack", PACK, "^", 4.4), ("b2", B2, "D", 3.8),
             ("k", KWAIT, "s", 4.0), ("inline", INLINE, "o", 4.0)]
    offsets = {"serial": +0.27, "host": +0.16, "pack": +0.05,
               "b2": -0.06, "k": -0.17, "inline": -0.28}
    ymap = {g: 4 - i for i, g in enumerate(GRAPHS)}
    for mode, color, marker, ms in modes:
        rows = piv[piv["variant"] == mode]
        xs = rows["ms"].to_numpy()
        ys = np.array([ymap[g] + offsets[mode] for g in rows["scenario"]])
        ax.scatter(xs, ys, s=18 if mode in ("serial", "k") else 16, color=color,
                   marker=marker, edgecolors="white", linewidths=0.45, zorder=5)
    ax.set_xlim(0, 105)
    ax.set_ylim(-0.62, 4.62)
    ax.set_xticks([0, 20, 40, 60, 80, 100])
    ax.set_yticks(list(range(5)))
    ax.set_yticklabels([GRAPH_LABELS[g] for g in reversed(GRAPHS)])
    ax.set_xlabel("Median whole-graph elapsed time (ms)")
    ax.set_title("Median elapsed time by execution mode")
    clean_horizontal(ax)
    top_legend(fig, [(m, c, mk, 4.4) for m, c, mk, _ in modes],
               ncol=6, y=0.985, columnspacing=1.8)
    finalize(fig, out / "P18_Fig2_absolute_elapsed_by_mode", scripts, panel_labels=False)


# --------------------------------------------------------------------------
# Fig3  E12 five-arm real DeepSeek comparison
# --------------------------------------------------------------------------
def figure_3(root, out, source, scripts):
    _, _, _, sum12, samples12 = load_data(root)
    order = ["single", "fixed", "python_dag", "langgraph", "dynamic"]
    labels = {"single": "Single", "fixed": "Fixed team", "python_dag": "Python DAG",
              "langgraph": "LangGraph", "dynamic": "Dynamic team"}
    codes = {"single": "B0", "fixed": "B1", "python_dag": "B2", "langgraph": "B3", "dynamic": "Ours"}
    colors = {"single": NEUTRAL, "fixed": "#3775BA", "python_dag": INLINE,
              "langgraph": LG, "dynamic": KWAIT}
    markers = {"single": "o", "fixed": "s", "python_dag": "^", "langgraph": "D", "dynamic": "P"}
    s = sum12.set_index("variant").loc[order].reset_index()
    ci = [wilson(int(k), int(n)) for k, n in zip(s["success"], s["attempts"])]
    s["wilson_low"] = [100 * c[0] for c in ci]
    s["wilson_high"] = [100 * c[1] for c in ci]
    s.to_csv(source / "F3_e12_summary_with_wilson.csv", index=False)
    samples12[["block_id", "scenario", "arm", "success", "duration_ms", "total_tokens",
               "calls", "rpc_count", "role_count", "released"]].to_csv(
        source / "F3_e12_attempts.csv", index=False)

    fig, axes = plt.subplots(1, 3, figsize=(WIDTH_MM * MM, 88 * MM))
    fig.subplots_adjust(left=0.095, right=0.985, bottom=0.20, top=0.83, wspace=0.32)
    ax_a, ax_b, ax_c = axes
    x = np.arange(len(order))

    # panel a: success rate with Wilson 95% CI
    for i, r in s.iterrows():
        c = colors[r["variant"]]
        ax_a.plot([i, i], [0, r["success_rate"] * 100], color=c, lw=1.3, zorder=2)
        lo, hi = r["wilson_low"], r["wilson_high"]
        y = r["success_rate"] * 100
        ax_a.errorbar(i, y, yerr=[[max(0.0, y - lo)], [max(0.0, hi - y)]], fmt=markers[r["variant"]],
                      color=c, ecolor=c, ms=4.4, elinewidth=1.15, capsize=2.2,
                      capthick=1.0, markerfacecolor=c, markeredgecolor="white",
                      markeredgewidth=0.5, zorder=7)
        ax_a.text(i, 107.5, f"{int(r['success'])}/{int(r['attempts'])}",
                  ha="center", va="center", fontsize=6.2, color=INK, zorder=10)
    ax_a.set_xlim(-0.55, len(order) - 0.45)
    ax_a.set_ylim(0, 117)
    ax_a.set_xticks(x)
    ax_a.set_xticklabels([codes[a] for a in order])
    ax_a.set_yticks([0, 20, 40, 60, 80, 100])
    ax_a.set_ylabel("Task success rate (%)")
    ax_a.set_title("Success rate")
    clean_vertical(ax_a)

    # panel b: per-attempt duration dot clouds + median
    for i, arm in enumerate(order):
        vals = samples12[samples12.arm == arm]["duration_ms"].to_numpy()
        c = colors[arm]
        ax_b.scatter(i + spread_offsets(len(vals), 0.10), vals, s=7, color=c,
                     alpha=0.42, edgecolors="none", linewidths=0, zorder=3)
        med = float(np.median(vals))
        ax_b.scatter([i], [med], s=38, marker=markers[arm], color=c,
                     edgecolors="white", linewidths=0.7, zorder=8)
    ax_b.set_xlim(-0.55, len(order) - 0.45)
    ax_b.set_ylim(0, 8200)
    ax_b.set_xticks(x)
    ax_b.set_xticklabels([codes[a] for a in order])
    ax_b.set_yticks([0, 2000, 4000, 6000, 8000])
    ax_b.set_ylabel("End-to-end duration (ms)")
    ax_b.set_title("End-to-end duration")
    clean_vertical(ax_b)

    # panel c: cost per successful task (time vs tokens)
    for i, r in s.iterrows():
        ax_c.scatter(r["c_time_per_success_ms"], r["c_token_per_success"],
                     s=42, marker=markers[r["variant"]], color=colors[r["variant"]],
                     edgecolors="white", linewidths=0.6, zorder=7)
    ax_c.set_xlim(1850, 4650)
    ax_c.set_ylim(154, 200)
    ax_c.set_xticks([2000, 2500, 3000, 3500, 4000, 4500])
    ax_c.set_yticks([160, 170, 180, 190, 200])
    ax_c.set_xlabel("Time per successful task (ms)")
    ax_c.set_ylabel("Tokens per successful task")
    ax_c.set_title("Cost per successful task")
    clean_vertical(ax_c)

    for ax, letter in zip(axes, "abc"):
        add_panel_label(ax, letter)
    top_legend(fig, [(f"{labels[a]} ({codes[a]})", colors[a], markers[a], 4.4) for a in order],
               ncol=5, columnspacing=1.5)
    finalize(fig, out / "P18_Fig3_e12_five_arm_comparison", scripts)


# --------------------------------------------------------------------------
# Fig4  Bridge RTT sensitivity
# --------------------------------------------------------------------------
def figure_4(root, out, source, scripts):
    _, _, rtt, _, _ = load_data(root)
    levels = [0, 1, 5, 10, 20, 50]
    modes = [("host", HOST, "o"), ("pack", PACK, "^"), ("inline", INLINE, "D")]
    sub = rtt[(rtt["mode"].isin([m for m, _, _ in modes])) &
              (rtt["rtt_ms"].isin(levels[1:]))].copy()
    sub.to_csv(source / "F4_rtt_paired_deltas.csv", index=False)

    fig, (ax_a, ax_b) = plt.subplots(1, 2, figsize=(WIDTH_MM * MM, 82 * MM))
    fig.subplots_adjust(left=0.095, right=0.985, bottom=0.19, top=0.825, wspace=0.26)
    xs = np.arange(len(levels))
    for ax, metric, title, ylabel in [
        (ax_a, "guest_ms", "Guest-measured elapsed time", "\u0394 Guest elapsed time (ms)"),
        (ax_b, "wall_ms", "Host wall-clock time", "\u0394 host wall-clock time (ms)"),
    ]:
        ax.axhline(0, color=MUTED, lw=0.8, ls=DASH, zorder=1)
        for mode, color, marker in modes:
            ys = [0.0]
            lows = [0.0]
            highs = [0.0]
            for lev in levels[1:]:
                hit = sub[(sub["mode"] == mode) & (sub["metric"] == metric) &
                          (sub["rtt_ms"] == lev)]
                r = hit.iloc[0]
                ys.append(float(r["paired_delta"]))
                lows.append(float(r["paired_delta"] - r["low"]))
                highs.append(float(r["high"] - r["paired_delta"]))
            ax.errorbar(xs, ys, yerr=[lows, highs], fmt="none", ecolor=color,
                        elinewidth=1.15, capsize=2.0, capthick=1.0, zorder=4)
            ax.plot(xs, ys, color=color, lw=1.2, marker=marker, ms=4.2,
                    markerfacecolor=color, markeredgecolor="white",
                    markeredgewidth=0.5, zorder=7)
        ax.set_xticks(xs)
        ax.set_xticklabels([str(v) for v in levels])
        ax.set_xlim(-0.35, len(levels) - 0.65)
        ax.set_xlabel("Injected Bridge RTT (ms; categorical spacing)")
        ax.set_ylabel(ylabel)
        ax.set_title(title)
        clean_vertical(ax)
    lo_a = min(-12, float((sub[sub.metric == "guest_ms"]["low"]).min()) - 8)
    hi_a = max(20, float((sub[sub.metric == "guest_ms"]["high"]).max()) * 1.10)
    ax_a.set_ylim(lo_a, hi_a)
    ax_a.set_yticks([0, 50, 100, 150, 200, 250][: max(2, int(hi_a // 50) + 1)])
    lo_b = min(-15, float((sub[sub.metric == "wall_ms"]["low"]).min()) - 8)
    hi_b = max(20, float((sub[sub.metric == "wall_ms"]["high"]).max()) * 1.10)
    ax_b.set_ylim(lo_b, hi_b)
    ax_b.set_yticks([0, 100, 200, 300][: max(2, int(hi_b // 100) + 1)])
    add_panel_label(ax_a, "a")
    add_panel_label(ax_b, "b")
    top_legend(fig, [("host", HOST, "o", 4.4), ("pack", PACK, "^", 4.4),
                     ("inline", INLINE, "D", 4.2)], ncol=3, columnspacing=2.2)
    finalize(fig, out / "P18_Fig4_bridge_rtt_sensitivity", scripts)


# --------------------------------------------------------------------------
# Fig5  Historical E1 domain-fair scheduling (P11, 10 paired blocks)
# --------------------------------------------------------------------------
def figure_5(root, out, source, scripts):
    e01_sum = pd.read_csv(root / "E01/summary.csv")
    sweep = e01_sum[e01_sum["metric"].isin(["jain", "b_pct"])].copy()
    sweep["load"] = sweep["scenario"].str.extract(r"E1-(burn|yield)")
    sweep["B"] = sweep["scenario"].str.extract(r"-B(\d+)").astype(int)
    sweep = sweep.sort_values(["metric", "load", "B"])
    sweep[["scenario", "load", "B", "metric", "base_median", "trial_median",
           "paired_delta", "low", "high"]].to_csv(
        source / "F5_e1_b_sweep.csv", index=False)

    b64 = e01_sum[(e01_sum["scenario"].isin(["E1-burn-B64-W1", "E1-yield-B64-W1"])) &
                  (e01_sum["metric"].isin(["a_pct", "b_pct", "ordinary_pct"]))].copy()
    b64["load"] = b64["scenario"].str.extract(r"E1-(burn|yield)")
    b64[["scenario", "load", "metric", "base_median", "trial_median",
         "paired_delta", "low", "high"]].to_csv(
        source / "F5_e1_redistribution_b64.csv", index=False)

    fig, axes = plt.subplots(1, 3, figsize=(WIDTH_MM * MM, 88 * MM))
    fig.subplots_adjust(left=0.072, right=0.985, bottom=0.205, top=0.825, wspace=0.44)
    ax_a, ax_b, ax_c = axes

    bvals = [1, 4, 8, 16, 32, 64]
    xticks_pos = [0, 2, 3, 4, 5, 6]
    xtick_lab = ["1", "4", "8", "16", "32", "64"]
    xmap = {b: p for b, p in zip(bvals, xticks_pos)}
    styles = {
        ("flat", "burn"): dict(color=BASELINE, ls="-", marker="o", mfc="white", mec=BASELINE),
        ("flat", "yield"): dict(color=BASELINE, ls=(0, (3.0, 2.0)), marker="^", mfc="white", mec=BASELINE),
        ("fair", "burn"): dict(color=KWAIT, ls="-", marker="o", mfc=KWAIT, mec="white"),
        ("fair", "yield"): dict(color=KWAIT, ls=(0, (3.0, 2.0)), marker="^", mfc=KWAIT, mec="white"),
    }

    def draw_sweep(ax, metric, ylabel, title, ylim, yticks):
        for (method, load), st in styles.items():
            col = "base_median" if method == "flat" else "trial_median"
            z = sweep[(sweep["metric"] == metric) & (sweep["load"] == load)].sort_values("B")
            xs = [xmap[b] for b in z["B"]]
            ax.plot(xs, z[col].to_numpy(dtype=float),
                    color=st["color"], ls=st["ls"], lw=1.05, marker=st["marker"],
                    ms=3.1, mfc=st["mfc"], mec=st["mec"], mew=0.55,
                    zorder=5 if method == "fair" else 4)
        ax.set_xlim(-0.35, 6.35)
        ax.set_ylim(*ylim)
        ax.set_xticks(xticks_pos)
        ax.set_xticklabels(xtick_lab)
        ax.set_yticks(yticks)
        ax.set_xlabel("Domain-B task group size (B)")
        ax.set_ylabel(ylabel)
        ax.set_title(title)
        clean_vertical(ax)

    draw_sweep(ax_a, "jain", "Jain fairness index", "Jain fairness index",
               (0.22, 1.08), [0.25, 0.50, 0.75, 1.00])
    ax_a.text(0.0, 1.015, "Domain-fair \u2265 0.996", ha="left", va="bottom",
              fontsize=6.2, color=KWAIT)

    draw_sweep(ax_b, "b_pct", "Domain-B CPU share (%)", "Domain-B CPU share",
               (0, 108), [0, 25, 50, 75, 100])
    ax_b.axhline(100.0 / 3.0, color=MUTED, lw=0.8, ls=DASH, zorder=1)
    ax_b.text(3.5, 18.0, "Equal share (33.3%)", ha="center", va="center",
              fontsize=6.0, color=MUTED)

    # panel c: paired redistribution of CPU share at B = 64
    row_order = [("burn", "a_pct", "Burn A"),
                 ("burn", "b_pct", "Burn B"),
                 ("burn", "ordinary_pct", "Burn Ord."),
                 ("yield", "a_pct", "Yield A"),
                 ("yield", "b_pct", "Yield B"),
                 ("yield", "ordinary_pct", "Yield Ord.")]
    ax_c.axvline(0, color=MUTED, lw=0.8, ls=DASH, zorder=1)
    ax_c.axhline(2.5, color="#DDE2E7", lw=0.6, zorder=0)
    for i, (load, metric, label) in enumerate(row_order):
        y = i
        r = b64[(b64["load"] == load) & (b64["metric"] == metric)].iloc[0]
        d = float(r["paired_delta"])
        lo, hi = float(r["low"]), float(r["high"])
        mk = "o" if load == "burn" else "^"
        ax_c.errorbar(d, y, xerr=[[max(0.0, d - lo)], [max(0.0, hi - d)]],
                      fmt=mk, color=KWAIT, ecolor=KWAIT, ms=3.8,
                      elinewidth=1.1, capsize=1.8, capthick=0.9,
                      markerfacecolor=KWAIT, markeredgecolor="white",
                      markeredgewidth=0.4, zorder=7)
    ax_c.set_xlim(-76, 42)
    ax_c.set_ylim(-0.65, 5.65)
    ax_c.set_xticks([-60, -30, 0, 30])
    ax_c.set_yticks(list(range(6)))
    ax_c.set_yticklabels([r[2] for r in row_order])
    ax_c.set_xlabel("Domain-fair \u2212 task (percentage points)")
    ax_c.set_title("B = 64 share shift")
    clean_horizontal(ax_c)

    for ax, letter in zip(axes, "abc"):
        add_panel_label(ax, letter)
    handles = [
        Line2D([], [], color=BASELINE, lw=1.0, ls="-", marker="o", ms=3.4,
               mfc="white", mec=BASELINE, label="Task \u00b7 Burn"),
        Line2D([], [], color=BASELINE, lw=1.0, ls=(0, (3.0, 2.0)), marker="^", ms=3.4,
               mfc="white", mec=BASELINE, label="Task \u00b7 Yield"),
        Line2D([], [], color=KWAIT, lw=1.0, ls="-", marker="o", ms=3.4,
               mfc=KWAIT, mec="white", label="Domain-fair \u00b7 Burn"),
        Line2D([], [], color=KWAIT, lw=1.0, ls=(0, (3.0, 2.0)), marker="^", ms=3.4,
               mfc=KWAIT, mec="white", label="Domain-fair \u00b7 Yield"),
    ]
    fig.legend(handles=handles, loc="upper center", bbox_to_anchor=(0.5, 0.985),
               ncol=4, frameon=False, fontsize=6.6, handlelength=1.8,
               handletextpad=0.4, columnspacing=1.5, borderaxespad=0.0)
    fig.text(0.5, 0.020,
             "Historical P11 batch \u00b7 n = 10 paired blocks per configuration \u00b7 "
             "95% paired-block bootstrap intervals (10,000 resamples)",
             ha="center", va="bottom", fontsize=6.2, color=MUTED)
    finalize(fig, out / "P18_Fig5_historical_E1_domain_scheduling", scripts)


# --------------------------------------------------------------------------
# Fig6  Historical E2 copy-on-write context (P11, 10 paired blocks)
# --------------------------------------------------------------------------
def figure_6(root, out, source, scripts):
    e02_sum = pd.read_csv(root / "E02/summary.csv")
    for col, pat in (("P", r"P(\d+)"), ("B", r"-B(\d+)"), ("d", r"-d(\d+)")):
        e02_sum[col] = e02_sum["scenario"].str.extract(pat).astype(int)
    fr = (e02_sum[e02_sum["metric"] == "frames_written"]
          [["scenario", "P", "B", "d", "base_median", "trial_median"]]
          .rename(columns={"base_median": "full_frames", "trial_median": "cow_frames"}))
    el = (e02_sum[e02_sum["metric"] == "elapsed_ms"]
          [["scenario", "base_median", "trial_median", "paired_delta", "low", "high"]]
          .rename(columns={"base_median": "full_ms", "trial_median": "cow_ms",
                           "paired_delta": "elapsed_delta_ms",
                           "low": "elapsed_low_ms", "high": "elapsed_high_ms"}))
    allc = fr.merge(el, on="scenario")
    allc["modified_fraction"] = allc["d"] / allc["P"]
    allc["cow_to_full_ratio"] = allc["cow_frames"] / allc["full_frames"]
    allc = allc.sort_values(["P", "B", "d"])
    allc.to_csv(source / "F6_e2_copy_volume_summary.csv", index=False)
    allc[(allc["P"] == 8) & (allc["B"] == 4)].to_csv(
        source / "F6_e2_example_P8_B4.csv", index=False)

    fig, axes = plt.subplots(1, 3, figsize=(WIDTH_MM * MM, 88 * MM))
    fig.subplots_adjust(left=0.070, right=0.985, bottom=0.205, top=0.825, wspace=0.43)
    ax_a, ax_b, ax_c = axes

    # panel a: deterministic copy volume for P = 8, B = 4
    ex = allc[(allc["P"] == 8) & (allc["B"] == 4)].sort_values("d")
    xd = ex["d"].to_numpy(dtype=float)
    ax_a.plot(xd, ex["full_frames"], color=BASELINE, ls=(0, (3.2, 2.0)),
              lw=1.05, marker="o", ms=3.3, mfc="white", mec=BASELINE, zorder=4)
    ax_a.plot(xd, ex["cow_frames"], color=KWAIT, ls="-", lw=1.15,
              marker="s", ms=3.3, mfc=KWAIT, mec="white", zorder=5)
    ax_a.text(0.25, 44.0, "Full copy: P(B + 1) = 40", ha="left", va="center",
              fontsize=6.2, color=MUTED)
    ax_a.text(2.0, 8.0, "COW: P + B\u00b7d", ha="left", va="center",
              fontsize=6.2, color=KWAIT)
    ax_a.set_xlim(-0.45, 8.55)
    ax_a.set_ylim(0, 50)
    ax_a.set_xticks([0, 1, 4, 8])
    ax_a.set_yticks([0, 10, 20, 30, 40, 50])
    ax_a.set_xlabel("Pages modified per branch (d)")
    ax_a.set_ylabel("Frames written")
    ax_a.set_title("Copy volume (P = 8, B = 4)")
    clean_vertical(ax_a)

    # panel b: normalized copy volume across all 30 configurations
    bcolors = {1: LG, 4: INLINE, 8: KWAIT}
    for B in (1, 4, 8):
        z = allc[allc["B"] == B].sort_values("modified_fraction")
        ax_b.plot(z["modified_fraction"], z["cow_to_full_ratio"] * 100.0,
                  color=bcolors[B], lw=1.0, alpha=0.9, zorder=3)
        ax_b.scatter(z["modified_fraction"], z["cow_to_full_ratio"] * 100.0,
                     s=10, color=bcolors[B], edgecolors="white", linewidths=0.35,
                     zorder=5)
    ax_b.set_xlim(-0.03, 1.05)
    ax_b.set_ylim(0, 109)
    ax_b.set_xticks([0, 0.25, 0.50, 0.75, 1.00])
    ax_b.set_yticks([0, 20, 40, 60, 80, 100])
    ax_b.set_xlabel("Modified fraction per branch (d / P)")
    ax_b.set_ylabel("COW / full-copy frames (%)")
    ax_b.set_title("Normalized copy volume")
    clean_vertical(ax_b)
    bhandles = [Line2D([], [], color=bcolors[B], lw=1.0, marker="o", ms=3.2,
                       mfc=bcolors[B], mec="white", label=f"B = {B}") for B in (1, 4, 8)]
    ax_b.legend(handles=bhandles, loc="lower right", fontsize=6.0, frameon=False,
                handlelength=1.2, handletextpad=0.35, labelspacing=0.25,
                borderaxespad=0.25)

    # panel c: paired elapsed-time difference for all 30 configurations
    frac_order = sorted(allc["modified_fraction"].unique())
    ypos = {f: (len(frac_order) - 1 - i) for i, f in enumerate(frac_order)}
    ax_c.axvline(0, color=MUTED, lw=0.8, ls=DASH, zorder=1)
    for f in frac_order:
        z = allc[allc["modified_fraction"] == f].sort_values(["B", "P"])
        offs = spread_offsets(len(z), 0.23)
        for (_, r), off in zip(z.iterrows(), offs):
            d = float(r["elapsed_delta_ms"])
            lo, hi = float(r["elapsed_low_ms"]), float(r["elapsed_high_ms"])
            c = bcolors[int(r["B"])]
            y = ypos[f] + off
            ax_c.errorbar(d, y, xerr=[[max(0.0, d - lo)], [max(0.0, hi - d)]],
                          fmt="o", color=c, ecolor=c, ms=3.0, elinewidth=0.9,
                          capsize=1.4, capthick=0.7, markerfacecolor=c,
                          markeredgecolor="white", markeredgewidth=0.3,
                          alpha=0.88, zorder=5)
    frac_labels = {0.0: "0", 0.0625: "1/16", 0.125: "1/8", 0.5: "1/2", 1.0: "1"}
    ax_c.set_xlim(-27, 40)
    ax_c.set_ylim(-0.68, len(frac_order) - 0.32)
    ax_c.set_xticks([-20, 0, 20, 40])
    ax_c.set_yticks([ypos[f] for f in frac_order])
    ax_c.set_yticklabels([frac_labels.get(float(f), f"{f:.3g}") for f in frac_order])
    ax_c.set_xlabel("COW \u2212 full copy (ms)")
    ax_c.set_ylabel("Modified fraction (d / P)")
    ax_c.set_title("Elapsed-time difference")
    clean_horizontal(ax_c)

    for ax, letter in zip(axes, "abc"):
        add_panel_label(ax, letter)
    phandles = [
        Line2D([], [], color=BASELINE, lw=1.0, ls=(0, (3.2, 2.0)), marker="o",
               ms=3.4, mfc="white", mec=BASELINE, label="Full copy"),
        Line2D([], [], color=KWAIT, lw=1.1, ls="-", marker="s", ms=3.4,
               mfc=KWAIT, mec="white", label="Copy-on-write"),
    ]
    fig.legend(handles=phandles, loc="upper center", bbox_to_anchor=(0.5, 0.985),
               ncol=2, frameon=False, fontsize=6.8, handlelength=1.9,
               handletextpad=0.4, columnspacing=2.4, borderaxespad=0.0)
    fig.text(0.5, 0.020,
             "Historical P11 batch (30 configurations) \u00b7 n = 10 paired blocks per configuration \u00b7 "
             "colour = branch count B \u00b7 95% paired-block bootstrap intervals",
             ha="center", va="bottom", fontsize=6.2, color=MUTED)
    finalize(fig, out / "P18_Fig6_historical_E2_copy_on_write", scripts)


# --------------------------------------------------------------------------
# Fig7  Historical E3 message waiting (P15, 30 paired blocks)
# --------------------------------------------------------------------------
def figure_7(root, out, source, scripts):
    s = pd.read_csv(root / "E03/samples.csv")
    summ = pd.read_csv(root / "E03/summary.csv")

    delay = s[s["study"] == "delay_chain"].set_index(["block_id", "metric"])[
        ["base_value", "trial_value"]].unstack("metric").sort_index()
    delay_out = pd.DataFrame({
        "block_id": delay.index.astype(int),
        "misses_poll_with_yield": delay[("base_value", "misses")].to_numpy(),
        "misses_blocking_wait": delay[("trial_value", "misses")].to_numpy(),
        "delivery_us_poll_with_yield": delay[("base_value", "delivery_us")].to_numpy(),
        "delivery_us_blocking_wait": delay[("trial_value", "delivery_us")].to_numpy(),
    })
    delay_out["delta_delivery_us"] = (delay_out["delivery_us_blocking_wait"] -
                                      delay_out["delivery_us_poll_with_yield"])
    delay_out.to_csv(source / "F7_e3_delay_paired.csv", index=False)

    wg = s[s["study"] == "whole_graph"]
    main = {}
    mrows = []
    for case in ("chain", "strict"):
        z = wg[wg["scenario"] == case].set_index("block_id").sort_index()
        w = z[["base_value", "trial_value"]].rename(columns={"base_value": "base",
                                                              "trial_value": "trial"})
        row = summ[(summ["study"] == "whole_graph") & (summ["scenario"] == case) &
                   (summ["metric"] == "ms")].iloc[0]
        main[case] = (w, row)
        for block in w.index:
            mrows.append({
                "block_id": int(block), "scenario": case,
                "poll_ms": float(w.loc[block, "base"]),
                "blocking_ms": float(w.loc[block, "trial"]),
                "delta_ms": float(w.loc[block, "trial"] - w.loc[block, "base"]),
            })
    pd.DataFrame(mrows).to_csv(source / "F7_e3_wholegraph_paired.csv", index=False)

    fig, axes = plt.subplots(1, 3, figsize=(WIDTH_MM * MM, 84 * MM))
    fig.subplots_adjust(left=0.085, right=0.985, bottom=0.215, top=0.825, wspace=0.32)
    ax_a, ax_b, ax_c = axes

    def slope_panel(ax, metric_col, title, ylabel, ylim, yticks, fmt):
        b = delay_out[f"{metric_col}_poll_with_yield"].to_numpy(dtype=float)
        t = delay_out[f"{metric_col}_blocking_wait"].to_numpy(dtype=float)
        for bi, ti in zip(b, t):
            ax.plot([0, 1], [bi, ti], color=BASELINE, lw=0.5, alpha=0.24, zorder=1)
        ax.scatter(0 + spread_offsets(len(b), 0.055), b, s=9, color=BASELINE,
                   alpha=0.70, edgecolors="none", zorder=3)
        ax.scatter(1 + spread_offsets(len(t), 0.055), t, s=9, color=OURS_DOT,
                   alpha=0.78, edgecolors="none", zorder=3)
        mb, mt = float(np.median(b)), float(np.median(t))
        ax.scatter([0], [mb], s=40, marker="o", color=BASELINE,
                   edgecolors="white", linewidths=0.6, zorder=8)
        ax.scatter([1], [mt], s=40, marker="s", color=OURS, edgecolors="white",
                   linewidths=0.6, zorder=8)
        ax.text(-0.14, mb, fmt.format(mb), ha="right", va="center", color=MUTED,
                fontsize=6.4)
        lo, hi = ylim
        y_t = mt if (mt - lo) >= 0.10 * (hi - lo) else lo + 0.11 * (hi - lo)
        ax.text(1.14, y_t, fmt.format(mt), ha="left", va="center", color=OURS,
                fontsize=6.4)
        ax.set_xlim(-0.62, 1.62)
        ax.set_ylim(*ylim)
        ax.set_xticks([0, 1])
        ax.set_xticklabels(["Poll with yield", "Blocking wait"])
        ax.set_yticks(yticks)
        ax.set_ylabel(ylabel)
        ax.set_title(title)
        clean_vertical(ax)

    slope_panel(ax_a, "misses", "Empty polls", "Empty polls per graph",
                (-30, 700), [0, 100, 200, 300, 400, 500, 600], "{:.1f}")
    slope_panel(ax_b, "delivery_us", "Delivery latency", "Message delivery latency (\u00b5s)",
                (220, 1130), [300, 500, 700, 900, 1100], "{:.1f}")

    ax_c.axvline(0, color=MUTED, lw=0.8, ls=DASH, zorder=1)
    ypos = {"chain": 1.0, "strict": 0.0}
    for case, label in (("chain", "Chain"), ("strict", "Strict join")):
        w, row = main[case]
        d = (w["trial"] - w["base"]).to_numpy(dtype=float)
        y = ypos[case]
        ax_c.scatter(d, y + spread_offsets(len(d), 0.15), s=8, color=OURS_DOT,
                     alpha=0.48, edgecolors="none", zorder=3)
        med = float(row["paired_delta"])
        low, high = float(row["low"]), float(row["high"])
        ax_c.errorbar(med, y, xerr=[[max(0.0, med - low)], [max(0.0, high - med)]],
                      fmt="s", color=OURS, ecolor=OURS, ms=4.2, elinewidth=1.25,
                      capsize=2.0, capthick=1.0, markerfacecolor=OURS,
                      markeredgecolor="white", markeredgewidth=0.5, zorder=7)
        ax_c.text(15.1, y, fmt_delta(med, 2), ha="right", va="center",
                  color=OURS, fontsize=6.4)
    ax_c.set_xlim(-10.2, 15.6)
    ax_c.set_ylim(-0.58, 1.58)
    ax_c.set_xticks([-8, -4, 0, 4, 8, 12])
    ax_c.set_yticks([1.0, 0.0])
    ax_c.set_yticklabels(["Chain", "Strict join"])
    ax_c.set_xlabel("Blocking \u2212 poll-with-yield (ms)")
    ax_c.set_title("Whole-graph difference")
    clean_horizontal(ax_c)

    for ax, letter in zip(axes, "abc"):
        add_panel_label(ax, letter)
    top_legend(fig, [("Poll with yield", BASELINE, "o", 4.4),
                     ("Blocking wait", OURS, "s", 4.4)], ncol=2, columnspacing=2.4)
    fig.text(0.5, 0.020,
             "Historical P15 batch \u00b7 n = 30 paired blocks (poll-with-yield vs blocking wait) \u00b7 "
             "95% paired-block bootstrap intervals",
             ha="center", va="bottom", fontsize=6.2, color=MUTED)
    finalize(fig, out / "P18_Fig7_historical_E3_message_waiting", scripts)


# --------------------------------------------------------------------------
# Fig8  Historical E11 continuous run and admission governance (P15)
# --------------------------------------------------------------------------
def figure_8(root, out, source, scripts):
    e11 = pd.read_csv(root / "E11/samples.csv")
    stress = pd.read_csv(root / "E11/stress_samples.csv")
    with open(root / "E11/raw/e11.jsonl", "r", encoding="utf-8") as fh:
        raw = [json.loads(line) for line in fh if line.strip()]

    boot_order = (e11.groupby("boot")["block_id"].min().sort_values().index.tolist())
    boot_no = {b: i + 1 for i, b in enumerate(boot_order)}
    e11 = e11.sort_values(["block_id", "index"]).copy()
    e11["boot_order"] = e11["boot"].map(boot_no)
    e11["seq"] = np.arange(1, len(e11) + 1)
    e11[["seq", "boot_order", "boot", "block_id", "index", "case", "ms", "ok",
         "roles", "team"]].to_csv(source / "F8_e11_continuous_teams.csv", index=False)
    stress.to_csv(source / "F8_e11_stress.csv", index=False)

    res = pd.DataFrame([{
        "case": r["case"],
        "roles": len(r.get("roles", [])),
        "instances": len(r.get("instances", [])),
        "released": int(r.get("released", 0)),
        "ok": bool(r.get("ok", False)),
    } for r in raw])
    res_sum = (res.groupby("case", as_index=False)
               .agg(teams=("ok", "size"), ok=("ok", "sum"), roles=("roles", "first"),
                    launched=("instances", "sum"), released=("released", "sum")))
    order = ["find", "count", "verify"]
    res_sum["order"] = res_sum["case"].map({c: i for i, c in enumerate(order)})
    res_sum = res_sum.sort_values("order").drop(columns="order")
    res_sum.to_csv(source / "F8_e11_resources.csv", index=False)

    fig, (ax_a, ax_b) = plt.subplots(1, 2, figsize=(WIDTH_MM * MM, 84 * MM))
    fig.subplots_adjust(left=0.078, right=0.985, bottom=0.205, top=0.82, wspace=0.27)

    case_colors = {"find": INLINE, "count": KWAIT, "verify": LG}
    case_markers = {"find": "o", "count": "s", "verify": "D"}
    # panel a: 108 sequential teams across 3 boot sessions
    for i, boot in enumerate(boot_order):
        x0, x1 = i * 36 + 1, (i + 1) * 36
        if i % 2 == 0:
            ax_a.axvspan(x0 - 0.5, x1 + 0.5, color="#F2F4F6", zorder=0)
        z = e11[e11["boot"] == boot]
        med = float(z["ms"].median())
        ax_a.text((x0 + x1) / 2.0, 1945.0, f"Boot {i + 1}\nmedian {med:.1f} ms",
                  ha="center", va="top", fontsize=6.0, color=MUTED, linespacing=1.05,
                  zorder=10)
    for case in order:
        z = e11[e11["case"] == case]
        ax_a.scatter(z["seq"], z["ms"], s=9, marker=case_markers[case],
                     color=case_colors[case], alpha=0.82, edgecolors="white",
                     linewidths=0.28, zorder=5)
    ax_a.set_xlim(0.5, 108.5)
    ax_a.set_ylim(400, 2020)
    ax_a.set_xticks([1, 18, 36, 54, 72, 90, 108])
    ax_a.set_yticks([400, 800, 1200, 1600])
    ax_a.set_xlabel("Sequential team request (3 boots \u00d7 36 requests)")
    ax_a.set_ylabel("Elapsed time (ms)")
    ax_a.set_title("Continuous run across 108 teams")
    clean_vertical(ax_a)

    # panel b: admission-stress rejection latency
    sizes = [2, 4, 8]
    pos = {s: i for i, s in enumerate(sizes)}
    for s in sizes:
        vals = stress[stress["size"] == s]["ms"].to_numpy(dtype=float)
        x = pos[s] + spread_offsets(len(vals), 0.17)
        ax_b.scatter(x, vals, s=7, color=PACK, alpha=0.62, edgecolors="white",
                     linewidths=0.25, zorder=3)
        med = float(np.median(vals))
        ax_b.plot([pos[s] - 0.25, pos[s] + 0.25], [med, med], color=INK, lw=1.35,
                  solid_capstyle="butt", zorder=7)
        ax_b.text(pos[s] + 0.27, med, f"{med:.1f}", ha="left", va="center",
                  fontsize=6.2, color=INK)
    ax_b.text(-0.38, 134.0, "55/55 rejected (TEAM_BUSY)\noverall median 48.4 ms",
              ha="left", va="top", fontsize=6.1, color=INK, linespacing=1.15)
    ax_b.set_xlim(-0.45, 2.58)
    ax_b.set_ylim(0, 140)
    ax_b.set_xticks([0, 1, 2])
    ax_b.set_xticklabels([str(s) for s in sizes])
    ax_b.set_yticks([0, 30, 60, 90, 120])
    ax_b.set_xlabel("Concurrent requests in burst")
    ax_b.set_ylabel("Rejection latency (ms)")
    ax_b.set_title("Admission control under burst pressure")
    clean_vertical(ax_b)

    add_panel_label(ax_a, "a")
    add_panel_label(ax_b, "b")
    top_legend(fig, [("Find", INLINE, "o", 4.4), ("Count", KWAIT, "s", 4.4),
                     ("Verify", LG, "D", 4.2)], ncol=3, columnspacing=2.2)
    fig.text(0.5, 0.020,
             "Historical P15 batch \u00b7 108/108 teams completed \u00b7 288/288 instances released \u00b7 "
             "3 boot sessions \u00d7 36 requests \u00b7 55 admission requests",
             ha="center", va="bottom", fontsize=6.2, color=MUTED)
    finalize(fig, out / "P18_Fig8_E11_continuous_run_trend", scripts)


# --------------------------------------------------------------------------
# Shared two-scenario policy figure for historical E5 / E8 (P15, 6 pairs)
# --------------------------------------------------------------------------
def _paired_policy_figure(root, out, source, scripts, *, exp_id, raw_rel, summary_rel,
                          out_stem, fixed_label, auto_label, footer, source_csv):
    raw = pd.read_csv(root / raw_rel)
    summ = pd.read_csv(root / summary_rel)

    def pcol(col):
        z = raw.pivot(index=["block", "case"], columns="policy", values=col)
        return z[["fixed", "auto"]].rename(
            columns={"fixed": f"{col}_fixed", "auto": f"{col}_auto"})

    tbl = pd.concat([
        pcol("elapsed_ms"), pcol("launches"), pcol("released"),
        pcol("decision"), pcol("report_sha256"),
    ], axis=1).reset_index()
    tbl["hash_match"] = tbl["report_sha256_fixed"] == tbl["report_sha256_auto"]
    tbl["delta_elapsed_ms"] = tbl["elapsed_ms_auto"] - tbl["elapsed_ms_fixed"]
    keep = ["block", "case", "elapsed_ms_fixed", "elapsed_ms_auto", "delta_elapsed_ms",
            "launches_fixed", "launches_auto", "released_fixed", "released_auto",
            "decision_fixed", "decision_auto", "hash_match"]
    tbl[keep].to_csv(source / source_csv, index=False)
    assert len(tbl) == 12 and bool(tbl["hash_match"].all())

    fig, axes = plt.subplots(1, 3, figsize=(WIDTH_MM * MM, 84 * MM))
    fig.subplots_adjust(left=0.082, right=0.985, bottom=0.205, top=0.815, wspace=0.37)
    ax_a, ax_b, ax_c = axes
    vmin = float(min(tbl["elapsed_ms_fixed"].min(), tbl["elapsed_ms_auto"].min()))
    vmax = float(max(tbl["elapsed_ms_fixed"].max(), tbl["elapsed_ms_auto"].max()))
    span = vmax - vmin
    y_lo, y_hi = vmin - 0.10 * span, vmax + 0.08 * span

    def elapsed_panel(ax, case, title, show_ylabel):
        z = tbl[tbl["case"] == case].sort_values("block")
        for _, r in z.iterrows():
            ax.plot([0, 1], [r["elapsed_ms_fixed"], r["elapsed_ms_auto"]],
                    color=BASELINE, lw=0.55, alpha=0.38, zorder=1)
        fvals = z["elapsed_ms_fixed"].to_numpy(dtype=float)
        avals = z["elapsed_ms_auto"].to_numpy(dtype=float)
        ax.scatter(0 + spread_offsets(len(fvals), 0.055), fvals, s=14,
                   facecolors="white", edgecolors=BASELINE, linewidths=0.7, zorder=4)
        ax.scatter(1 + spread_offsets(len(avals), 0.055), avals, s=14, color=B2,
                   edgecolors="white", linewidths=0.4, alpha=0.88, zorder=4)
        mf, ma = float(np.median(fvals)), float(np.median(avals))
        ax.scatter([0], [mf], s=42, marker="o", facecolors="white",
                   edgecolors=BASELINE, linewidths=1.0, zorder=8)
        ax.scatter([1], [ma], s=42, marker="s", color=B2, edgecolors="white",
                   linewidths=0.6, zorder=8)
        ax.text(-0.12, mf, f"{mf:.1f}", ha="right", va="center", fontsize=6.2, color=MUTED)
        ax.text(1.12, ma, f"{ma:.1f}", ha="left", va="center", fontsize=6.2, color=KWAIT)
        row = summ[(summ["scenario"] == case) & (summ["metric"] == "elapsed_ms")].iloc[0]
        msg = f"{fmt_delta(float(row['paired_delta']), 1)} ms [{row['low']:.0f}, {row['high']:.0f}]"
        ax.text(0.5, y_lo + 0.018 * (y_hi - y_lo), msg, ha="center", va="bottom",
                fontsize=5.8, color=INK)
        ax.set_xlim(-0.58, 1.58)
        ax.set_ylim(y_lo, y_hi)
        ax.set_xticks([0, 1])
        ax.set_xticklabels(["Fixed", "Auto"])
        ax.yaxis.set_major_locator(MaxNLocator(nbins=5, steps=[1, 2, 2.5, 5, 10]))
        if show_ylabel:
            ax.set_ylabel("Elapsed time (ms)")
        ax.set_title(title)
        clean_vertical(ax)

    elapsed_panel(ax_a, "healthy", "Healthy input", True)
    elapsed_panel(ax_b, "mixed", "Mixed input", False)

    xsc = [0.0, 1.25]
    for i, case in enumerate(["healthy", "mixed"]):
        z = tbl[tbl["case"] == case]
        fmed = float(z["launches_fixed"].median())
        amed = float(z["launches_auto"].median())
        ax_c.bar(xsc[i] - 0.16, fmed, width=0.32, facecolor="white",
                 edgecolor=BASELINE, linewidth=0.9, zorder=2)
        ax_c.bar(xsc[i] + 0.16, amed, width=0.32, color=B2, edgecolor="none", zorder=2)
        ax_c.text(xsc[i] - 0.16, fmed + 0.15, f"{fmed:.0f}", ha="center", va="bottom",
                  fontsize=6.1, color=MUTED)
        ax_c.text(xsc[i] + 0.16, amed + 0.15, f"{amed:.0f}", ha="center", va="bottom",
                  fontsize=6.1, color=KWAIT)
        dec = str(z["decision_auto"].iloc[0])
        note = "verify skipped (6/6)" if dec == "skipped" else "verify kept (6/6)"
        ax_c.text(xsc[i] + 0.16, 6.90, note, ha="center", va="bottom",
                  fontsize=5.7, color=INK)
    ax_c.set_xlim(-0.55, 1.82)
    ax_c.set_ylim(0, 8.9)
    ax_c.set_xticks(xsc)
    ax_c.set_xticklabels(["Healthy", "Mixed"])
    ax_c.set_yticks([0, 1, 2, 3, 4, 5, 6])
    ax_c.set_ylabel("Verification launches per run")
    ax_c.set_title("Verification launches")
    clean_vertical(ax_c)

    for ax, letter in zip(axes, "abc"):
        add_panel_label(ax, letter)
    handles = [
        Line2D([], [], marker="o", linestyle="none", ms=4.4, mfc="white",
               mec=BASELINE, mew=0.8, label=fixed_label),
        Line2D([], [], marker="s", linestyle="none", ms=4.4, mfc=B2,
               mec="white", mew=0.4, label=auto_label),
    ]
    fig.legend(handles=handles, loc="upper center", bbox_to_anchor=(0.5, 0.985),
               ncol=2, frameon=False, fontsize=6.8, handletextpad=0.4,
               columnspacing=2.4, borderaxespad=0.0)
    fig.text(0.5, 0.020, footer, ha="center", va="bottom", fontsize=6.2, color=MUTED)
    finalize(fig, out / out_stem, scripts)


# --------------------------------------------------------------------------
# Fig9  Historical E5 dynamic heterogeneous agent assembly (P15, 6 pairs)
# --------------------------------------------------------------------------
def figure_9(root, out, source, scripts):
    _paired_policy_figure(
        root, out, source, scripts,
        exp_id="E05", raw_rel="E05/raw/p1417.csv", summary_rel="E05/summary.csv",
        out_stem="P18_Fig9_historical_E5_dynamic_assembly",
        fixed_label="Fixed full team", auto_label="Auto assembly",
        footer=("Historical P15 batch (P14-17) \u00b7 n = 6 paired blocks per input \u00b7 "
                "timing excludes image/input setup \u00b7 B1 static rules NOT RUN \u00b7 PARTIAL"),
        source_csv="F9_e5_paired_blocks.csv",
    )


# --------------------------------------------------------------------------
# Fig10 Historical E7 natural-language team formation (P15 / P18 archive)
# --------------------------------------------------------------------------
def figure_10(root, out, source, scripts):
    s = pd.read_csv(root / "E07/samples.csv")
    summ = pd.read_csv(root / "E07/summary.csv")
    s["error"] = s["error"].fillna("")
    rounds = (s.groupby(["batch", "case"], as_index=False)
              .agg(attempts=("ok", "size"), success=("ok", "sum")))
    rounds["success_rate"] = rounds["success"] / rounds["attempts"]
    rounds.to_csv(source / "F10_e7_rounds_by_goal.csv", index=False)
    summ.to_csv(source / "F10_e7_round_summary.csv", index=False)

    plan_rows, pair_rows = [], []
    for name, label in (("alerts", "Alerts"), ("checklist", "Checklist")):
        path = root / f"E07/raw/rcore-plan/{name}.jsonl"
        with open(path, "r", encoding="utf-8") as fh:
            rows = [json.loads(line) for line in fh if line.strip()]
        d = pd.DataFrame(rows)
        for arm, g in d.groupby("arm"):
            plan_rows.append({
                "business": label, "arm": arm, "n": len(g),
                "success": int(g["ok"].sum()),
                "median_ms": float(g["ms"].median()),
                "mean_tokens": float(g["tokens"].mean()),
                "median_plan_ms": float(g["plan_ms"].median()),
                "mean_plan_calls": float(g["plan_calls"].mean()),
            })
        ms = d.pivot(index=["case", "block"], columns="arm", values="ms")
        tok = d.pivot(index=["case", "block"], columns="arm", values="tokens")
        dig = d.pivot(index=["case", "block"], columns="arm", values="digest")
        for idx in ms.index:
            pair_rows.append({
                "business": label, "case": idx[0], "block": int(idx[1]),
                "model_ms": float(ms.loc[idx, "original"]),
                "local_ms": float(ms.loc[idx, "local"]),
                "delta_model_minus_local_ms": float(ms.loc[idx, "original"] - ms.loc[idx, "local"]),
                "model_tokens": float(tok.loc[idx, "original"]),
                "local_tokens": float(tok.loc[idx, "local"]),
                "digest_match": bool(dig.loc[idx, "original"] == dig.loc[idx, "local"]),
            })
    plan_summary = pd.DataFrame(plan_rows)
    pairs = pd.DataFrame(pair_rows)
    plan_summary.to_csv(source / "F10_e7_rcore_plan_summary.csv", index=False)
    pairs.to_csv(source / "F10_e7_rcore_plan_pairs.csv", index=False)

    with open(root / "E07/raw/rcore-plan/search.jsonl", "r", encoding="utf-8") as fh:
        search = [json.loads(line) for line in fh if line.strip()]
    pd.DataFrame(search)[["case", "block", "ok", "ms", "tokens", "calls",
                          "unchanged", "released", "files"]].to_csv(
        source / "F10_e7_readonly_search.csv", index=False)

    fig, axes = plt.subplots(1, 3, figsize=(WIDTH_MM * MM, 88 * MM))
    fig.subplots_adjust(left=0.075, right=0.985, bottom=0.225, top=0.825, wspace=0.43)
    ax_a, ax_b, ax_c = axes

    goals = ["find", "save", "count", "check", "mission", "triage"]
    goal_labels = ["Find", "Save", "Count", "Check", "Mission", "Triage"]
    colors = {"round1_direct": NEUTRAL, "round2_pooled": KWAIT}
    labels = {"round1_direct": "Round 1 (direct)", "round2_pooled": "Round 2 (pooled)"}
    yg = np.arange(len(goals))[::-1]
    bw = 0.36
    for j, batch in enumerate(["round1_direct", "round2_pooled"]):
        vals = []
        for goal in goals:
            row = rounds[(rounds["batch"] == batch) & (rounds["case"] == goal)]
            vals.append(int(row["success"].iloc[0]) if len(row) else 0)
        ys = yg + (-bw / 2 if j == 0 else bw / 2)
        ax_a.barh(ys, vals, height=bw, color=colors[batch], edgecolor="none", zorder=2)
        for yv, v in zip(ys, vals):
            ax_a.text(v + 0.18, yv, str(v), ha="left", va="center",
                      fontsize=5.7, color=INK)
    ax_a.set_xlim(0, 12.2)
    ax_a.set_ylim(-0.62, len(goals) - 0.38)
    ax_a.set_yticks(yg)
    ax_a.set_yticklabels(goal_labels)
    ax_a.set_xticks([0, 2, 4, 6, 8, 10])
    ax_a.set_xlabel("Successful attempts (of 10)")
    ax_a.set_title("Success by goal")
    clean_horizontal(ax_a)

    success = s[s["ok"]].copy()
    for j, batch in enumerate(["round1_direct", "round2_pooled"]):
        vals = success[success["batch"] == batch]["ms"].to_numpy(dtype=float)
        ax_b.scatter(j + spread_offsets(len(vals), 0.075), vals, s=8,
                     color=colors[batch], alpha=0.55, edgecolors="none", zorder=3)
        med = float(np.median(vals))
        ax_b.plot([j - 0.20, j + 0.20], [med, med], color=colors[batch], lw=1.3, zorder=7)
        ax_b.scatter([j], [med], s=34, marker="s" if j else "o",
                     color=colors[batch], edgecolors="white", linewidths=0.5, zorder=8)
        ax_b.text(j, 43200, f"median {med:,.0f} ms", ha="center", va="top",
                  fontsize=6.0, color=KWAIT if j else MUTED)
    ax_b.set_xlim(-0.56, 1.56)
    ax_b.set_ylim(0, 45500)
    ax_b.set_xticks([0, 1])
    ax_b.set_xticklabels(["Round 1\n(direct)", "Round 2\n(pooled)"])
    ax_b.set_yticks([0, 10000, 20000, 30000, 40000])
    ax_b.set_ylabel("Elapsed time (ms)")
    ax_b.set_title("Successful-attempt latency")
    clean_vertical(ax_b)

    ax_c.axvline(0, color=MUTED, lw=0.8, ls=DASH, zorder=1)
    for y, label in ((1.0, "Alerts"), (0.0, "Checklist")):
        z = pairs[pairs["business"] == label]
        d = z["delta_model_minus_local_ms"].to_numpy(dtype=float)
        ax_c.scatter(d, y + spread_offsets(len(d), 0.14), s=9, color=OURS_DOT,
                     alpha=0.55, edgecolors="none", zorder=3)
        med = float(np.median(d))
        ax_c.scatter([med], [y], s=36, marker="s", color=KWAIT,
                     edgecolors="white", linewidths=0.5, zorder=8)
        ax_c.text(4300, y + 0.28, f"median {fmt_delta(med, 1)} ms", ha="right",
                  va="bottom", fontsize=6.0, color=KWAIT)
    ax_c.set_xlim(-1500, 4500)
    ax_c.set_ylim(-0.58, 1.66)
    ax_c.set_xticks([-1000, 0, 1000, 2000, 3000])
    ax_c.set_yticks([1.0, 0.0])
    ax_c.set_yticklabels(["Alerts\n709\u2192173 tok", "Checklist\n910\u2192168 tok"], fontsize=6.0)
    ax_c.set_xlabel("Model planning \u2212 local planning (ms)")
    ax_c.set_title("rcore-plan paired ablation")
    clean_horizontal(ax_c)

    for ax, letter in zip(axes, "abc"):
        add_panel_label(ax, letter)
    handles = [
        Line2D([], [], color=NEUTRAL, marker="o", ms=4.2, lw=0, mfc=NEUTRAL,
               mec="white", label=labels["round1_direct"]),
        Line2D([], [], color=KWAIT, marker="s", ms=4.2, lw=0, mfc=KWAIT,
               mec="white", label=labels["round2_pooled"]),
    ]
    fig.legend(handles=handles, loc="upper center", bbox_to_anchor=(0.5, 0.985),
               ncol=2, frameon=False, fontsize=6.8, handletextpad=0.4,
               columnspacing=2.2, borderaxespad=0.0)
    fig.text(0.5, 0.020,
             "Historical E7/P15 \u00b7 rounds: 38/60 (21 timeouts) vs 59/60 (0) \u00b7 "
             "rcore-plan: alerts n = 30, checklist n = 15 pairs; read-only search 15/15 \u00b7 PARTIAL",
             ha="center", va="bottom", fontsize=6.2, color=MUTED)
    finalize(fig, out / "P18_Fig10_historical_E7_natural_language_team", scripts)


# --------------------------------------------------------------------------
# Fig11 Historical E8 autonomous negotiation / delegation (P15, 6 pairs)
# --------------------------------------------------------------------------
def figure_11(root, out, source, scripts):
    _paired_policy_figure(
        root, out, source, scripts,
        exp_id="E08", raw_rel="E08/raw/e8.csv", summary_rel="E08/summary.csv",
        out_stem="P18_Fig11_historical_E8_negotiation_delegation",
        fixed_label="Fixed flow", auto_label="Runtime delegation",
        footer=("Historical P15 batch (P14-17) \u00b7 n = 6 paired blocks per input \u00b7 "
                "timing excludes image/input setup \u00b7 B1 host-central delegation NOT RUN \u00b7 PARTIAL"),
        source_csv="F11_e8_paired_blocks.csv",
    )


# --------------------------------------------------------------------------
# Fig12 Historical E9 fault recovery and containment (P15 / P14-17)
# --------------------------------------------------------------------------
def figure_12(root, out, source, scripts):
    samples = pd.read_csv(root / "E09/samples.csv")
    summ = pd.read_csv(root / "E09/summary.csv")
    faults = pd.DataFrame([json.loads(line) for line in
                           open(root / "E09/raw/faults.jsonl", "r", encoding="utf-8")
                           if line.strip()])
    samples.to_csv(source / "F12_e9_recovery_pairs.csv", index=False)
    faults[["case", "block", "rep", "boot", "ok", "errno", "reason",
            "members", "released", "ms"]].to_csv(source / "F12_e9_faults.csv", index=False)
    order = ["-disagree", "-fault", "-minimal", "-readonly", "budget"]
    fsum = (faults.groupby("case", as_index=False)
            .agg(attempts=("ok", "size"), ok=("ok", "sum"),
                 released=("released", "sum"), members=("members", "sum"),
                 median_ms=("ms", "median")))
    fsum["order"] = fsum["case"].map({c: i for i, c in enumerate(order)})
    fsum = fsum.sort_values("order").drop(columns="order")
    fsum.to_csv(source / "F12_e9_faults_summary.csv", index=False)

    fig, axes = plt.subplots(1, 3, figsize=(WIDTH_MM * MM, 84 * MM))
    fig.subplots_adjust(left=0.080, right=0.985, bottom=0.225, top=0.815, wspace=0.39)
    ax_a, ax_b, ax_c = axes

    # panel a: paired recovery total time
    for _, r in samples.sort_values("block_id").iterrows():
        ax_a.plot([0, 1], [r["base_value"], r["trial_value"]],
                  color=BASELINE, lw=0.6, alpha=0.38, zorder=1)
    for x, col, color, open_ in ((0, "base_value", BASELINE, True),
                                 (1, "trial_value", B2, False)):
        vals = samples[col].to_numpy(dtype=float)
        if open_:
            ax_a.scatter(x + spread_offsets(len(vals), 0.055), vals, s=15,
                         facecolors="white", edgecolors=BASELINE, linewidths=0.75, zorder=4)
        else:
            ax_a.scatter(x + spread_offsets(len(vals), 0.055), vals, s=15, color=B2,
                         edgecolors="white", linewidths=0.4, alpha=0.9, zorder=4)
        med = float(np.median(vals))
        if open_:
            ax_a.scatter([x], [med], s=42, marker="o", facecolors="white",
                         edgecolors=BASELINE, linewidths=1.0, zorder=8)
        else:
            ax_a.scatter([x], [med], s=42, marker="s", color=B2,
                         edgecolors="white", linewidths=0.6, zorder=8)
        ax_a.text(x - 0.12 if x == 0 else x + 0.12, med, f"{med:.1f}",
                  ha="right" if x == 0 else "left", va="center",
                  fontsize=6.1, color=MUTED if x == 0 else KWAIT)
    row = summ.iloc[0]
    ax_a.text(0.5, 4860, f"{fmt_delta(float(row['paired_delta']), 1)} ms "
                          f"[{row['low']:.0f}, {row['high']:.0f}]",
              ha="center", va="bottom", fontsize=5.8, color=INK)
    ax_a.set_xlim(-0.58, 1.58)
    ax_a.set_ylim(4800, 11800)
    ax_a.set_xticks([0, 1])
    ax_a.set_xticklabels(["Restart", "Local fallback"])
    ax_a.set_yticks([5000, 7000, 9000, 11000])
    ax_a.set_ylabel("Total recovery time (ms)")
    ax_a.set_title("Recovery time (6 pairs)")
    clean_vertical(ax_a)

    # panel b: fault-condition response times (20 attempts per class)
    for i, case in enumerate(order):
        vals = faults[faults["case"] == case]["ms"].to_numpy(dtype=float)
        ax_b.scatter(vals, i + spread_offsets(len(vals), 0.15), s=7, color=B2,
                     alpha=0.55, edgecolors="none", zorder=3)
        med = float(np.median(vals))
        ax_b.plot([med, med], [i - 0.24, i + 0.24], color=INK, lw=1.25, zorder=7)
    labels_b = [f"{c}  {float(np.median(faults[faults['case'] == c]['ms'])):.0f}"
                for c in order]
    ax_b.set_xlim(0, 2600)
    ax_b.set_ylim(-0.55, 4.55)
    ax_b.set_xticks([0, 500, 1000, 1500, 2000, 2500])
    ax_b.set_yticks(range(5))
    ax_b.set_yticklabels(labels_b, fontsize=6.0)
    ax_b.set_xlabel("Response time (ms)")
    ax_b.set_title("Fault-condition response")
    clean_horizontal(ax_b)

    # panel c: containment and release counts
    for i, case in enumerate(order):
        r = fsum[fsum["case"] == case].iloc[0]
        y = i
        ax_c.barh(y, float(r["released"]), height=0.56, color=KWAIT,
                  edgecolor="none", zorder=2)
        x_txt = float(r["released"]) + 3.0
        ax_c.text(x_txt, y, f"{int(r['released'])}/{int(r['members'])}",
                  ha="left", va="center", fontsize=6.0, color=INK)
    ax_c.set_xlim(0, 132)
    ax_c.set_ylim(-0.55, 4.55)
    ax_c.set_xticks([0, 50, 100])
    ax_c.set_yticks(range(5))
    ax_c.set_yticklabels(["disagree", "fault", "minimal", "readonly", "budget"],
                         fontsize=6.2)
    ax_c.set_xlabel("Instances released / members")
    ax_c.set_title("Containment & release")
    clean_horizontal(ax_c)

    for ax, letter in zip(axes, "abc"):
        add_panel_label(ax, letter)
    handles = [
        Line2D([], [], marker="o", linestyle="none", ms=4.4, mfc="white",
               mec=BASELINE, mew=0.9, label="Full restart"),
        Line2D([], [], marker="s", linestyle="none", ms=4.4, mfc=B2,
               mec="white", mew=0.4, label="Local fallback"),
    ]
    fig.legend(handles=handles, loc="upper center", bbox_to_anchor=(0.5, 0.985),
               ncol=2, frameon=False, fontsize=6.8, handletextpad=0.4,
               columnspacing=2.2, borderaxespad=0.0)
    fig.text(0.5, 0.020,
             "Historical P15/P14-17 \u00b7 recovery n = 6 pairs (restart includes Docker stop/start and setup) \u00b7 "
             "100/100 fault trials matched expected, 240/240 members released \u00b7 B1 host retry NOT RUN \u00b7 PARTIAL",
             ha="center", va="bottom", fontsize=6.0, color=MUTED)
    finalize(fig, out / "P18_Fig12_historical_E9_fault_recovery", scripts)


# --------------------------------------------------------------------------
# Fig13 Historical E10 kernel capability & isolation checks (10 QEMU boots)
# --------------------------------------------------------------------------
def _e10_short(suite, msg):
    m = msg.lower()
    if "delegated query" in m:
        return "C1 Query / revocation"
    if "epoch fencing" in m:
        return "C2 Epoch fence / cleanup"
    if m == "pass":
        return ("C3 Capability PASS" if suite == "capability-smoke"
                else "X7 Context PASS")
    if "ordinary process" in m:
        return "X1 Ordinary access denied"
    if "both agents" in m:
        return "X2 Distinct domains"
    if "pages=1 " in m:
        return "X3 FIFO 1p / 8c"
    if "write protection" in m:
        return "X4 Write-protect / exec"
    if "pages=16 " in m:
        return "X5 FIFO 16p / 128c"
    if "two live agents" in m:
        return "X6 Same-VA payloads"
    return "Other context check"


def figure_13(root, out, source, scripts):
    checks, boot_rows = [], []
    first_order = None
    for boot in range(10):
        txt = (root / f"E10/raw/e10/{boot}/serial.log").read_text(
            encoding="utf-8", errors="replace")
        matches = [(suite, msg.strip()) for suite, msg in
                   re.findall(r"\[(capability-smoke|context-smoke)\] (.+)", txt)]
        uniq = []
        for item in matches:
            if item not in uniq:
                uniq.append(item)
        assert len(uniq) == 10, f"boot {boot}: expected 10 unique smoke checks, got {len(uniq)}"
        if first_order is None:
            first_order = uniq
        else:
            assert uniq == first_order
        for suite, msg in uniq:
            checks.append({"boot": boot, "suite": suite, "assertion": msg,
                           "short_label": _e10_short(suite, msg), "pass": 1})
        boot_rows.append({
            "boot": boot, "checks_total": len(uniq), "checks_pass": len(uniq),
            "cap_smoke_pass": 1, "context_smoke_pass": 1,
        })
    chk = pd.DataFrame(checks)
    bsum = pd.DataFrame(boot_rows)
    chk.to_csv(source / "F13_e10_boot_checks.csv", index=False)
    bsum.to_csv(source / "F13_e10_boot_summary.csv", index=False)
    order_items = list(first_order)
    short_by_item = {item: _e10_short(item[0], item[1]) for item in order_items}
    assert len(set(short_by_item.values())) == 10

    host_rows, host_cases = [], []
    for fname, label in (("mission.xml", "Mission / delegation"),
                         ("govern.xml", "Governance / admission")):
        tree = ET.parse(root / "E10/raw" / fname)
        suite = tree.getroot().find("testsuite")
        tests = int(suite.attrib["tests"])
        failures = int(suite.attrib.get("failures", 0))
        errors = int(suite.attrib.get("errors", 0))
        skipped = int(suite.attrib.get("skipped", 0))
        passed = tests - failures - errors - skipped
        host_rows.append({
            "suite": label, "file": fname, "tests": tests, "passed": passed,
            "skipped": skipped, "failures": failures, "errors": errors,
            "time_s": float(suite.attrib.get("time", 0.0)),
        })
        for tc in suite.findall("testcase"):
            if tc.find("failure") is not None or tc.find("error") is not None:
                status = "failed"
            elif tc.find("skipped") is not None:
                status = "skipped"
            else:
                status = "passed"
            host_cases.append({
                "suite": label, "file": fname, "case": tc.attrib.get("name", ""),
                "classname": tc.attrib.get("classname", ""),
                "time_s": float(tc.attrib.get("time", 0.0)), "status": status,
            })
    host = pd.DataFrame(host_rows)
    host_cases = pd.DataFrame(host_cases)
    assert len(host_cases) == int(host["tests"].sum())
    host.to_csv(source / "F13_e10_host_tests.csv", index=False)
    host_cases.to_csv(source / "F13_e10_host_cases.csv", index=False)

    b0 = pd.read_csv(root / "E10/b0_summary.csv")
    b1 = pd.read_csv(root / "E10/b1_summary.csv")
    scen = pd.read_csv(root / "E10/permission_baseline_scenarios.csv")
    scen = scen[["arm", "scenario", "supported", "expected", "trials", "matched",
                 "matched_rate", "median_latency_ms", "p95_latency_ms", "error_codes", "note"]]
    scen.to_csv(source / "F13_e10_baseline_scenarios.csv", index=False)

    labels_b0 = {
        "path_escape_denied": "Path escape (../)",
        "symlink_escape_denied": "Symlink escape",
        "hardlink_alias_denied": "Hardlink alias",
        "read_own_allowed": "Read own file",
        "read_mode000_denied": "Mode 0000 read denied",
        "write_readonly_denied": "Read-only write denied",
        "exec_nonexec_denied": "Non-exec exec denied",
        "dir_traversal_denied": "Dir traversal denied",
        "process_memory_isolation": "Fork memory isolation",
        "revocation_chmod_denied": "chmod revocation",
    }
    labels_b1 = {
        "hardlink_alias_denied": "Hardlink alias",
        "allowed_read": "Allowed read",
        "path_escape_denied": "Path escape (../)",
        "absolute_path_denied": "Absolute path",
        "write_allow_once": "Write allow-once",
        "write_denied": "Write denied",
        "approval_expired": "Approval expired",
        "wrong_session": "Wrong session",
        "approval_replay": "Approval replay",
        "session_scope_exact": "Session scope exact",
        "revocation_after_close": "Revocation after close",
        "cancel_pending": "Cancel pending",
    }
    fail_color = "#B4534B"

    def ordered(df, labels):
        z = df.copy()
        z["_label"] = z["scenario"].map(labels)
        z["_fail"] = z["matched_rate"] < 1.0
        return z.sort_values(["_fail", "matched_rate", "_label"],
                             ascending=[False, True, True]).reset_index(drop=True)

    b0o = ordered(b0, labels_b0)
    b1o = ordered(b1, labels_b1)

    fig, axes = plt.subplots(2, 2, figsize=(WIDTH_MM * MM, 150 * MM))
    fig.subplots_adjust(left=0.195, right=0.985, bottom=0.085, top=0.905,
                        wspace=0.50, hspace=0.38)
    ax_a, ax_b, ax_c, ax_d = axes.ravel()

    # panel a: Ours serial-log matrix (10 boots x 10 checks)
    y_of = {item: 9 - i for i, item in enumerate(order_items)}
    for _, r in chk.iterrows():
        ax_a.scatter(r["boot"], y_of[(r["suite"], r["assertion"])], marker="s", s=26,
                     color=KWAIT, edgecolors="white", linewidths=0.5, zorder=4)
    ax_a.axhline(6.5, color="#C9CED3", lw=0.7, ls=DASH, zorder=1)
    ax_a.set_xlim(-0.55, 9.55)
    ax_a.set_ylim(-0.55, 9.55)
    ax_a.set_xticks(range(10))
    ax_a.set_xticklabels([str(i) for i in range(10)])
    ax_a.set_yticks(range(10))
    ax_a.set_yticklabels([short_by_item[item] for item in order_items[::-1]], fontsize=5.8)
    ax_a.set_xlabel("Independent QEMU boot")
    ax_a.set_title("Ours: serial-log smoke checks")
    ax_a.tick_params(axis="both", length=0)
    for side in ("top", "right", "left", "bottom"):
        ax_a.spines[side].set_visible(False)

    # panel b: Ours archived host pytest outcomes
    for i, r in enumerate(host_rows):
        y = 1 - i
        p, s = int(r["passed"]), int(r["skipped"])
        ax_b.barh(y, p, height=0.46, color=KWAIT, edgecolor="none", zorder=2)
        if s > 0:
            ax_b.barh(y, s, left=p, height=0.46, color="#C6CAD0",
                      edgecolor="none", zorder=3)
        txt = f"{p} passed" + (f", {s} skipped" if s else ", 0 skipped")
        ax_b.text(p + s + 0.7, y, txt, ha="left", va="center",
                  fontsize=5.9, color=INK)
    ax_b.set_xlim(0, 44)
    ax_b.set_ylim(-0.62, 1.62)
    ax_b.set_xticks([0, 10, 20, 30, 40])
    ax_b.set_yticks([1, 0])
    ax_b.set_yticklabels(["Mission / delegation\nmission.xml",
                          "Governance / admission\ngovern.xml"], fontsize=5.9)
    ax_b.set_xlabel("Host pytest cases")
    ax_b.set_title("Ours: host pytest outcomes")
    clean_horizontal(ax_b)

    # panels c/d: B0 / B1 baseline scenario outcomes
    def scenario_panel(ax, z, title):
        yvals = list(range(len(z)))[::-1]
        ax.axvline(100, color="#DDE2E7", lw=0.6, ls=(0, (3.0, 2.0)), zorder=0)
        for yi, (_, r) in zip(yvals, z.iterrows()):
            rate = float(r["matched_rate"]) * 100.0
            c = KWAIT if rate >= 100.0 - 1e-9 else fail_color
            if rate > 0:
                ax.barh(yi, rate, height=0.62, color=c, edgecolor="none", zorder=2)
            else:
                ax.plot([0, 0], [yi - 0.29, yi + 0.29], color=c, lw=1.9, zorder=4,
                        solid_capstyle="butt")
            ax.text(rate + 2.5 if rate > 0 else 2.5, yi,
                    f"{int(r['matched'])}/{int(r['trials'])}",
                    ha="left", va="center", fontsize=5.3, color=INK)
        ax.set_yticks(yvals)
        ax.set_yticklabels(z["_label"].tolist(), fontsize=5.3)
        ax.set_xlim(0, 132)
        ax.set_ylim(-0.6, len(z) - 0.4)
        ax.set_xticks([0, 25, 50, 75, 100])
        ax.set_xlabel("Matched trials (%)")
        ax.set_title(title)
        clean_horizontal(ax)

    b0_tot, b0_m = int(b0["trials"].sum()), int(b0["matched"].sum())
    b1_tot, b1_m = int(b1["trials"].sum()), int(b1["matched"].sum())
    scenario_panel(ax_c, b0o, f"B0 Host-Linux \u00b7 {b0_m}/{b0_tot}")
    scenario_panel(ax_d, b1o, f"B1 Userspace \u00b7 {b1_m}/{b1_tot}")

    for ax, letter in ((ax_a, "a"), (ax_b, "b"), (ax_c, "c"), (ax_d, "d")):
        add_panel_label(ax, letter)
    handles = [
        Line2D([], [], marker="s", linestyle="none", ms=4.2, mfc=KWAIT,
               mec="white", mew=0.4, label="PASS / matched"),
        Line2D([], [], marker="s", linestyle="none", ms=4.2, mfc="#C6CAD0",
               mec="white", mew=0.4, label="Skipped"),
        Line2D([], [], marker="s", linestyle="none", ms=4.2, mfc=fail_color,
               mec="white", mew=0.4, label="Negative / mismatch"),
    ]
    fig.legend(handles=handles, loc="upper center", bbox_to_anchor=(0.5, 0.985),
               ncol=3, frameon=False, fontsize=6.6, handletextpad=0.4,
               columnspacing=1.8, borderaxespad=0.0)
    fig.text(0.5, 0.018,
             "E10 \u00b7 Ours: 10 boots \u00d7 10 checks PASS, host pytest 41 pass / 2 skip / 0 fail \u00b7 "
             "B0: 70/100 \u00b7 B1: 110/120 \u00b7 unsupported delegation/epoch; B1 lacks kernel memory isolation \u00b7 PARTIAL",
             ha="center", va="bottom", fontsize=5.7, color=MUTED)
    finalize(fig, out / "P18_Fig13_historical_E10_permission_isolation", scripts)


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--root", type=Path,
                    default=Path(__file__).resolve().parents[1])
    ap.add_argument("--out", type=Path, default=Path(__file__).resolve().parent)
    ap.add_argument("--skills-scripts", type=Path, required=True)
    args = ap.parse_args()
    root = args.root.resolve()
    out = args.out.resolve()
    scripts = args.skills_scripts.resolve()
    sys.path.insert(0, str(scripts))
    source = out / "source_data"
    source.mkdir(parents=True, exist_ok=True)
    figure_1(root, out, source, scripts)
    figure_2(root, out, source, scripts)
    figure_3(root, out, source, scripts)
    figure_4(root, out, source, scripts)
    figure_5(root, out, source, scripts)
    figure_6(root, out, source, scripts)
    figure_7(root, out, source, scripts)
    figure_8(root, out, source, scripts)
    figure_9(root, out, source, scripts)
    figure_10(root, out, source, scripts)
    figure_11(root, out, source, scripts)
    figure_12(root, out, source, scripts)
    figure_13(root, out, source, scripts)
    print("P18 figures written to", out)


if __name__ == "__main__":
    main()
