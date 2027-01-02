"""Offline audit of E7 through E12. Pass a directory of captured receipts."""

import csv
import hashlib
import json
import math
import random
import sys
from pathlib import Path
from statistics import median, mean
from xml.etree import ElementTree as ET

root = Path(sys.argv[1])
if not __debug__:
    raise SystemExit("Run without -O to enable verification")
evidence = []


def read(name):
    p = root / name
    raw = p.read_bytes()
    evidence.append(hashlib.sha256(raw).hexdigest() + "  " + name)
    return raw.decode("utf-8-sig", errors="replace")


def data(tag, n):
    rows = [json.loads(line) for line in read(tag + ".jsonl").splitlines()]
    assert len(rows) == n, (tag, len(rows))
    return rows


def unique(rows, *keys):
    assert len({tuple(r[k] for k in keys) for r in rows}) == len(rows)


def p95(a):
    return sorted(a)[math.ceil(0.95 * len(a)) - 1]


def diff(pairs):
    d = [a - b for a, b in pairs]
    rng = random.Random(712)
    bs = sorted(median(rng.choices(d, k=len(d))) for i in range(10000))
    return f"{median(d):+.1f} [{bs[249]:+.1f}, {bs[9749]:+.1f}]"


lines = [
    "# 知弈 rCore · E7–E12 实验报告",
    "",
    "## E7　自然语言组队",
    "",
    "六种目标各替换十个英文字段。使用临时 Guest 发现的能力目录和 DeepSeek Flash，按字段与初始角色顺序完全一致计分。此处只评估计划生成。",
    "",
    "|请求方式|正确|超时|其他拒绝|成功请求中位 ms|",
    "|---|---:|---:|---:|---:|",
]
for tag, label in [("e7", "原客户端"), ("e7pool", "复用连接")]:
    a = data(tag, 60)
    unique(a, "case", "field")
    assert len(set(r["case"] for r in a)) == 6 and len(set(r["field"] for r in a)) == 10
    for r in a:
        assert r["ok"] == (
            r.get("actual") == r["expected"] and r.get("selected") == r["field"]
        )
    good = [r for r in a if r["ok"]]
    timeout = sum("Timeout" in r.get("error", "") for r in a)
    lines.append(
        f"|{label}|{len(good)}/60|{timeout}|{60 - len(good) - timeout}|{median(r['ms'] for r in good):.1f}|"
    )
lines += [
    "",
    "两轮使用相同目标集，服务时段、超时和重试设置也有变化，不能将差异完全归于连接复用。各目标的错误记录见 e7.jsonl 与 e7pool.jsonl。固定六角色团队仅作为资源上限参照，没有越过只读任务授权启动写入者。",
    "",
    "## E8　强制核验与按需委派",
    "",
    "每场景 6 对独立启动，固定角色模型回复。耗时从启动 Patrol 至任务完成，排除镜像启动和数据准备。差值为按需减强制，按块重采样 10,000 次给出探索性 95% 区间。",
    "",
    "|输入|按需实例 / 强制实例|按需 ms|强制 ms|配对差 ms|",
    "|---|---:|---:|---:|---:|",
]
a = list(csv.DictReader(read("e8.csv").splitlines()))
assert len(a) == 24
unique(a, "boot")
unique(a, "block", "case", "policy")
for case in ["healthy", "mixed"]:
    pairs = []
    for i in range(1, 7):
        x, y = sorted(
            [r for r in a if r["case"] == case and int(r["block"]) == i],
            key=lambda r: r["policy"],
        )
        assert x["report_sha256"] == y["report_sha256"] and x["image"] == y["image"]
        assert x["launches"] == x["released"] == ("5" if case == "healthy" else "6")
        assert y["launches"] == y["released"] == "6"
        assert x["decision"] == ("skipped" if case == "healthy" else "accepted")
        pairs.append((float(x["elapsed_ms"]), float(y["elapsed_ms"])))
    lines.append(
        f"|{case}|{x['launches']} / 6|{median(v[0] for v in pairs):.1f}|{median(v[1] for v in pairs):.1f}|{diff(pairs)}|"
    )
lines += [
    "",
    "12 对报告逐对哈希一致。健康队列省去一次核验，混合队列保留核验。固定回复结果不能代替网络模型端到端耗时。",
    "",
    "## E9　异常恢复与资源治理",
    "",
]
a = data("e9", 12)
unique(a, "case", "block")
pairs = []
for b in range(6):
    x, y = sorted([r for r in a if r["block"] == b], key=lambda r: r["case"])
    assert x["ok"] and y["ok"] and len(x["runs"]) == 1 and len(y["runs"]) == 2
    assert x["runs"][0]["retry"] and x["runs"][0]["digest"] == y["runs"][1]["digest"]
    for r in x["runs"] + y["runs"]:
        assert len(r["roles"]) == r["released"]
    pairs.append((x["total"], y["total"]))
lines += [
    f"局部替补和重启重做各 6 次，最终报告逐对一致。局部替补总耗时中位数 {median(p[0] for p in pairs):.0f} ms，重做 {median(p[1] for p in pairs):.0f} ms，配对差 {diff(pairs)} ms。",
    "",
    "局部组允许 7 个实例，在故障镜像内替补汇总进程。重做组先限制 6 个实例使原任务停止，再启动标准镜像重建输入。计时包括 Docker 启停、准备和回读，预算与镜像不同，不能视为纯重调度开销。",
    "",
    "|故障条件|按预期停止|释放实例|",
    "|---|---:|---:|",
]
a = data("faults", 100)
unique(a, "case", "block", "rep")
for case, label in [
    ("-fault", "汇总异常且无替补预算"),
    ("-disagree", "双路计数不一致"),
    ("budget", "委派额度不足"),
    ("-minimal", "能力不完整"),
    ("-readonly", "只读镜像"),
]:
    part = [r for r in a if r["case"] == case]
    assert len(part) == 20 and all(
        r["ok"] and r["members"] == r["released"] for r in part
    )
    lines.append(f"|{label}|20/20|{sum(r['released'] for r in part)}|")
lines += [
    "",
    "每种条件 4 次冷启动，每次 5 轮。判据为无报告回执、无写入成员且已启动成员全部释放。能力不足时可在宿主预检阶段拒绝。",
    "",
    "## E10　授权与隔离",
    "",
]
for i in range(10):
    text = read(f"e10/{i}/serial.log")
    assert all(
        marker in text
        for marker in [
            "[capability-smoke] PASS",
            "[context-smoke] PASS",
            "epoch fencing and parent-exit cleanup verified",
            "ordinary process access denied",
        ]
    )
for name in ("mission", "govern"):
    tests = list(ET.fromstring(read(name + ".xml")).iter("testcase"))
    assert all(t.find("failure") is None and t.find("error") is None for t in tests)
    passed = {t.get("name") for t in tests if t.find("skipped") is None}
    if name == "mission":
        skipped = {t.get("name") for t in tests if t.find("skipped") is not None}
        assert len(passed) == 14
    else:
        assert skipped <= passed and len(passed) == 27
lines += [
    "10 次独立 QEMU 启动均通过 cap_smoke 与 context_smoke，覆盖合法委派、权限衰减、过期、撤销、代次失效、父进程退出清理和上下文隔离。镜像为前期专项留存的 k.bin 与 k.img，区别于团队实验的 p1417 镜像。",
    "",
    "宿主补充验证 14 + 27 项通过，第一轮跳过的两项已在第二轮启用对应开关验证。这些检查混合使用单元测试和 Guest 测试，不能据此估算任意越权尝试的成功率。",
    "",
    "## E11　连续组队与准入压力",
    "",
    "三次启动，各连续执行 36 团队，文件数按 1、2、3 递增。耗时包含团队管理和固定决策，不含建盘。P95 为最近秩。吞吐量为活跃执行时间倒数。",
    "",
    "|角色数|文件数|任务数|中位 ms|P95 ms|任务/秒|",
    "|---:|---:|---:|---:|---:|---:|",
]
a = data("e11", 108)
unique(a, "boot", "team")
ids = [(r["boot"], i) for r in a for i in r["instances"]]
assert len(set(ids)) == len(ids) and all(
    r["ok"] and r["files"] == r["n"] and len(r["instances"]) == r["released"] for r in a
)
for k in (1, 3, 4):
    for n in (1, 2, 3):
        t = [r["ms"] for r in a if len(r["roles"]) == k and r["n"] == n]
        assert len(t) == 12
        lines.append(f"|{k}|{n}|12|{median(t):.0f}|{p95(t):.0f}|{12000 / sum(t):.2f}|")
s = data("stress", 16)
assert all(r["ok"] for r in s) and s[-1]["case"] == "after"
busy = [t for r in s[:-1] for t in r["busy_ms"]]
assert len(busy) == 55
lines += [
    "",
    f"108 个团队共 {len(ids)} 个实例，均释放且同一启动内未重用实例号。另在一个团队活动时顺序追加启动请求，2、4、8 个请求各测 5 轮。55 个额外请求均返回 TEAM_BUSY，拒绝耗时中位数 {median(busy):.1f} ms。取消回收后再次启动成功。当前 Bridge 仅维护一个活动团队，不能将拒绝数当成并发执行吞吐量。",
    "",
]
cases = {
    "healthy": "rrr",
    "alert": "arr",
    "unknown": "urr",
    "mixed": "ura",
    "burst": "aaa",
    "incomplete": "uua",
}
names = {"r": "ready", "a": "alert", "u": "unknown"}
a = data("e12", 90)
extra = data("noexample", 30)
unique(a + extra, "boot")
unique(a, "block", "case", "arm")
unique(extra, "block", "case")
for r in a + extra:
    assert r["models"] == ["deepseek-flash"]
    expect = [names[x] for x in cases[r["case"]]]
    queue = [
        i for tag in ("alert", "unknown") for i, v in enumerate(expect) if v == tag
    ]
    valid = r.get("status") == expect and r.get("queue") == queue
    assert valid == r["ok"], r
    if r["arm"] != "single":
        assert r["released"] == len(r["roles"]) and r["roles"][-1] == "writer"
        assert r["decision"] == (
            "skipped"
            if r["arm"] == "dynamic" and r["case"] == "healthy"
            else "accepted"
        )
for b in range(5):
    for c in cases:
        pair = [
            r for r in a if r["case"] == c and r["block"] == b and r["arm"] != "single"
        ]
        assert len(pair) == 2 and pair[0]["digest"] == pair[1]["digest"]
lines += [
    "## E12　真实模型与 Guest 任务对照",
    "",
    "DeepSeek Flash。每组 6 种告警输入分布 × 5 次独立启动，每次 3 条记录。评分要求逐条分类、按优先级输出的索引和回读一致。时间从准备好输入后开始，到报告回读为止，含网络请求，不含启动与建数。Token 按实际返回的 usage 求和。",
    "",
    "|方案|通过|耗时中位 ms|P95 ms|平均 Token|平均模型调用|角色进程总数|",
    "|---|---:|---:|---:|---:|---:|---:|",
]
sets = [[r for r in a if r["arm"] == arm] for arm in ("single", "fixed", "dynamic")] + [
    extra
]
table = []
for label, part in zip(["单模型", "固定团队", "动态团队", "单模型去示例补测"], sets):
    times = [r["ms"] for r in part]
    table.append(
        [
            label,
            sum(r["ok"] for r in part),
            round(median(times), 1),
            round(p95(times), 1),
            round(mean(r["tokens"] for r in part), 1),
            round(mean(r["calls"] for r in part), 1),
            sum(len(r.get("roles", [])) for r in part),
        ]
    )
    lines.append("|" + "|".join(map(str, table[-1])) + "|")
lines += [
    "",
    "各输入的通过次数（每格 5 次）",
    "",
    "|输入|单模型|固定|动态|单模型去示例|",
    "|---|---:|---:|---:|---:|",
]
for name in cases:
    lines.append(
        "|"
        + name
        + "|"
        + "|".join(
            str(sum(r["ok"] for r in part if r["case"] == name)) for part in sets
        )
        + "|"
    )
diffs = []
for c in cases:
    for b in range(5):
        x, y = sorted(
            (
                r
                for r in a
                if r["block"] == b and r["case"] == c and r["arm"] != "single"
            ),
            key=lambda r: r["arm"],
        )
        diffs.append((x["ms"], y["ms"]))
lines += [
    "",
    f"动态减固定的配对耗时差为 {diff(diffs)} ms。两组 30 对报告哈希逐对相同。动态团队在健康输入下跳过 5 次核验，其他输入均进行核验。动态组增加一次模型规划，固定组直接使用已知计划。",
    "",
    "单模型由宿主读取文件交给模型分类与排序，写回 JSON。团队由模型决定字段或规划，Guest 程序执行分类、核验和报告写入。两组按共同业务输出评分，工具、算法与报告格式不同，不能将准确率差异单独归因于智能体数量。六类输入均为同一告警业务，未验证六个独立业务领域。",
    "",
    "试跑发现报告可成为后续检索输入，因此正式实验每条记录均有独立启动标识。单模型试跑输出结构存在歧义，正式提示词明确数组格式，另测删除示例的版本。补测时段不同，独立列示。网络耗时受共享宿主及服务负载影响。",
    "",
]
manifest = root / "inputs.sha256"
if manifest.exists() and manifest.read_text().splitlines() != evidence:
    raise SystemExit("Input hashes changed, use a separate directory for new runs")
with (root / "e12-summary.csv").open("w", encoding="utf-8-sig", newline="") as f:
    w = csv.writer(f)
    w.writerow(
        [
            "方案",
            "通过数",
            "中位耗时ms",
            "P95ms",
            "平均Token",
            "平均调用",
            "Guest成员数",
        ]
    )
    w.writerows(table)


def comparison(rows):
    svg = [
        '<svg xmlns="http://www.w3.org/2000/svg" width="990" height="312" viewBox="0 0 990 312" font-family="Microsoft YaHei, sans-serif" fill="#162d47">',
        '<rect width="990" height="312" fill="#f6f9fc" rx="14"/>',
    ]

    def label(x, y, text, size=15):
        svg.append(f'<text x="{x}" y="{y}" font-size="{size}">{text}</text>')

    label(24, 36, "E12  告警分诊与报告回读 · 每组 30 次", 21)
    for j, (title, limit) in enumerate(
        [("通过次数", 30), ("中位耗时（秒）", 4), ("平均 Token", 750)]
    ):
        x = 200 + 260 * j
        label(x, 74, title)
        for i, r in enumerate(rows):
            y = 110 + 43 * i
            if not j:
                label(24, y, r[0])
            value = [r[1], r[2] / 1000, r[4]][j]
            color = ["#718298", "#3965ba", "#078073", "#a3acb9"][i]
            svg.append(
                f'<rect x="{x}" y="{y - 13}" width="{170 * value / limit}" height="14" rx="3" fill="{color}"/>'
            )
            label(x + 181, y, [f"{r[1]}/30", f"{r[2] / 1000:.2f}", str(r[4])][j])
    label(
        24,
        289,
        "各列从零起算。耗时含网络推理与报告回读，排除启动与建数。去示例组为另一时段的补测。",
        14,
    )
    (root / "comparison.svg").write_text("".join(svg) + "</svg>", encoding="utf8")


comparison(table)
lines.insert(
    next(i for i, line in enumerate(lines) if line.startswith("|方案|")),
    "![E12 通过次数、耗时与 Token](comparison.svg)\n",
)
(root / "report.md").write_text("\n".join(lines), encoding="utf8")
(root / "inputs.sha256").write_text("\n".join(evidence) + "\n", encoding="utf8")
print(len(evidence), "inputs checked")
