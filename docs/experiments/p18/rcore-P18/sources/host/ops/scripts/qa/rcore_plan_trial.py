"""Paired live DeepSeek + isolated Guest runs. No answer reuse."""

import asyncio
import sys
import time
from unittest.mock import patch
import rcore_eval as base
from rcore_eval import planner, guest, clock, generate
from app.ai_engine import model_runtime


def cases():
    for key, values in base.CASES.items():
        yield (
            key,
            "scheduler",
            base.GOALS[-1][1].format("scheduler"),
            values,
            ["unknown" if v == "missing" else v for v in values],
        )
    for project, items, status in [
        (
            "atlas",
            ["- [x] build\n- [ ] deploy", "- [X] review", "notes"],
            ["pending", "done", "unknown"],
        ),
        (
            "stock",
            ["- [ ] count bins", "- [ ] check expiry", "- [x] sign"],
            ["pending", "pending", "done"],
        ),
        (
            "onboard",
            ["- [x] account", "- [X] badge", "- [x] orientation"],
            ["done"] * 3,
        ),
    ]:
        yield (
            project,
            project,
            f"汇总 {project} 项目任务清单，交叉核验并保存报告",
            ["project\n" + v for v in items],
            status,
        )


async def run_one(path, cfg, case, block, arm):
    name, field, goal, values, expected = case
    async with base.demo_guest(verify=True) as be:
        boot, cat, refs = await base.setup(be, field, values)
        req = guest.parse_guest_task(goal)
        stats = []

        async def measure(**kw):
            t = time.perf_counter()
            result = await generate(**kw)
            stats.append(
                dict(ms=clock(t), tokens=result["tokens_used"], model=result["model"])
            )
            return result

        row = dict(case=name, block=block, arm=arm, boot=boot, ok=False, usage=stats)
        start = time.perf_counter()
        try:
            selector = planner._determinate_plan if arm == "local" else lambda *a: None
            with (
                patch.object(planner, "_determinate_plan", selector),
                patch.object(planner, "generate_with_runtime_model", measure),
                patch.object(guest, "generate_with_runtime_model", measure),
            ):
                plan = await planner.plan_team(req, cfg, cat)
                row.update(
                    plan_ms=clock(start),
                    plan_calls=len(stats),
                    caps=plan.capabilities,
                    field=plan.field,
                )
                snap = await base.execute(be, boot, cat, plan, cfg, {})
                row.update(base.compact(snap))
                ids = [v["file_id"] for v in snap["files"]]
                verdict = [snap["files"][ids.index(fid)]["status"] for fid in refs]
                assert (
                    plan.field == field
                    and not snap["partial"]
                    and len(ids) == 3
                    and verdict == expected
                )
                assert row["released"] == len(row["roles"]) and snap["body"]
                if field == "scheduler":
                    queue = [refs.index(ids[q]) for q in snap["queue"]]
                    assert queue == [
                        i
                        for v in ["alert", "unknown"]
                        for i, x in enumerate(expected)
                        if x == v
                    ]
                    assert row["decision"] == ("accepted" if queue else "skipped")
                    row.update(queue=queue)
                else:
                    assert plan.checklist and "counter" in row["roles"]
                    assert row["summary"] == {
                        v: expected.count(v) for v in ("pending", "done", "unknown")
                    }
                row.update(ok=True, status=verdict)
        except Exception as exc:
            row.update(
                error=type(exc).__name__,
                reason=str(exc)[:110] if isinstance(exc, ValueError) else "",
            )
        base.record(
            path, **row, ms=clock(start), tokens=sum(x["tokens"] for x in stats)
        )


async def main(tag):
    path = base.ROOT / "output/rcore-plan" / (tag + ".jsonl")
    path.parent.mkdir(exist_ok=True, parents=True)
    path.touch(exist_ok=False)
    cfg = base.config()
    async with model_runtime.AsyncOpenAI(
        api_key=cfg["api_key"], base_url=cfg["base_url"], timeout=18, max_retries=1
    ) as client:

        class Borrowed:
            chat = client.chat

            async def close(self):
                pass

        with patch.object(model_runtime, "AsyncOpenAI", lambda **kw: Borrowed()):
            for block in range(5):
                for i, case in enumerate(cases()):
                    if (tag == "alerts") != (i < 6):
                        continue
                    for j in range(2):
                        await run_one(
                            path,
                            cfg,
                            case,
                            block,
                            ["original", "local"][(block + i + j) % 2],
                        )


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1] not in ("alerts", "checklist"):
        raise SystemExit("choose alerts or checklist")
    asyncio.run(main(sys.argv[1]))
