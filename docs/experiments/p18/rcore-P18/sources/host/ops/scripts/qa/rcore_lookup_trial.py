"""Read-only contracts, invoices and logistics lookup against a disposable Guest."""

import asyncio
import time
from unittest.mock import patch
import rcore_eval as base
from rcore_eval import planner, guest, generate, clock
from app.ai_engine import model_runtime

CASES = {
    "contract": (
        "lease73",
        ["lease73 amendment", "lease37 renewal", "lease73 signed"],
        [0, 2],
    ),
    "invoice": (
        "invoice84",
        ["invoice83 pending", "invoice84 paid", "invoice85 paid"],
        [1],
    ),
    "shipment": (
        "parcel63",
        ["parcel62 sent", "parcel64 delivered", "parcel65 lost"],
        [],
    ),
}


async def run(path, cfg, key, block):
    field, docs, hits = CASES[key]
    async with base.demo_guest(verify=True) as be:
        boot, cat, refs = await base.setup(be, "record", docs)
        row = dict(case=key, block=block, boot=boot, ok=False)
        usage = []

        async def measure(**kw):
            r = await generate(**kw)
            usage.append(r["tokens_used"])
            return r

        t = time.perf_counter()
        try:
            with (
                patch.object(planner, "generate_with_runtime_model", measure),
                patch.object(guest, "generate_with_runtime_model", measure),
            ):
                req = guest.parse_guest_task(f"帮我找出包含 {field} 的文件")
                plan = await planner.plan_team(req, cfg, cat)
                assert plan.field == field and plan.roles == ("search",)
                snap = await base.execute(be, boot, cat, plan, cfg, {})
                row.update(base.compact(snap))
                indices = sorted(refs.index(x["file_id"]) for x in snap["files"])
                row.update(hits=indices)
                assert (
                    not snap["partial"]
                    and indices == hits
                    and row["released"] == 1
                    and not snap.get("report")
                )
                for fid, doc in zip(refs, docs):
                    assert await base.read_file(be, fid) == "record=" + doc
                row.update(ok=True, unchanged=True)
        except Exception as exc:
            row.update(
                error=type(exc).__name__,
                reason=str(exc)[:120] if isinstance(exc, ValueError) else "",
            )
        base.record(path, **row, ms=clock(t), tokens=sum(usage), calls=len(usage))


async def main():
    path = base.ROOT / "output/rcore-plan/search.jsonl"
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
            for i in range(5):
                for key in CASES:
                    await run(path, cfg, key, i)


if __name__ == "__main__":
    asyncio.run(main())
