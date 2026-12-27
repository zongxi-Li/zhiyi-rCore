"""Bounded patrol approved once. AgentFS data and edge detection stay in rCore."""
import asyncio
import logging
import re
from contextlib import aclosing
from uuid import uuid4

import anyio
from openai import OpenAIError

from adapters.kernel.protocols import KernelAdapterError
from standalone.team import STATUS, infer, run_team

log = logging.getLogger(__name__)


async def run_patrol(goal, model, backend, approvals, sse, *, demo=False):
    uid = uuid4().hex
    tool = "kernel.patrol.start"
    handle = None

    async def rpc(op, **params):
        result = await backend.call("patrol." + op, {"boot_id": boot, **params}, side_effect=op != "poll")
        return result["result"]

    async def stop():
        state = await rpc("cancel", patrol=handle)
        while not state["reaped"]:
            await asyncio.sleep(.12)
            state = await rpc("poll", patrol=handle)
        return state

    async def write_sample(value):
        result = await backend.call("file.write_text", {
            "file_id": sample_id, "content": f"{field}={value}",
        }, side_effect=True)
        return result["result"]["version"]

    try:
        word = r"[A-Za-z0-9_.-]"
        if demo:
            match = re.fullmatch(rf"(?:演示 )?({word}{{1,66}})(?: 告警巡检并保存报告)?", goal)
            if not match:
                raise ValueError("示例 /team-watch-demo 演示 scheduler 告警巡检并保存报告")
            name, field = "probe-" + uid[:8], match[1]
        else:
            match = re.fullmatch(rf"({word}{{1,24}}) +({word}{{1,66}})", goal)
            if not match:
                raise ValueError("请指定文件名和字段，例如 /team-watch alpha scheduler")
            name, field = match.groups()
        boot = (await backend.call("system.ping"))["boot_id"]
        if not all(op in backend.features for op in ("patrol.start", "patrol.poll", "patrol.cancel",
                                                       "team.start", "team.reply", "team.poll", "team.cancel")):
            raise ValueError("当前 Guest 缺少巡检接口，请使用 patrol 镜像")
        scope = {"文件": name, "字段": field,
                 "监听": "最多 120 秒。仅检查不超过 72 字节的完整记录，正常转告警时组队，恢复后可再次触发。",
                 "操作": "宿主模型只接收字段和任务。每次组队在 Guest 新建一份 run-*.txt 报告，最多两次。"}
        if demo:
            scope["演示写入"] = "新建上述样本，依次写入正常、正常、告警、重复告警、恢复、再次告警。"
        future = asyncio.get_running_loop().create_future()
        approvals[uid] = future
        try:
            yield sse("approval", id=uid, tool=tool, arguments=scope)
            allowed = await asyncio.wait_for(future, 90)
        finally:
            approvals.pop(uid, None)
        if not allowed:
            yield sse("tool", id=uid, tool=tool, status="cancelled", error="APPROVAL_DENIED")
            yield sse("done")
            return
        yield sse("tool", id=uid, tool=tool, status="running")
        task = f"检查 {field} 字段告警并保存报告"
        await infer(model, "report", task)
        updates = iter(("ready", "alert", "alert", "ready", "alert"))
        expected = None
        if demo:
            created = await backend.call("file.create", {"name": name}, side_effect=True)
            sample_id = created["result"]["file_id"]
            expected = await write_sample("ready")
        state = await rpc("start", name=name, field=field)
        handle = state["patrol"]
        count = 0
        last = 0
        async with asyncio.timeout(145):
            while count < 2:
                if state["state"] == "expired":
                    break
                if state["state"] not in ("starting", "waiting", "triggered"):
                    raise ValueError("巡检进程已中断")
                if state["version"] > last:
                    if demo and (state["file_id"] != sample_id or state["version"] != expected):
                        raise ValueError("演示文件发生意外变化，已停止")
                    triggered = state["state"] == "triggered"
                    last = state["version"]
                    action = "启动临时团队" if triggered else "继续监听"
                    if state["status"] == "alert" and not triggered:
                        action = "未发生新的告警转换，继续监听"
                    yield sse("patrol", snapshot=state)
                    yield sse("delta", content=f"\n监听 PID {state['pid']} · {name} v{last} · "
                              f"{STATUS[state['status']]}，{action}。\n")
                    if triggered:
                        events = run_team(task, model, backend, approvals, sse, save=True,
                                          patrol={"boot": boot, **state})
                        async with aclosing(events):
                            async for event in events:
                                yield event
                        count += 1
                        if count == 2:
                            break
                    if demo:
                        value = next(updates, None)
                        if value is None:
                            raise ValueError("样本序列结束，未收到两次告警回执")
                        await asyncio.sleep(.45)
                        expected = await write_sample(value)
                await asyncio.sleep(.15 if demo or not last else .6)
                state = await rpc("poll", patrol=handle)
        async with asyncio.timeout(5):
            state = await stop()
        handle = None
        yield sse("patrol", snapshot=state)
        yield sse("delta", content=f"\n巡检结束，已回收监听进程，共生成 {count} 份报告。")
        yield sse("tool", id=uid, tool=tool, status="completed")
        yield sse("done")
    except (TimeoutError, ValueError, KernelAdapterError, OpenAIError) as exc:
        msg = "巡检或审批超时" if isinstance(exc, TimeoutError) else str(exc)
        if isinstance(exc, OpenAIError):
            msg = f"模型请求失败（{type(exc).__name__}）"
        yield sse("tool", id=uid, tool=tool, status="failed", error=type(exc).__name__)
        yield sse("error", message=msg)
    finally:
        if handle is not None:
            with anyio.move_on_after(5, shield=True) as scope:
                try:
                    await stop()
                except KernelAdapterError as exc:
                    log.warning("Patrol cleanup unconfirmed: %s", exc.code)
            if scope.cancel_called:
                log.warning("Patrol cleanup timed out")
