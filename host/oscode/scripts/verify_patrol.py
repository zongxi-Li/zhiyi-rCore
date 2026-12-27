"""Acceptance for event-triggered teams in an isolated, real QEMU Guest."""
import argparse
import asyncio
import base64
import json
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
from standalone.model import ChatInput, Decision, Model, build_chat_routes, local_team_model
from standalone.server import seed_search_demo


async def verify(port, local_port, check_expiry):
    backend = RCoreBackend(lambda: QemuSerialTcpClient(port=port))
    seen = []

    async def respond(request):
        msgs = json.loads(request.content)["messages"]
        assert not any(x in str(msgs) for x in ("probe-", "alpha", "PRIVATE", "beta"))
        role = json.loads(msgs[-1]["content"])["role"]
        seen.append(role)
        decision = {"report": {"result": "report"}, "audit": {"field": "scheduler"},
                    "search": {"keyword": "scheduler"}}[role]
        return httpx.Response(200, json={
            "id": "mock", "model": "mock", "created": 1, "object": "chat.completion",
            "choices": [{"index": 0, "finish_reason": "stop",
                         "message": {"role": "assistant", "content": json.dumps(decision)}}],
        })

    model = local_team_model(local_port) if local_port else Model(AsyncOpenAI(
        api_key="mock", base_url="http://127.0.0.1/v1",
        http_client=httpx.AsyncClient(transport=httpx.MockTransport(respond))), "mock")
    router = build_chat_routes(model, RCoreKernelToolProvider(backend), p12_demo=True)
    chat, approve = [next(r.endpoint for r in router.routes if r.name == name) for name in ("chat", "resolve")]

    async def rpc(op, **args):
        return (await backend.call(op, {"boot_id": backend.boot_id, **args},
                                   side_effect=not op.endswith(".poll")))["result"]

    async def reject(code, op, **args):
        try:
            await rpc(op, **args)
        except KernelAdapterError as exc:
            assert exc.code == code, (exc.code, code)
        else:
            raise AssertionError(op)

    async def wait(handle, condition):
        for _ in range(50):
            state = await rpc("patrol.poll", patrol=handle)
            if condition(state):
                return state
            await asyncio.sleep(.1)
        raise AssertionError(state)

    async def events(prompt, allow=True):
        response = await chat(ChatInput(messages=[{"role": "user", "content": prompt}]))
        result = []
        async for line in response.body_iterator:
            event = json.loads(line.removeprefix("data: "))
            result.append(event)
            if event["type"] == "approval":
                await approve(event["id"], Decision(allow=allow))
            if event["type"] == "patrol" and prompt.startswith("/team-watch "):
                await response.body_iterator.aclose()
                break
        return result

    try:
        await asyncio.sleep(1)
        await backend.call("system.ping")
        await seed_search_demo(backend)
        prompt = "/team-watch-demo 演示 scheduler 告警巡检并保存报告"
        denied = await events(prompt, False)
        assert not seen and denied[-2]["status"] == "cancelled"
        result = await events(prompt)
        assert result[-1]["type"] == "done", result[-2:]
        assert sum(e["type"] == "approval" for e in result) == 1
        if not local_port:
            assert sorted(seen) == ["audit", "audit", "report", "search", "search"]
        states = [e["snapshot"] for e in result if e["type"] == "patrol"]
        assert len({s["pid"] for s in states}) == 1
        assert [s["version"] for s in states[:-1]] == list(range(2, 8))
        assert [s["version"] for s in states if s["state"] == "triggered"] == [4, 7]
        assert states[-1]["reaped"] and states[-1]["claimed"] == 2
        teams = [e["snapshot"] for e in result if e["type"] == "team" and e["snapshot"]["state"] == "completed"]
        assert len(teams) == 2 and teams[0]["team"] != teams[1]["team"]
        assert len({m["instance"] for t in teams for m in t["members"]}) == 8
        assert teams[0]["report"]["file_id"] != teams[1]["report"]["file_id"]
        for team, version in zip(teams, (4, 7)):
            assert team["message_id"] and all(m["released"] for m in team["members"])
            assert team["summary"] == {"alert": 1, "ready": 0, "unknown": 0}
            data = (await backend.call("file.read_content", {"file_id": team["report"]["file_id"]}))["result"]
            body = base64.b64decode(data["content_b64"]).decode()
            assert f"id={states[0]['file_id']} v{version} alert" in body and "beta" not in body
            print(team["report"]["name"], body.strip().splitlines()[-1], flush=True)

        # Disconnect a real, non-synthetic watch. No updates or new reports.
        closed = await events("/team-watch beta scheduler")
        old = closed[-1]["snapshot"]
        assert old["status"] == "alert" and old["state"] == "waiting"
        assert (await wait(old["patrol"], lambda s: s["reaped"]))["claimed"] == 0
        p = await rpc("patrol.start", name="alpha", field="scheduler")
        handle = p["patrol"]
        await reject("PATROL_STALE", "patrol.cancel", patrol=old["patrol"])
        await reject("PATROL_BUSY", "patrol.start", name="beta", field="scheduler")
        await wait(handle, lambda s: s["status"] == "ready")

        async def change(value):
            write = await backend.call("file.write_text", {
                "file_id": p["file_id"], "content": "scheduler=" + value,
            }, side_effect=True)
            return await wait(handle, lambda s: s["version"] == write["result"]["version"])

        alarm = await change("alert")
        assert alarm["state"] == "triggered"
        assert (await change("ready"))["state"] == "waiting"
        await reject("PATROL_STALE", "team.start", patrol=handle, version=alarm["version"], result="report")
        alarm = await change("alert")
        binding = dict(patrol=handle, version=alarm["version"], result="report")
        team = await rpc("team.start", **binding)
        for _ in range(40):
            if team["members"][0]["requested"]:
                break
            await asyncio.sleep(.1)
            team = await rpc("team.poll", team=team["team"])
        await reject("INVALID_PARAMS", "team.reply", team=team["team"], instance=team["members"][0]["instance"],
                     step=1, action="keyword", value="other")
        await rpc("team.cancel", team=team["team"])
        for _ in range(40):
            team = await rpc("team.poll", team=team["team"])
            if team["state"] == "cancelled":
                break
            await asyncio.sleep(.1)
        assert all(m["released"] for m in team["members"])
        await reject("PATROL_STALE", "team.start", **binding)
        assert (await change("alert"))["state"] == "waiting"
        assert (await change("ready"))["state"] == "waiting"
        assert (await change("alert " + "x" * 80))["status"] == "unknown"
        await rpc("patrol.cancel", patrol=handle)
        await wait(handle, lambda s: s["reaped"])
        if check_expiry:
            idle = await rpc("patrol.start", name="beta", field="scheduler")
            await wait(idle["patrol"], lambda s: s["state"] == "waiting")
            await asyncio.sleep(121.5)
            expired = await wait(idle["patrol"], lambda s: s["reaped"])
            assert expired["state"] == "expired" and expired["claimed"] == 0
            print("PASS: idle timeout and reap")
        print("PASS: approval, two episodes, dedup, exact reports, stale version, field binding, replay, disconnect, reap")
    finally:
        await backend.close()
        await model.client.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--image", default="rcore-oscode-guest:patrol")
    parser.add_argument("--local-model-port", type=int)
    parser.add_argument("--check-expiry", action="store_true", help="also wait for the 120-second idle timeout")
    args = parser.parse_args()
    with guest_endpoint(None, args.image, Path("unused")) as port:
        asyncio.run(verify(port, args.local_model_port, args.check_expiry))
