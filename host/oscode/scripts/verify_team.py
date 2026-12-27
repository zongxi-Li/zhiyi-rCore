"""QEMU team acceptance. Only model responses are scripted unless --live is used."""
import argparse
import base64
import re
import asyncio
import json
import os
import sys
from pathlib import Path

import httpx
from openai import AsyncOpenAI

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "host"))
from adapters.kernel.protocols import KernelAdapterError
from adapters.kernel.rcore_backend import RCoreBackend
from adapters.kernel.rcore_serial import QemuSerialTcpClient
from adapters.kernel.tool_provider import RCoreKernelToolProvider
from standalone.guest_process import guest_endpoint
from standalone.model import ChatInput, Decision, Model, build_chat_routes, local_team_model, make_model, read_model_settings
from standalone.server import seed_search_demo


async def verify(port, live, expect_retry, local_port=None):
    backend = RCoreBackend(lambda: QemuSerialTcpClient(port=port))
    seen = []
    audit_ready = asyncio.Event()
    mode = "normal"

    async def respond(request):
        msgs = json.loads(request.content)["messages"]
        assert all(secret not in str(msgs) for secret in ("PRIVATE", "alpha", "beta"))
        query = json.loads(msgs[-1]["content"])
        role = query["role"]
        check = "告警" in query["goal"]
        if role == "report":
            value = {"result": "report"}
        elif role == "planner":
            value = {"result": "summary" if "汇总" in query["goal"] else "alerts" if check else "files"}
        elif role == "audit":
            audit_ready.set()
            value = {"field": "scheduler"}
        else:
            assert role == "search"
            if check:
                await asyncio.wait_for(audit_ready.wait(), 5)
                await asyncio.sleep(.1)
            value = {"keyword": "scheduler"}
        if mode == "escalate" and role == "planner":
            value = {"result": "report"}
        if mode == "bad" and role == "search":
            value = {"write": "unapproved"}
        if mode == "block" and role != "planner":
            await asyncio.sleep(60)
        seen.append(role)
        return httpx.Response(200, json={
            "id": "mock", "model": "mock", "created": 1, "object": "chat.completion",
            "choices": [{"index": 0, "finish_reason": "stop",
                         "message": {"role": "assistant", "content": json.dumps(value)}}],
        })

    if local_port is not None:
        model = local_team_model(local_port)
        live = True
    elif live:
        config = Path(os.environ.get("LOCALAPPDATA", Path.home()/".config"))/"rCore OScode"/"model.env"
        model = make_model(read_model_settings(config))
        if model is None:
            raise RuntimeError("OScode 模型未配置")
    else:
        model = Model(AsyncOpenAI(api_key="mock", base_url="http://127.0.0.1/v1",
                      http_client=httpx.AsyncClient(transport=httpx.MockTransport(respond))), "mock")
    router = build_chat_routes(model, RCoreKernelToolProvider(backend))
    chat, approve = [next(r.endpoint for r in router.routes if r.name == name)
                     for name in ("chat", "resolve")]

    async def ask(goal="检查 scheduler 相关文件中的告警", allow=True, save=False):
        prefix = "/team-save " if save else "/team "
        response = await chat(ChatInput(messages=[{"role": "user", "content": prefix + goal}]))
        events = []
        async for line in response.body_iterator:
            event = json.loads(line.removeprefix("data: "))
            events.append(event)
            if event["type"] == "approval":
                await approve(event["id"], Decision(allow=allow))
        snapshots = [event["snapshot"] for event in events if event["type"] == "team"]
        if not allow:
            assert not snapshots
        if events[-1]["type"] == "done" and allow:
            assert snapshots and snapshots[-1]["state"] == "completed"
            assert all(x["boot"] == backend.boot_id and x["team"] == snapshots[0]["team"] for x in snapshots)
            assert all(a != b for a, b in zip(snapshots, snapshots[1:]))
            assert all(m["released"] for m in snapshots[-1]["members"])
            assert all("files" not in x and "PRIVATE" not in str(x) for x in snapshots)
            if save:
                assert snapshots[-1]["report"]["file_id"] > 0
                assert bool(snapshots[-1]["retried"]) == expect_retry
                assert snapshots[-1]["summary"] == {"alert": 1, "ready": 1, "unknown": 0}
        return events

    async def rpc(op, **params):
        return (await backend.call("team." + op, {"boot_id": backend.boot_id, **params},
                                   side_effect=op != "poll"))["result"]

    async def reject(code, op, **params):
        try:
            await rpc(op, **params)
        except KernelAdapterError as exc:
            assert exc.code == code, (exc.code, code)
        else:
            raise AssertionError(op)

    async def poll(team, condition):
        for _ in range(40):
            r = await rpc("poll", team=team)
            if condition(r):
                return r
            await asyncio.sleep(.08)
        raise AssertionError(r)

    try:
        await asyncio.sleep(1)
        await backend.call("system.ping")
        await seed_search_demo(backend)
        assert (await ask(allow=False))[-2]["status"] == "cancelled" and not seen
        events = await ask()
        assert events[-1]["type"] == "done", events
        text = events[-2]["content"]
        print(text, flush=True)
        assert "IPC 消息 #" in text
        assert any("alpha" in line and "正常" in line for line in text.splitlines())
        assert any("beta" in line and "告警" in line for line in text.splitlines())
        assert "other" not in text and "PRIVATE" not in text
        members = [e["evidence"] for e in events if e.get("evidence", {}).get("state") == "released"]
        print(members, flush=True)
        for attr in ("pid", "instance", "domain_id"):
            assert len({m[attr] for m in members}) == 2
        assert all(m["exit_code"] == 0 for m in members)
        if not live:
            assert seen == ["planner", "audit", "search"], seen
        one = await ask("查找 scheduler 相关文件")
        assert one[-1]["type"] == "done" and "命中" in one[-2]["content"], one
        assert sum(e.get("evidence", {}).get("state") == "released" for e in one) == 1
        seen.clear()
        audit_ready.clear()
        events = await ask("检查 scheduler 相关文件并汇总告警数量")
        assert events[-1]["type"] == "done", events
        summary = events[-2]["content"]
        print(summary, flush=True)
        assert "告警 1，正常 1，无法判定 0" in summary
        records = [e for e in events if e.get("evidence", {}).get("state") == "released"]
        assert len(records) == 3 + int(expect_retry), records
        for key in ("domain_id", "instance"):
            assert len({r["evidence"][key] for r in records}) == len(records)
        assert [r["tool"] for r in records[:2]] == ["kernel.team.search", "kernel.team.audit"]
        assert all(r["tool"] == "kernel.team.summary" for r in records[2:])
        codes = [r["evidence"]["exit_code"] for r in records]
        assert codes == ([0, 0, -11, 0] if expect_retry else [0, 0, 0]), codes
        if expect_retry:
            assert "已从复核结果恢复" in summary
        if not live:
            assert seen == ["planner", "audit", "search"], seen
        seen.clear()
        audit_ready.clear()
        assert (await ask(allow=False, save=True))[-2]["status"] == "cancelled" and not seen
        saved = await ask("检查 scheduler 相关文件中的告警并保存报告", save=True)
        assert saved[-1]["type"] == "done", saved
        output = saved[-2]["content"]
        print(output, flush=True)
        match = re.search(r"(run-[0-9a-f]+\.txt)（文件 ID (\d+)）", output)
        assert match and match[2] == "4", output
        writer = [e for e in saved if e.get("tool") == "kernel.team.writer" and e["status"] == "completed"]
        assert len(writer) == 1 and writer[0]["evidence"]["exit_code"] == 0
        data = (await backend.call("file.read_content", {"file_id": int(match[2])}))["result"]
        report = base64.b64decode(data["content_b64"]).decode()
        print(report, flush=True)
        assert "alert=1 ready=1 unknown=0 partial=false" in report
        assert "alpha id=1 v2 ready" in report and "beta id=2 v2 alert" in report
        assert "PRIVATE" not in report and "other" not in report
        if live:
            print("PASS: configured model, four plans, released domains")
            return
        assert seen == ["report", "audit", "search"]
        mode = "escalate"
        assert (await ask())[-1]["type"] == "error"
        mode = "bad"
        assert (await ask())[-1]["type"] == "error"
        mode = "block"
        audit_ready.clear()
        task = asyncio.create_task(ask())
        await asyncio.wait_for(audit_ready.wait(), 8)
        task.cancel()
        try:
            await task
        except asyncio.CancelledError:
            pass
        else:
            raise AssertionError("disconnect did not cancel team")
        await reject("INVALID_PARAMS", "start", result="write")
        await reject("TEAM_STALE", "start", boot_id="0000000000000000", result="files")
        t = (await rpc("start", result="alerts"))["team"]
        await reject("TEAM_BUSY", "start", result="files")
        r = await poll(t, lambda x: all(m["requested"] for m in x["members"]))
        reply = dict(team=t, instance=r["members"][1]["instance"], step=1, action="field", value="scheduler")
        await reject("TEAM_STALE", "reply", **{**reply, "team": t + 1})
        await reject("TEAM_STALE", "reply", **{**reply, "step": 2})
        await reject("INVALID_PARAMS", "reply", **{**reply, "action": "keyword"})
        await rpc("reply", **reply)
        await reject("TEAM_STALE", "reply", **reply)
        await rpc("cancel", team=t)
        r = await poll(t, lambda x: x["state"] == "cancelled")
        assert all(m["released"] for m in r["members"])
        mode = "normal"
        assert (await ask())[-1]["type"] == "done"
        async def audit_files(word, collision=False):
            current = (await rpc("start", result="report" if collision else "summary"))["team"]
            if collision:
                target = await backend.call("file.create", {"name": f"run-{current:x}.txt"}, side_effect=True)
                file_id = target["result"]["file_id"]
                await backend.call("file.write_text", {"file_id": file_id, "content": "preserve me"},
                                   side_effect=True)
            r = await poll(current, lambda x: all(m["requested"] for m in x["members"]))
            assert len(r["members"]) == 2
            for m in r["members"]:
                action = "keyword" if m["role"] == "search" else "field"
                await rpc("reply", team=current, instance=m["instance"], step=1,
                          action=action, value=word)
            r = await poll(current, lambda x: x["state"] != "running")
            if collision:
                assert r["state"] == "failed" and r["errno"] == -17 and "report" not in r, r
                assert all(m["released"] for m in r["members"])
                check = (await backend.call("file.read_content", {"file_id": file_id}))["result"]
                assert base64.b64decode(check["content_b64"]) == b"preserve me"
                return r
            assert len(r["members"]) == 3 + int(expect_retry), r
            assert bool(r["retried"]) == expect_retry
            assert r["state"] == "completed" and r["message_id"] > 0 and all(m["released"] for m in r["members"]), r
            return r

        await audit_files("scheduler", collision=True)
        empty = await audit_files("absent")
        assert empty["files"] == [] and empty["summary"] == {"alert": 0, "ready": 0, "unknown": 0}
        for i in range(3):
            created = await backend.call("file.create", {"name": f"extra{i}"}, side_effect=True)
            await backend.call("file.write_text", {"file_id": created["result"]["file_id"],
                               "content": "scheduler=ready " + "x" * 130}, side_effect=True)
        partial = await audit_files("scheduler")
        assert partial["partial"] and len(partial["files"]) == 4, partial
        assert [f["status"] for f in partial["files"]] == ["ready", "alert", "unknown", "unknown"]
        assert partial["summary"] == {"alert": 1, "ready": 1, "unknown": 2}
        print("PASS: one/two/three/four agents, collision, report readback, summary, partial, empty, concurrent inference, reverse order, denial, stale replies, cancel and reuse")
    finally:
        await backend.close()
        await model.client.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    service = parser.add_mutually_exclusive_group()
    service.add_argument("--live", action="store_true")
    service.add_argument("--local-model-port", type=int, help="discover a single local model by loopback port")
    parser.add_argument("--image", default="rcore-oscode-guest:team4")
    parser.add_argument("--expect-retry", action="store_true", help="require the separate team-fault-test image")
    args = parser.parse_args()
    with guest_endpoint(None, args.image, Path("unused")) as port:
        asyncio.run(verify(port, args.live, args.expect_retry, args.local_model_port))
