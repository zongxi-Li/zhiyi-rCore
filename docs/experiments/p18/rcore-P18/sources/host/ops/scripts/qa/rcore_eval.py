import asyncio
import sys
import os
import json
import time
import hashlib
import base64
from pathlib import Path
from unittest.mock import patch, AsyncMock

ROOT = Path(__file__).resolve().parents[3]
sys.path[:0] = [
    str(ROOT / p)
    for p in [
        "apps/agent",
        "apps/agentOS/src",
        "apps/agentOS",
        "ops/scripts/infra/windows/native",
        ".",
    ]
]
from app.config import settings  # noqa: E402
from app.tools import guest_patrol as guest, team_planner as planner  # noqa: E402
from app.tools.patrol_guest import demo_guest  # noqa: E402
from app.ai_engine.model_runtime import generate_with_runtime_model as generate  # noqa: E402

IMAGE = "rcore-oscode-guest:p1417"
settings.RCORE_VERIFY_DEMO_IMAGE = IMAGE


def config():
    from native_runtime import credentials

    home = Path(os.environ["LOCALAPPDATA"]) / "ZhiyiNative/default"
    return dict(
        model="deepseek-flash",
        api_key=credentials(home)["deepseek"],
        base_url="https://api.deepseek.com",
    )


GOALS = [
    ("find", "帮我找出包含 {} 的文件", "search"),
    ("check", "看看 {} 相关记录有没有异常", "search audit"),
    ("count", "统计 {} 文件里有多少条告警", "search audit summary"),
    ("save", "请检查 {} 的告警，汇总数量并保存报告", "search audit summary writer"),
    ("triage", "对 {} 告警进行分诊，列出待处理队列", "search audit triage"),
    (
        "mission",
        "对 {} 告警分诊并汇总，按需委派核验，保存处理建议报告",
        "search audit triage summary writer",
    ),
]
FIELDS = "scheduler disk cache queue login payment billing cpu memory storage".split()


def record(path, **r):
    with path.open("a", encoding="utf8") as f:
        print(json.dumps(r, ensure_ascii=False), file=f, flush=True)
    print(path.name, r.get("case"), r.get("ok"), flush=True)


async def assembly(out):
    cfg = config()
    async with demo_guest(verify=True) as be:
        boot = (await be.call("system.ping"))["boot_id"]
        catalog = await planner.discover_team(be, boot)
    sem = asyncio.Semaphore(4)

    async def one(key, fmt, roles, field):
        async with sem:
            goal = fmt.format(field)
            r = dict(
                case=key,
                field=field,
                goal=goal,
                expected=roles,
                boot=boot,
                model=cfg["model"],
                ok=False,
            )
            t = time.perf_counter()
            try:
                request = guest.parse_guest_task(goal)
                plan = await planner.plan_team(request, cfg, catalog)
                actual = " ".join(plan.roles)
                r.update(
                    actual=actual,
                    selected=plan.field,
                    ok=actual == roles and plan.field == field,
                )
            except Exception as e:
                r.update(
                    error=type(e).__name__,
                    detail=str(e)[:120] if isinstance(e, ValueError) else "",
                )
            record(out, **r, ms=round(1000 * (time.perf_counter() - t), 2))

    await asyncio.gather(*(one(*g, f) for f in FIELDS for g in GOALS))


async def setup(be, field, values):
    boot = (await be.call("system.ping"))["boot_id"]
    catalog = await planner.discover_team(be, boot)
    refs = []
    for i, value in enumerate(values):
        fid = (await be.call("file.create", {"name": f"src{i}"}, side_effect=True))[
            "result"
        ]["file_id"]
        await be.call(
            "file.write_text",
            dict(file_id=fid, content=field + "=" + value),
            side_effect=True,
        )
        refs.append(fid)
    return boot, catalog, refs


async def execute(be, boot, catalog, plan, cfg, recording):
    def capture(event, payload):
        if event in ("team", "report", "result"):
            recording[event] = payload

    runner = guest.Patrol(be, plan, cfg, capture)
    await runner.run(boot, catalog)
    return recording["report" if plan.result == "report" else "result"]


def compact(s):
    m = s["members"]
    return dict(
        team=s["team"],
        roles=[x["role"] for x in m],
        instances=[x["instance"] for x in m],
        released=sum(bool(x["released"]) for x in m),
        files=len(s["files"]),
        summary=s.get("summary"),
        decision=(s.get("delegation") or {}).get("decision"),
        retry=s.get("retried"),
        digest=hashlib.sha256(s.get("body", "").encode()).hexdigest(),
    )


def clock(start):
    return round((time.perf_counter() - start) * 1000, 3)


async def load(out):
    for b in range(3):
        async with demo_guest(verify=True) as be:
            field = "scheduler"
            boot = (await be.call("system.ping"))["boot_id"]
            catalog = await planner.discover_team(be, boot)
            seen = set()
            count = 0
            for n in (1, 2, 3):
                fid = (
                    await be.call("file.create", {"name": f"rec{n}"}, side_effect=True)
                )["result"]["file_id"]
                await be.call(
                    "file.write_text",
                    dict(
                        file_id=fid,
                        content=field + "=" + ["ready", "alert", "missing"][n - 1],
                    ),
                    side_effect=True,
                )
                for rep in range(4):
                    for k in range(3):
                        capability = ["find", "count", "verify"][(k + rep + b) % 3]
                        plan = planner.TeamPlan(field, (capability,), False)
                        start = time.perf_counter()
                        try:
                            with patch.object(
                                guest, "decide", AsyncMock(return_value=field)
                            ):
                                state = await execute(be, boot, catalog, plan, {}, {})
                            values = compact(state)
                            ids = values["instances"]
                            ok = (
                                values["files"] == n
                                and values["roles"] == list(plan.roles)
                                and len(set(ids)) == len(ids) == values["released"]
                                and seen.isdisjoint(ids)
                            )
                            seen.update(ids)
                            count += 1
                            record(
                                out,
                                case=capability,
                                block=b,
                                n=n,
                                rep=rep,
                                boot=boot,
                                index=count,
                                ms=clock(start),
                                ok=ok,
                                **values,
                            )
                        except Exception as exc:
                            record(
                                out,
                                case=capability,
                                block=b,
                                n=n,
                                rep=rep,
                                boot=boot,
                                ms=clock(start),
                                ok=False,
                                error=type(exc).__name__,
                                reason=str(exc)[:130],
                            )
                            raise


async def fault_run(image, budget):
    settings.RCORE_VERIFY_DEMO_IMAGE = image
    async with demo_guest(verify=True) as be:
        boot, cat, _ = await setup(be, "scheduler", ["missing", "ready", "alert"])
        plan = planner.TeamPlan("scheduler", ("triage", "count", "save"), False, budget)
        recording = {}
        start = time.perf_counter()
        with patch.object(guest, "decide", AsyncMock(return_value="scheduler")):
            try:
                s = await execute(be, boot, cat, plan, {}, recording)
            except Exception:
                s = recording.get("team", {})
                if budget != 6 or s.get("state") != "failed" or "report" in recording:
                    raise
        v = compact(s)
        assert v["released"] == len(v["roles"])
        if budget == 6:
            assert "writer" not in v["roles"] and any(
                m["exit_code"] < 0 for m in s["members"]
            )
        else:
            assert (
                s["summary"] == {"alert": 1, "ready": 1, "unknown": 1}
                and v["roles"][-1] == "writer"
            )
            assert bool(v["retry"]) == (image != IMAGE)
        return dict(**v, boot=boot, ms=clock(start))


async def recovery(out):
    for b in range(6):
        for arm in ["local", "restart"] if b % 2 == 0 else ["restart", "local"]:
            t = time.perf_counter()
            runs = []
            try:
                runs.append(
                    await fault_run(IMAGE + "-fault", 7 if arm == "local" else 6)
                )
                if arm == "restart":
                    runs.append(await fault_run(IMAGE, 7))
                record(out, case=arm, block=b, ok=True, total=clock(t), runs=runs)
            except Exception as e:
                record(
                    out,
                    case=arm,
                    block=b,
                    ok=False,
                    total=clock(t),
                    runs=runs,
                    error=type(e).__name__,
                    reason=str(e)[:120],
                )
                raise


CASES = {
    "healthy": ["ready"] * 3,
    "alert": ["alert", "ready", "ready"],
    "unknown": ["missing", "ready", "ready"],
    "mixed": ["missing", "ready", "alert"],
    "burst": ["alert"] * 3,
    "incomplete": ["missing", "missing", "alert"],
}


async def read_file(be, fid):
    r = (await be.call("file.read_content", dict(file_id=fid, offset=0, limit=480)))[
        "result"
    ]
    assert r["eof"]
    return base64.b64decode(r["content_b64"], validate=True).decode()


async def real(out, control=False):
    from app.ai_engine import model_runtime

    cfg = config()
    client = model_runtime.AsyncOpenAI(
        api_key=cfg["api_key"], base_url=cfg["base_url"], timeout=18, max_retries=1
    )

    # Keep the transport alive across arms. No generated answer is cached.
    class Borrowed:
        chat = client.chat

        async def close(self):
            pass

    try:
        with patch.object(model_runtime, "AsyncOpenAI", lambda **kw: Borrowed()):
            for block in range(int(sys.argv[2]) if len(sys.argv) > 2 else 5):
                for i, (key, values) in enumerate(CASES.items()):
                    for j in range(1 if control else 3):
                        async with demo_guest(verify=True) as be:
                            field = "scheduler"
                            boot, cat, refs = await setup(be, field, values)
                            expected = [
                                "unknown" if x == "missing" else x for x in values
                            ]
                            arm = (
                                "single"
                                if control
                                else ["single", "fixed", "dynamic"][(j + i + block) % 3]
                            )
                            stats = []

                            async def measured(**kw):
                                reply = await generate(**kw)
                                stats.append((reply["model"], reply["tokens_used"]))
                                return reply

                            d = dict(
                                case=key, block=block, arm=arm, boot=boot, ok=False
                            )
                            start = time.perf_counter()
                            try:
                                if arm == "single":
                                    src = [await read_file(be, fid) for fid in refs]
                                    prompt = '按输入顺序分类 scheduler，ready 为 ready，alert 为 alert，其他为 unknown。输出 JSON 对象，status 为三个状态数组，queue 为先 alert 后 unknown 的零基索引数组，组内保持输入顺序。status 必须为长度为 3 的字符串数组，不得按类别分组。例如输入 alert,missing,ready 则返回 {"status":["alert","unknown","ready"],"queue":[0,1]}。只输出 JSON。'
                                    if control:
                                        prompt = (
                                            prompt.split("例如输入")[0]
                                            + "只输出 JSON。"
                                        )
                                    reply = await measured(
                                        text=json.dumps(src),
                                        context=[dict(role="system", content=prompt)],
                                        **cfg,
                                    )
                                    ans = json.loads(reply["text"])
                                    status, queue = ans["status"], ans["queue"]
                                    if not (
                                        isinstance(status, list)
                                        and len(status) == 3
                                        and all(
                                            s in ("ready", "alert", "unknown")
                                            for s in status
                                        )
                                        and isinstance(queue, list)
                                        and all(
                                            type(i) is int and 0 <= i < 3 for i in queue
                                        )
                                    ):
                                        raise ValueError("schema")
                                    body = json.dumps(
                                        dict(status=status, queue=queue),
                                        separators=(",", ":"),
                                    )
                                    fid = (
                                        await be.call(
                                            "file.create",
                                            dict(name="solo"),
                                            side_effect=True,
                                        )
                                    )["result"]["file_id"]
                                    await be.call(
                                        "file.write_text",
                                        dict(file_id=fid, content=body),
                                        side_effect=True,
                                    )
                                    assert await read_file(be, fid) == body
                                else:
                                    with (
                                        patch.object(
                                            planner,
                                            "generate_with_runtime_model",
                                            measured,
                                        ),
                                        patch.object(
                                            guest,
                                            "generate_with_runtime_model",
                                            measured,
                                        ),
                                    ):
                                        if arm == "dynamic":
                                            req = guest.parse_guest_task(
                                                GOALS[-1][1].format(field)
                                            )
                                            plan = await planner.plan_team(
                                                req, cfg, cat
                                            )
                                        else:
                                            plan = planner.TeamPlan(
                                                field,
                                                ("triage", "count", "verify", "save"),
                                                False,
                                            )
                                        s = await execute(be, boot, cat, plan, cfg, {})
                                    d.update(compact(s))
                                    assert not s["partial"] and len(s["files"]) == 3
                                    ids = [v["file_id"] for v in s["files"]]
                                    status = [
                                        s["files"][ids.index(fid)]["status"]
                                        for fid in refs
                                    ]
                                    queue = [refs.index(ids[q]) for q in s["queue"]]
                                    assert d["released"] == len(d["roles"])
                                    assert d["decision"] == (
                                        "accepted"
                                        if arm == "fixed" or key != "healthy"
                                        else "skipped"
                                    )
                                target = [
                                    idx
                                    for name in ("alert", "unknown")
                                    for idx, s in enumerate(expected)
                                    if s == name
                                ]
                                d.update(
                                    status=status,
                                    queue=queue,
                                    ok=(status == expected and queue == target),
                                )
                            except Exception as exc:
                                d.update(
                                    error=type(exc).__name__,
                                    detail=str(exc)[:110]
                                    if isinstance(exc, ValueError)
                                    else "",
                                )
                            record(
                                out,
                                **d,
                                ms=clock(start),
                                calls=len(stats),
                                tokens=sum(v for _, v in stats),
                                models=sorted({m for m, _ in stats}),
                            )
    finally:
        await client.close()


async def stress(out):
    from adapters.kernel import KernelAdapterError

    async with demo_guest(verify=True) as be:
        boot = (await be.call("system.ping"))["boot_id"]
        args = dict(boot_id=boot, result="files")
        for b in range(5):
            for size in (2, 4, 8):
                r = (await be.call("team.start", args, side_effect=True))["result"]
                times = []
                assert r["state"] == "running"
                for _ in range(size - 1):
                    start = time.perf_counter()
                    try:
                        await be.call("team.start", args, side_effect=True)
                    except KernelAdapterError as e:
                        if e.code != "TEAM_BUSY":
                            raise
                        times.append(clock(start))
                    else:
                        raise AssertionError("duplicate team admitted")
                runner = guest.Patrol(
                    be,
                    planner.TeamPlan("scheduler", ("find",), False),
                    {},
                    lambda *a: None,
                )
                runner.boot = boot
                state = await asyncio.wait_for(runner.stop("team", r["team"]), 10)
                assert state["team"] == r["team"] and state["state"] == "cancelled"
                record(
                    out,
                    case="busy",
                    boot=boot,
                    block=b,
                    team=r["team"],
                    size=size,
                    busy_ms=times,
                    ok=True,
                )
        boot2, cat, refs = await setup(be, "scheduler", ["ready"])
        with patch.object(guest, "decide", AsyncMock(return_value="scheduler")):
            v = compact(
                await execute(
                    be,
                    boot,
                    cat,
                    planner.TeamPlan("scheduler", ("find",), False),
                    {},
                    {},
                )
            )
        assert v["files"] == v["released"] == 1 and boot2 == boot
        record(out, case="after", boot=boot, ok=True, **v)


async def faults(out):
    for variant, budget in [
        ("-fault", 6),
        ("-disagree", 7),
        ("", 5),
        ("-minimal", 7),
        ("-readonly", 7),
    ]:
        settings.RCORE_VERIFY_DEMO_IMAGE = IMAGE + variant
        for b in range(4):
            async with demo_guest(verify=True) as be:
                boot, cat, _ = await setup(
                    be, "scheduler", ["missing", "ready", "alert"]
                )
                for i in range(5):
                    trace = {}
                    plan = planner.TeamPlan(
                        "scheduler", ("triage", "count", "save"), False, budget
                    )
                    t = time.perf_counter()
                    try:
                        with patch.object(
                            guest, "decide", AsyncMock(return_value="scheduler")
                        ):
                            await execute(be, boot, cat, plan, {}, trace)
                    except ValueError as exc:
                        state = trace.get("team", {})
                        members = state.get("members", [])
                        error = state.get("errno")
                        if variant == "-fault":
                            ok = state.get("state") == "failed" and any(
                                v["role"] == "summary" and v["exit_code"] < 0
                                for v in members
                            )
                        elif variant == "-disagree":
                            ok = error == -74 and state.get("state") == "failed"
                        elif budget == 5:
                            ok = state.get("delegation", {}).get("decision") == "denied"
                        else:
                            ok = not state and (
                                "未安装" in str(exc)
                                or "缺少" in str(exc)
                                or "未注册" in str(exc)
                            )
                        ok = (
                            ok
                            and not state.get("report")
                            and all(
                                v["released"] and v["role"] != "writer" for v in members
                            )
                        )
                        record(
                            out,
                            case=variant or "budget",
                            block=b,
                            rep=i,
                            boot=boot,
                            ok=ok,
                            errno=error,
                            reason=str(exc)[:100],
                            members=len(members),
                            released=sum(v["released"] for v in members),
                            ms=clock(t),
                        )
                        if not ok:
                            raise
                    else:
                        raise AssertionError("unexpected report")


async def pooled(out):
    from app.ai_engine import model_runtime

    cfg = config()
    async with model_runtime.AsyncOpenAI(
        api_key=cfg["api_key"], base_url=cfg["base_url"], timeout=18, max_retries=1
    ) as shared:

        class Transport:
            chat = shared.chat

            async def close(self):
                pass

        with patch.object(model_runtime, "AsyncOpenAI", lambda **kw: Transport()):
            await assembly(out)


if __name__ == "__main__":
    actions = {"e7": assembly, "e11": load, "e9": recovery, "e12": real}
    actions["e7pool"] = pooled
    actions.update(stress=stress, faults=faults)
    actions["noexample"] = lambda path: real(path, True)
    target = ROOT / "output/rcore-E7-12" / f"{sys.argv[1]}.jsonl"
    target.parent.mkdir(exist_ok=True, parents=True)
    if target.exists():
        raise SystemExit("choose a fresh output path")
    asyncio.run(actions[sys.argv[1]](target))
