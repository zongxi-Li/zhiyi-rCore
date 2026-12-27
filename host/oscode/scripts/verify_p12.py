"""Exercise the real OScode chat route and disposable QEMU with a scripted model."""
import argparse
import os
import asyncio
import json
from pathlib import Path
import sys

import httpx
from openai import AsyncOpenAI

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "host"))
from adapters.kernel.protocols import KernelAdapterError
from adapters.kernel.rcore_backend import RCoreBackend
from adapters.kernel.rcore_serial import QemuSerialTcpClient
from adapters.kernel.tool_provider import RCoreKernelToolProvider
from standalone.guest_process import guest_endpoint
from standalone.server import seed_search_demo
from standalone.model import ChatInput, Decision, Model, build_chat_routes, make_model, read_model_settings


async def verify(port, live):
    backend = RCoreBackend(lambda: QemuSerialTcpClient(port=port))
    mode = "search"
    decisions = []
    entered = asyncio.Event()

    async def model_response(request):
        messages = json.loads(request.content)["messages"]
        assert "PRIVATE" not in str(messages)
        current = json.loads(messages[-1]["content"])
        observation = current["observation"]
        if mode == "block":
            entered.set()
            await asyncio.sleep(60)
        if mode == "invalid":
            action = {"action": "file.write_text", "value": "not permitted"}
        elif current["step"] == 1:
            assert "scheduler" in observation
            action = {"action": "keyword", "value": "scheduler"}
        else:
            assert observation["context_sequence"] > 0
            action = {"action": "next" if observation["next"] else "finish"}
        decisions.append(action["action"])
        return httpx.Response(200, json={
            "id": "mock", "model": "mock", "created": 1, "object": "chat.completion",
            "choices": [{"index": 0, "finish_reason": "stop",
                         "message": {"role": "assistant", "content": json.dumps(action)}}],
        })

    client = AsyncOpenAI(api_key="mock", base_url="http://127.0.0.1/v1",
                         http_client=httpx.AsyncClient(transport=httpx.MockTransport(model_response)))
    model = Model(client, "mock")
    if live:
        await client.close()
        config = Path(os.environ.get("LOCALAPPDATA", Path.home()/".config"))/"rCore OScode"/"model.env"
        model = make_model(read_model_settings(config))
        if model is None:
            raise RuntimeError("OScode 模型未配置")
        client = model.client
    routes = build_chat_routes(model, RCoreKernelToolProvider(backend))
    chat, approve = [next(r.endpoint for r in routes.routes if r.name == name)
                     for name in ("chat", "resolve")]

    async def ask(allow=True):
        response = await chat(ChatInput(messages=[{"role": "user", "content": "/agent 查找 scheduler 相关文件"}]))
        events = []
        async for line in response.body_iterator:
            event = json.loads(line.removeprefix("data: "))
            events.append(event)
            if event["type"] == "approval":
                await approve(event["id"], Decision(allow=allow))
        return events

    async def rpc(op, **params):
        return (await backend.call("inference." + op, {"boot_id": backend.boot_id, **params},
                                   side_effect=op != "poll"))["result"]

    async def expect_error(code, op, **params):
        try:
            await rpc(op, **params)
        except KernelAdapterError as err:
            assert err.code == code, (err.code, code)
        else:
            raise AssertionError(op)

    async def poll(instance, expected):
        for _ in range(25):
            current = await rpc("poll", instance=instance)
            if current["state"] == expected:
                return current
            await asyncio.sleep(.08)
        raise AssertionError(current)

    try:
        await asyncio.sleep(1)
        await backend.call("system.ping")
        await seed_search_demo(backend)
        assert (await ask(False))[-2]["status"] == "cancelled" and not decisions
        events = await ask()
        print(events, flush=True)
        assert events[-1]["type"] == "done", events
        if not live:
            assert decisions == ["keyword", "next", "finish"]
        text = events[-2]["content"]
        assert "alpha" in text and "beta" in text and "other" not in text and "PRIVATE" not in text
        if live:
            print("PASS: configured model and Guest returned both matches")
            return
        mode = "block"
        task = asyncio.create_task(ask())
        await asyncio.wait_for(entered.wait(), 10)
        task.cancel()
        try:
            await task
        except asyncio.CancelledError:
            pass
        else:
            raise AssertionError("search was not cancelled")
        mode = "invalid"
        assert (await ask())[-1]["type"] == "error"
        await expect_error("INFERENCE_STALE", "start", goal="test", boot_id="0000000000000000")
        job = await rpc("start", goal="test")
        instance = job["instance"]
        token = {"instance": instance}
        await poll(instance, "requested")
        await expect_error("INFERENCE_BUSY", "start", goal="other")
        await expect_error("INFERENCE_STALE", "poll", instance=instance + 1)
        await expect_error("INVALID_PARAMS", "reply", **token, step=1, action="write")
        await expect_error("INFERENCE_STALE", "reply", **token, step=2, action="finish")
        await rpc("reply", **token, step=1, action="name", value="other")
        await expect_error("INFERENCE_STALE", "reply", **token, step=1, action="name", value="other")
        assert (await poll(instance, "requested"))["observation"]["files"][0]["name"] == "other"
        await rpc("reply", **token, step=2, action="keyword", value="no-match-987")
        empty = await poll(instance, "requested")
        assert empty["observation"]["files"] == [] and empty["exit_code"] is None
        await rpc("cancel", **token)
        await poll(instance, "cancelled")
        mode = "search"
        decisions.clear()
        events = await ask()
        assert events[-1]["type"] == "done", events
        assert (await backend.call("watch.status"))["result"]["state"] == "idle"
        print("PASS: real QEMU, scoped approval, search, page, finish, stale replies, cancel and reuse")
    finally:
        await backend.close()
        await client.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--live", action="store_true", help="send synthetic search to the configured model")
    parser.add_argument("--image", default="rcore-oscode-guest:p12")
    args = parser.parse_args()
    with guest_endpoint(None, args.image, Path("unused")) as endpoint:
        asyncio.run(verify(endpoint, args.live))
