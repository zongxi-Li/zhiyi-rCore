#!/usr/bin/env python3
"""P18 E12: five-arm real-DeepSeek business benchmark with fair ordering.

Arms (one sample = one attempt on one fresh disposable Guest, real DeepSeek):
  single      B0  single model classifies and writes JSON report via Guest
  fixed       B1  fixed multi-agent team in Guest (Patrol, fixed plan)
  python_dag  B2  self-written host Python DAG (4 nodes, same Guest tools)
  langgraph   B3  host LangGraph StateGraph (same 4 nodes, same Guest tools)
  dynamic     Ours dynamic heterogeneous team in Guest (planning + Patrol)

The single, python_dag and langgraph arms share the identical classification
prompt, model, one-call budget and Guest report format, so they isolate
orchestration cost.  Fixed/dynamic team arms use the system's normal
mechanism (model selects fields / plans roles; Guest operators classify).
All arms are scored against the same independent expected status/queue.

The script is resumable: existing output JSONL rows are kept and skipped.
"""
from __future__ import annotations

import argparse
import asyncio
import hashlib
import json
import os
import sys
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import TypedDict
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[4]
QA = ROOT / "ops/scripts/qa"
sys.path[:0] = [
    str(QA), str(ROOT / "apps/agent"), str(ROOT / "apps/agentOS/src"),
    str(ROOT / "apps/agentOS"), str(ROOT / "ops/scripts/infra/windows/native"),
    str(ROOT), str(ROOT / "ops/scripts/qa/benchmark"),
]
import rcore_eval as base  # noqa: E402
from app.ai_engine import model_runtime  # noqa: E402
from app.ai_engine.model_runtime import generate_with_runtime_model as generate  # noqa: E402

ARMS = ("single", "fixed", "python_dag", "langgraph", "dynamic")
CLASSIFY_PROMPT = (
    '按输入顺序分类 scheduler，ready 为 ready，alert 为 alert，其他为 unknown。'
    '输出 JSON 对象，status 为三个状态数组，queue 为先 alert 后 unknown 的零基索引数组，'
    '组内保持输入顺序。status 必须为长度为 3 的字符串数组，不得按类别分组。'
    '例如输入 alert,missing,ready 则返回 {"status":["alert","unknown","ready"],"queue":[0,1]}。只输出 JSON。'
)


class CountedBackend:
    """Count runtime RPCs made through the Guest backend during the timed phase."""

    def __init__(self, backend):
        self._backend = backend
        self.calls = 0

    def __getattr__(self, name):
        return getattr(self._backend, name)

    async def call(self, *args, **kwargs):
        self.calls += 1
        return await self._backend.call(*args, **kwargs)


def expected_from(values):
    expected = ["unknown" if x == "missing" else x for x in values]
    target = [i for name in ("alert", "unknown") for i, s in enumerate(expected)
              if s == name]
    return expected, target


def validate_answer(text: str):
    ans = json.loads(text)
    status, queue = ans["status"], ans["queue"]
    if not (
        isinstance(status, list) and len(status) == 3
        and all(s in ("ready", "alert", "unknown") for s in status)
        and isinstance(queue, list)
        and all(type(i) is int and 0 <= i < 3 for i in queue)
    ):
        raise ValueError("schema")
    return status, queue


def usage(stats):
    def total(key, fallback=None):
        vals = []
        for row in stats:
            v = row.get(key)
            if v is None and fallback:
                v = row.get(fallback)
            vals.append(int(v or 0))
        return sum(vals)

    return dict(
        calls=len(stats),
        tokens=total("total_tokens", "tokens_used") or total("tokens_used"),
        input_tokens=total("input_tokens"),
        output_tokens=total("output_tokens"),
        models=sorted({str(row.get("model")) for row in stats if row.get("model")}),
        model_ms=round(sum(float(row.get("latency_ms") or 0) for row in stats), 1),
    )


async def guest_write_and_verify(be, body: str):
    created = await be.call("file.create", dict(name="solo"), side_effect=True)
    fid = created["result"]["file_id"]
    await be.call("file.write_text", dict(file_id=fid, content=body), side_effect=True)
    got = await base.read_file(be, fid)
    if got != body:
        raise ValueError("report readback mismatch")
    return fid


async def run_single(be, refs, cfg, measured):
    """B0: direct sequence: read -> one model call -> validate -> Guest write."""
    src = [await base.read_file(be, fid) for fid in refs]
    reply = await measured(
        text=json.dumps(src),
        context=[dict(role="system", content=CLASSIFY_PROMPT)], **cfg,
    )
    status, queue = validate_answer(reply["text"])
    body = json.dumps(dict(status=status, queue=queue), separators=(",", ":"))
    await guest_write_and_verify(be, body)
    return dict(status=status, queue=queue, body_sha256=hashlib.sha256(body.encode()).hexdigest())


async def run_python_dag(be, refs, cfg, measured):
    """B2: home-grown Python DAG with explicit node objects and edges."""
    class Node:
        def __init__(self, name, deps, fn):
            self.name, self.deps, self.fn = name, deps, fn

    async def read_node(_):
        return {"src": [await base.read_file(be, fid) for fid in refs]}

    async def classify_node(state):
        reply = await measured(
            text=json.dumps(state["src"]),
            context=[dict(role="system", content=CLASSIFY_PROMPT)], **cfg,
        )
        status, queue = validate_answer(reply["text"])
        return {"status": status, "queue": queue}

    async def write_node(state):
        body = json.dumps(dict(status=state["status"], queue=state["queue"]),
                          separators=(",", ":"))
        await guest_write_and_verify(be, body)
        return {"body_sha256": hashlib.sha256(body.encode()).hexdigest()}

    async def verify_node(state):
        return {"verified": True}

    nodes = [
        Node("read_inputs", (), read_node),
        Node("classify", ("read_inputs",), classify_node),
        Node("write_report", ("classify",), write_node),
        Node("verify_readback", ("write_report",), verify_node),
    ]
    state, done = {}, set()

    async def visit(node):
        if node.name in done:
            return
        for dep in node.deps:
            await visit(next(n for n in nodes if n.name == dep))
        state.update(await node.fn(state) or {})
        done.add(node.name)

    for node in nodes:
        await visit(node)
    return {k: state[k] for k in ("status", "queue", "body_sha256", "verified")}


async def run_langgraph(be, refs, cfg, measured):
    """B3: host LangGraph StateGraph over the same four nodes and tools."""
    from langgraph.graph import END, StateGraph

    class State(TypedDict, total=False):
        src: list
        status: list
        queue: list
        body_sha256: str
        verified: bool

    async def read_node(state):
        return {"src": [await base.read_file(be, fid) for fid in refs]}

    async def classify_node(state):
        reply = await measured(
            text=json.dumps(state["src"]),
            context=[dict(role="system", content=CLASSIFY_PROMPT)], **cfg,
        )
        status, queue = validate_answer(reply["text"])
        return {"status": status, "queue": queue}

    async def write_node(state):
        body = json.dumps(dict(status=state["status"], queue=state["queue"]),
                          separators=(",", ":"))
        await guest_write_and_verify(be, body)
        return {"body_sha256": hashlib.sha256(body.encode()).hexdigest()}

    async def verify_node(state):
        return {"verified": True}

    graph = StateGraph(State)
    graph.add_node("read_inputs", read_node)
    graph.add_node("classify", classify_node)
    graph.add_node("write_report", write_node)
    graph.add_node("verify_readback", verify_node)
    graph.set_entry_point("read_inputs")
    graph.add_edge("read_inputs", "classify")
    graph.add_edge("classify", "write_report")
    graph.add_edge("write_report", "verify_readback")
    graph.add_edge("verify_readback", END)
    app = graph.compile()
    out = await app.ainvoke({})
    return {k: out[k] for k in ("status", "queue", "body_sha256", "verified")}


async def smoke(blocks: int, output: Path, arms_filter=None):
    cfg = base.config()
    client = model_runtime.AsyncOpenAI(
        api_key=cfg["api_key"], base_url=cfg["base_url"], timeout=18, max_retries=1,
    )

    class Borrowed:
        chat = client.chat

        async def close(self):
            pass

    done = set()
    if output.exists():
        for line in output.read_text(encoding="utf-8").splitlines():
            if line.strip():
                row = json.loads(line)
                done.add((row["block"], row["case"], row["arm"]))
    output.parent.mkdir(parents=True, exist_ok=True)
    image_id = await asyncio.to_thread(
        lambda: __import__("subprocess").check_output(
            ["docker", "inspect", "--type=image", "-f", "{{.Id}}", base.IMAGE],
            text=True).strip()
    )
    manifest = output.with_suffix(".manifest.json")
    if not manifest.exists():
        manifest.write_text(json.dumps({
            "experiment_id": "E12",
            "script": "ops/scripts/qa/benchmark/p18_e12_framework.py",
            "started_utc": datetime.now(timezone.utc).isoformat(),
            "model": cfg["model"], "base_url": cfg["base_url"],
            "image": base.IMAGE, "image_id": image_id,
            "arms": list(arms_filter or ARMS), "cases": list(base.CASES),
            "blocks": blocks, "blocks_dir": "block = 0..blocks-1",
            "ordering": "per (block, case), rotate arms by (case_index + block) % len(arms)",
            "prompt": CLASSIFY_PROMPT,
            "framework_versions": _versions(),
        }, ensure_ascii=False, indent=2), encoding="utf-8")

    rows = 0
    try:
        with patch.object(model_runtime, "AsyncOpenAI", lambda **kw: Borrowed()):
            for block in range(blocks):
                for i, (key, values) in enumerate(base.CASES.items()):
                    expected, target = expected_from(values)
                    order = list(arms_filter or ARMS)
                    pos = (i + block) % len(order)
                    order = order[pos:] + order[:pos]
                    for arm in order:
                        if (block, key, arm) in done:
                            continue
                        row = await sample(block, key, values, expected, target, arm,
                                           cfg, image_id)
                        with output.open("a", encoding="utf-8") as f:
                            f.write(json.dumps(row, ensure_ascii=False) + "\n")
                        rows += 1
                        print(f"{block} {key} {arm} ok={row['ok']} "
                              f"ms={row['ms']:.1f} calls={row['calls']} "
                              f"tokens={row['tokens']} rpc={row['rpc_count']} "
                              f"{row.get('failure_reason', '')[:60]}", flush=True)
    finally:
        await client.close()
    print(f"wrote {rows} new rows; total {len(done) + rows} to {output}", flush=True)


def _versions():
    try:
        import importlib.metadata as md
        return {"langgraph": md.version("langgraph"),
                "openai": md.version("openai"),
                "python": sys.version.split()[0]}
    except Exception as exc:  # pragma: no cover
        return {"error": str(exc)}


async def sample(block, key, values, expected, target, arm, cfg, image_id):
    row = dict(
        experiment_id="E12", run_id=f"{block}-{key}-{arm}", block=block,
        case=key, arm=arm, boot="", ok=False, ms=0.0, calls=0, tokens=0,
        input_tokens=0, output_tokens=0, rpc_count=0, roles=0, instances=[],
        released=0, image_id=image_id, model=cfg["model"],
        start_time=datetime.now(timezone.utc).isoformat(),
        operator="Guest operators" if arm in ("fixed", "dynamic") else "host",
    )
    stats = []
    t0 = time.perf_counter()
    try:
        async with base.demo_guest(verify=True) as raw_be:
            be = CountedBackend(raw_be)
            field = "scheduler"
            boot, cat, refs = await base.setup(be, field, values)
            row["boot"] = boot
            be.calls = 0
            row["start_time"] = datetime.now(timezone.utc).isoformat()
            t0 = time.perf_counter()

            async def measured(**kw):
                reply = await generate(**kw)
                stats.append(reply)
                return reply

            if arm == "single":
                out = await run_single(be, refs, cfg, measured)
                status, queue = out["status"], out["queue"]
                row.update(out, roles=0, released=0)
            elif arm == "python_dag":
                out = await run_python_dag(be, refs, cfg, measured)
                status, queue = out["status"], out["queue"]
                row.update(out, roles=0, released=0)
            elif arm == "langgraph":
                out = await run_langgraph(be, refs, cfg, measured)
                status, queue = out["status"], out["queue"]
                row.update(out, roles=0, released=0)
            elif arm in ("fixed", "dynamic"):
                with (
                    patch.object(base.planner, "generate_with_runtime_model", measured),
                    patch.object(base.guest, "generate_with_runtime_model", measured),
                ):
                    if arm == "dynamic":
                        req = base.guest.parse_guest_task(base.GOALS[-1][1].format(field))
                        plan = await base.planner.plan_team(req, cfg, cat)
                    else:
                        plan = base.planner.TeamPlan(
                            field, ("triage", "count", "verify", "save"), False,
                        )
                    recording = {}
                    s = await base.execute(be, boot, cat, plan, cfg, recording)
                    compact = base.compact(s)
                    row.update(compact)
                    row["role_names"] = compact["roles"]
                    row["roles"] = len(compact["roles"])
                    row["instances"] = compact["instances"]
                    ids = [v["file_id"] for v in s["files"]]
                    status = [s["files"][ids.index(fid)]["status"] for fid in refs]
                    queue = [refs.index(ids[q]) for q in s["queue"]]
                    if not (not s["partial"] and len(s["files"]) == 3):
                        raise ValueError("incomplete team files")
                    if compact["released"] != len(compact["roles"]):
                        raise ValueError("instances not all released")
                    if compact["decision"] != ("accepted" if arm == "fixed" or key != "healthy" else "skipped"):
                        raise ValueError("unexpected delegation decision")
                    expected_roles = ("triage", "count", "verify", "save")
                    if arm == "dynamic":
                        row["planned_roles"] = list(plan.capabilities) if hasattr(plan, "capabilities") else None
                    row["expected_roles"] = list(expected_roles)
            else:
                raise ValueError(f"unknown arm {arm}")
            row.update(
                status=status, queue=queue, expected=expected,
                target_queue=target,
                ok=(status == expected and queue == target),
                failure_reason="" if (status == expected and queue == target) else "wrong_output",
            )
    except Exception as exc:
        row.update(
            ok=False,
            failure_reason=f"{type(exc).__name__}: {str(exc)[:180]}",
        )
    ms = round((time.perf_counter() - t0) * 1000.0, 3)
    u = usage(stats)
    row.update(ms=ms, duration_ms=ms, **u, rpc_count=be.calls if "be" in locals() else row.get("rpc_count", 0))
    return row


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--blocks", type=int, default=5)
    ap.add_argument("--output", type=Path, required=True)
    ap.add_argument("--arms", default=",".join(ARMS),
                    help="comma-separated subset of arms for pilot/smoke")
    args = ap.parse_args()
    arms = tuple(a.strip() for a in args.arms.split(",") if a.strip())
    for a in arms:
        if a not in ARMS:
            raise SystemExit(f"unknown arm {a}")
    asyncio.run(smoke(args.blocks, args.output, arms))


if __name__ == "__main__":
    main()
