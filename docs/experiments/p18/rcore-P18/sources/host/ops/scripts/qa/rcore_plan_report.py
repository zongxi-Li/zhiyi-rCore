"""Audit original vs local planning with paired block bootstrap intervals."""

import csv
import hashlib
import json
import math
import random
import sys
from pathlib import Path
from statistics import mean, median

if not __debug__:
    raise SystemExit("Run without -O")
root = Path(sys.argv[1])
boots = set()
hashes = []


def read(tag, labels, arms):
    name = tag + ".jsonl"
    data = (root / name).read_bytes()
    hashes.append(hashlib.sha256(data).hexdigest() + "  " + name)
    rows = [json.loads(s) for s in data.splitlines()]
    expected = {
        (key, b, arm) for key in labels.split() for b in range(5) for arm in arms
    }
    for r in rows:
        expected.remove((r["case"], r["block"], r.get("arm", "lookup")))
        assert r["boot"] not in boots
        boots.add(r["boot"])
    assert not expected
    return rows


def p95(a):
    return sorted(a)[math.ceil(0.95 * len(a)) - 1]


def interval(pairs):
    grouped = [[v for block, v in pairs if block == i] for i in range(5)]
    rng = random.Random(20270102)
    samples = sorted(
        median(x for group in rng.choices(grouped, k=5) for x in group)
        for _ in range(10000)
    )
    return samples[249], samples[9749]


EXPECTED = {
    "healthy": ["ready"] * 3,
    "alert": ["alert", "ready", "ready"],
    "unknown": ["unknown", "ready", "ready"],
    "mixed": ["unknown", "ready", "alert"],
    "burst": ["alert"] * 3,
    "incomplete": ["unknown", "unknown", "alert"],
    "atlas": ["pending", "done", "unknown"],
    "stock": ["pending", "pending", "done"],
    "onboard": ["done"] * 3,
}


def verify_result(r, tag):
    statuses = EXPECTED[r["case"]]
    assert r["files"] == 3 and statuses == r["status"]
    assert len(r["digest"]) == 64 and len(set(r["instances"])) == len(r["roles"])
    if tag == "alerts":
        queue = [
            i
            for name in ("alert", "unknown")
            for i, v in enumerate(statuses)
            if v == name
        ]
        assert r["queue"] == queue and r["field"] == "scheduler"
        assert r["decision"] == ("accepted" if queue else "skipped")
        assert ("counter" in r["roles"]) == bool(queue)
        keys = ("ready", "alert", "unknown")
    else:
        assert r["field"] == r["case"] and "counter" in r["roles"]
        keys = ("pending", "done", "unknown")
    assert r["summary"] == {k: statuses.count(k) for k in keys}


lines = [
    "# rCore 动态组队优化 · 配对复测",
    "",
    "两组使用同一份代码、能力目录发现流程和 DeepSeek Flash 配置。原组关闭本地规划，优化组根据单一字段和明确能力组合生成计划。两组均调用真实模型处理检索和复核，由 Guest 完成执行、核验和写入。",
    "",
    "每个输入轮换先后顺序，每次重新启动独立 Guest。计时从计划生成到报告回读，包含网络与 Bridge，排除启动、能力发现和建数。Token 为模型实际返回的用量。",
    "",
]
summary = []
for tag, name, labels in [
    ("alerts", "告警分诊", "healthy alert unknown mixed burst incomplete"),
    ("checklist", "任务清单", "atlas stock onboard"),
]:
    rows = read(tag, labels, ("original", "local"))
    lines.extend(
        [
            "## " + name,
            "",
            "|规划方式|通过|中位耗时 ms|P95 ms|规划中位 ms|平均 Token|平均模型调用|",
            "|---|---:|---:|---:|---:|---:|---:|",
        ]
    )
    means = []
    for arm, title in [("original", "模型规划"), ("local", "本地规划")]:
        part = [r for r in rows if r["arm"] == arm]
        for r in part:
            assert r["tokens"] == sum(v["tokens"] for v in r["usage"])
            if r["ok"]:
                verify_result(r, tag)
                assert r["released"] == len(r["roles"]) and r["plan_calls"] == int(
                    arm == "original"
                )
                assert len(r["usage"]) == 2 + r["plan_calls"]
                assert all(u["model"] == "deepseek-flash" for u in r["usage"])
        times = [r["ms"] for r in part if r["ok"]]
        means.append(mean(r["tokens"] for r in part))
        row = [
            title,
            f"{len(times)}/{len(part)}",
            round(median(times), 1),
            round(p95(times), 1),
            round(median(r["plan_ms"] for r in part if r["ok"]), 3),
            round(means[-1], 1),
            round(mean(len(r["usage"]) for r in part), 2),
        ]
        summary.append([name] + row)
        lines.append("|" + "|".join(map(str, row)) + "|")
    pairs = []
    for b in range(5):
        for label in labels.split():
            local, old = sorted(
                (r for r in rows if r["block"] == b and r["case"] == label),
                key=lambda r: r["arm"],
            )
            if local["ok"] and old["ok"]:
                for k in [
                    "field",
                    "digest",
                    "roles",
                    "summary",
                    "status",
                    "decision",
                    "queue",
                ]:
                    assert local.get(k) == old.get(k), (label, b, k)
                pairs.append((b, old["ms"] - local["ms"]))
    lo, hi = interval(pairs)
    lines.extend(
        [
            "",
            f"成功配对 {len(pairs)} 组，报告逐对哈希一致。平均 Token 降低 {1 - means[1] / means[0]:.1%}。原组减优化组的配对耗时中位数为 {median(v for _, v in pairs):.1f} ms，按轮次重采样的探索性 95% 区间为 [{lo:.1f}, {hi:.1f}] ms。优化组在 {sum(v > 0 for _, v in pairs)} 对中更快。",
            "",
        ]
    )
rows = read("search", "contract invoice shipment", ("lookup",))
lines.extend(["## 只读档案检索", "", "|业务|预期命中数|通过|", "|---|---:|---:|"])
for key, name, indices in [
    ("contract", "合同修订与签署", [0, 2]),
    ("invoice", "发票查找", [1]),
    ("shipment", "无对应运单", []),
]:
    part = [r for r in rows if r["case"] == key and r["ok"]]
    for r in part:
        assert (
            r["hits"] == indices
            and r["unchanged"]
            and r["roles"] == ["search"]
            and r["released"] == 1
        )
    lines.append(f"|{name}|{len(indices)}|{len(part)}/5|")
lines.extend(
    [
        "",
        "只读检索沿用模型规划，逐条回读三份源文件确认未改动。该组仅验证检索和过滤，不计入多智能体加速。",
        "",
        "## 适用范围",
        "",
        "清单采用发布、库存盘点和员工入职样例，均按文件统计待办、已完成和无法判定。它们共用同一套清单分类规则。档案仅测试关键词查找，不涉及合同审查、开票或物流系统操作。全部为合成数据。",
        "",
        "两类配对实验各有五个轮次，重采样 10,000 次。时间统计仅用通过的请求，Token 按所有记录中已返回的用量统计。两条采集进程部分重叠，共享宿主和在线服务。请使用同批配对比较，避免把不同批次的绝对耗时作为优化证据。",
        "",
        "本实验测量规划与执行接口，未计入桌面交互和人工审批时间。多字段、显式拓扑、自主重规划和扩展任务继续使用模型规划。",
    ]
)
for r in rows:
    if not r["ok"]:
        lines.append(
            f"- {r['case']} 轮次 {r['block']} 失败，{r.get('error')} {r.get('reason', '')}"
        )
manifest = root / "data.sha256"
if manifest.exists() and manifest.read_text().splitlines() != hashes:
    raise ValueError("changed receipts")


def draw():
    svg = [
        '<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="340" viewBox="0 0 1000 340" font-family="Microsoft YaHei, sans-serif" fill="#1b344b">',
        '<rect width="1000" height="340" fill="#f7f9fc" rx="14"/>',
    ]

    def label(x, y, msg, size=15):
        svg.append(f'<text x="{x}" y="{y}" font-size="{size}">{msg}</text>')

    label(24, 38, "动态组队  /  同批对照", 22)
    label(24, 68, "告警分诊 30 对    ·    任务清单 15 对    ·    DeepSeek Flash", 15)
    for x, col, title in [(240, 3, "中位耗时（秒）"), (615, 6, "平均 Token")]:
        label(x, 108, title, 16)
        for i, r in enumerate(summary):
            y = 145 + 39 * i + 10 * (i // 2)
            c = ["#6b82ab", "#087e73"][i % 2]
            if col == 3:
                if i % 2 == 0:
                    label(24, y + 18, r[0])
                label(125, y, r[1])
            w = 264 * r[col] / max(v[col] for v in summary)
            svg.append(
                f'<rect x="{x}" y="{y - 15}" width="{w}" height="17" rx="3" fill="{c}"/>'
            )
            label(
                x + w + 10, y, f"{r[col] / 1000:.2f}" if col == 3 else f"{r[col]:.1f}"
            )
    label(
        24,
        317,
        "两组均保留真实角色推理与 Guest 执行。耗时包含网络请求和报告回读，排除镜像启动和建数。",
        14,
    )
    (root / "compare.svg").write_text("".join(svg) + "</svg>", encoding="utf8")


draw()
lines.insert(2, "![同批规划方案对照](compare.svg)\n")
manifest.write_text("\n".join(hashes) + "\n")
(root / "report.md").write_text("\n".join(lines) + "\n", encoding="utf8")
with (root / "summary.csv").open("w", encoding="utf-8-sig", newline="") as f:
    w = csv.writer(f)
    w.writerow(
        [
            "任务",
            "规划方式",
            "通过",
            "中位ms",
            "P95ms",
            "规划中位ms",
            "平均Token",
            "平均调用",
        ]
    )
    w.writerows(summary)
print(len(boots), "unique boots")
