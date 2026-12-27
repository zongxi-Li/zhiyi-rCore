"""Host inference gateway. The Guest owns membership, IPC, file grants and results."""
import asyncio
import json
import logging
import re
from uuid import uuid4

import anyio
from openai import OpenAIError

from adapters.kernel.protocols import KernelAdapterError
from standalone.autonomous import decide
from standalone.kernel_trace import kernel_trace_evidence

log = logging.getLogger(__name__)
POLICIES = {
    "planner": """Choose the requested result. Return only {"result":"files"} to find files
or {"result":"alerts"} to check alert status in matching files. For a count or summary
of alert status in chat return {"result":"summary"}. If the user asks to
write, modify, run commands or perform other unsupported work return {"result":"unsupported"}.""",
    "report": """The user requested a new AgentFS status report. For a request to check
a field for alerts and save a report return only {"result":"report"}. For unrelated
requests, arbitrary filenames, overwrites or other side effects return {"result":"unsupported"}.""",
    "search": """Select the literal ASCII keyword from the task, e.g. scheduler.
Return only {"keyword":"scheduler"} using the actual requested keyword.""",
    "audit": """Select the literal ASCII field name to check for =alert or =ready,
e.g. scheduler. Return only {"field":"scheduler"} using the actual requested field.""",
}
ACTIONS = {"search": "keyword", "audit": "field"}
STATUS = {"matched": "命中", "ready": "正常", "alert": "告警", "unknown": "无法判定"}


async def infer(model, role, goal):
    raw = await decide(model, [
        {"role": "system", "content": POLICIES[role]},
        {"role": "user", "content": json.dumps({"role": role, "goal": goal}, ensure_ascii=False)},
    ])
    try:
        obj = json.loads(raw or "")
    except (TypeError, ValueError) as exc:
        raise ValueError("模型未返回有效 JSON") from exc
    if role == "report":
        if obj == {"result": "report"}:
            return "report"
        raise ValueError("/team-save 只支持新建告警报告，不支持指定文件名或覆盖文件")
    if role == "planner":
        if obj in ({"result": "files"}, {"result": "alerts"}, {"result": "summary"}):
            return obj["result"]
        raise ValueError("当前团队支持检索、告警复核和统计汇总")
    key = ACTIONS[role]
    if isinstance(obj, dict) and set(obj) == {key}:
        word = obj[key]
        if isinstance(word, str) and re.fullmatch(r"[a-zA-Z0-9_.-]{1,72}", word) and word in goal:
            return word
    raise ValueError("请在任务中明确写出要检查的英文关键词或字段名")


async def run_team(goal, model, backend, approvals, sse, *, save=False, patrol=None):
    uid = uuid4().hex
    tool = "kernel.team.start"
    team = None
    complete = False
    tasks = {}
    members = {}

    def snapshot(state):
        # Only structured Guest metadata goes to the workbench. Never forward
        # model messages, file contents, IPC capabilities or provider settings.
        return sse("team", snapshot={
            "boot": boot, "intent": intent,
            **{key: state[key] for key in (
                "team", "state", "members", "partial", "message_id", "retried", "summary", "report"
            ) if key in state},
        })

    async def rpc(op, **params):
        result = await backend.call("team." + op, {"boot_id": boot, **params}, side_effect=op != "poll")
        return result["result"]

    async def answer(member):
        role = member["role"]
        value = await infer(model, role, goal)
        await rpc("reply", team=team, instance=member["instance"], step=1, action=ACTIONS[role], value=value)
        return value

    try:
        if not goal or len(goal.encode()) > 240 or not goal.isprintable():
            raise ValueError("请在 /team 后输入单行任务，最多 240 字节")
        boot = (await backend.call("system.ping"))["boot_id"]
        if not all("team." + op in backend.features for op in ("start", "reply", "poll", "cancel")):
            raise ValueError("当前 Guest 不支持团队，请使用 team 镜像")
        binding = {}
        if patrol is not None:
            if not save or boot != patrol["boot"]:
                raise ValueError("巡检绑定失效")
            binding = {key: patrol[key] for key in ("patrol", "version")}
        else:
            future = asyncio.get_running_loop().create_future()
            approvals[uid] = future
            try:
                scope = ("启动写入进程，在当前 Guest 新建一份 run-<团队号的十六进制>.txt 告警报告，"
                         "包含文件名、版本、字段和状态，不覆盖已有文件。" if save else "只读，不创建文件。")
                yield sse("approval", id=uid, tool=tool, arguments={
                    "任务": goal, "文件操作": scope, "范围": "宿主模型接收任务并选择检索词或告警字段。Guest 按需启动检索、复核和汇总进程，汇总失败可重试一次，最多检查 4 份文件的前 128 字节，正文不发给模型。"
                })
                allowed = await asyncio.wait_for(future, 90)
            finally:
                approvals.pop(uid, None)
            if not allowed:
                yield sse("tool", id=uid, tool=tool, status="cancelled", error="APPROVAL_DENIED")
                yield sse("done")
                return
        yield sse("tool", id=uid, tool=tool, status="running")
        intent = "report" if patrol is not None else await infer(model, "report" if save else "planner", goal)
        local_roles = {"files": (), "alerts": (), "summary": ("summary",),
                       "report": ("summary", "writer")}[intent]
        async with asyncio.timeout(48):
            state = await rpc("start", result=intent, **binding)
            team = state["team"]
            yield snapshot(state)
            members = {m["instance"]: m for m in state["members"]}
            inference_ids = set(members)
            expected = ["search"] if intent == "files" else ["search", "audit"]
            if [m["role"] for m in members.values()] != expected:
                raise ValueError("Guest 的初始角色与任务不匹配")
            for member in members.values():
                yield sse("tool", id=f"{uid}-{member['instance']}", tool="kernel.team." + member["role"],
                          status="running", evidence=kernel_trace_evidence({"boot_id": boot, **member}))
            while state["state"] == "running":
                for m in state["members"]:
                    key = m["instance"]
                    if m["requested"] and key in inference_ids and key not in tasks:
                        tasks[key] = asyncio.create_task(answer(members[key]))
                for task in tasks.values():
                    if task.done():
                        task.result()
                # Once all roles have asked, wait for a model response instead of
                # filling the Bridge request history with identical serial polls.
                pending = [task for task in tasks.values() if not task.done()]
                if pending and len(tasks) == len(members):
                    ready, _ = await asyncio.wait(pending, timeout=2, return_when=asyncio.FIRST_COMPLETED)
                    for task in ready:
                        task.result()
                else:
                    await asyncio.sleep(.10)
                previous = state
                state = await rpc("poll", team=team)
                if state != previous:
                    yield snapshot(state)
                for member in state["members"]:
                    key = member["instance"]
                    if key not in members:
                        if member["role"] not in local_roles or member["requested"]:
                            raise ValueError("Guest 返回未预期的新增角色")
                        members[key] = member
                        yield sse("tool", id=f"{uid}-{key}", tool="kernel.team." + member["role"],
                                  status="running", evidence=kernel_trace_evidence({"boot_id": boot, **member}))
            retried = state.get("retried", 0)
            if state["state"] != "completed" or any(
                    not m["released"] or (m["exit_code"] != 0 and m["instance"] != retried) for m in state["members"]):
                if save and state["errno"] == -17:
                    raise ValueError("报告文件名已存在，已有文件未被覆盖")
                if state.get("report"):
                    raise ValueError(f"写入未确认，Guest 可能保留了不完整的 {state['report']['name']}")
                raise ValueError(f"Guest 团队执行失败（{state['errno']}）")
            successful = [m["role"] for m in state["members"] if m["exit_code"] == 0]
            if successful != expected + list(local_roles):
                raise ValueError("团队角色与完成回执不匹配")
            if set(tasks) != inference_ids or (intent != "files" and not state["message_id"]):
                raise ValueError("团队缺少推理或消息回执")
            if intent in ("summary", "report"):
                counts = state.get("summary")
                if not counts or counts != {key: sum(f["status"] == key for f in state["files"])
                                             for key in ("alert", "ready", "unknown")}:
                    raise ValueError("汇总回执与文件核验结果不符")
            if save and not state.get("report"):
                raise ValueError("缺少报告写入回执")
            if patrol is not None and (state["partial"] or len(state["files"]) != 1 or
                    state["files"][0]["file_id"] != patrol["file_id"] or
                    state["files"][0]["version"] != patrol["version"] or counts["alert"] != 1):
                raise ValueError("巡检回执与告警版本不符")
            for task in tasks.values():
                await task
            complete = True
        terms = []
        for m in state["members"]:
            if m["role"] in ACTIONS:
                term = tasks[m["instance"]].result()
                terms.append(("检索词" if m["role"] == "search" else "复核字段") + " " + term)
            failed = m["instance"] == retried
            yield sse("tool", id=f"{uid}-{m['instance']}", tool="kernel.team." + m["role"],
                      status="failed" if failed else "completed",
                      evidence=kernel_trace_evidence({"boot_id": boot, **m, "state": "released"}))
        files = state["files"]
        lines = [f"Guest 团队 {team}（{'，'.join(terms)}）返回 {len(files)} 个文件。"]
        if state["message_id"]:
            search, audit = state["members"][:2]
            lines.append(f"检索进程 {search['pid']} → 复核进程 {audit['pid']}，IPC 消息 #{state['message_id']}。")
        if intent in ("summary", "report"):
            if retried:
                lines.append(f"汇总实例 {retried} 异常退出，已从复核结果恢复。")
            reducer = next(m for m in state["members"] if m["role"] == "summary" and m["exit_code"] == 0)
            lines.append(f"汇总实例 {reducer['instance']} 统计本批文件，"
                         f"告警 {counts['alert']}，正常 {counts['ready']}，无法判定 {counts['unknown']}。")
        if save:
            report = state["report"]
            lines.append(f"已写入并回读核对 {report['name']}（文件 ID {report['file_id']}）。")
        lines.append(f"已释放 {len(state['members'])} 个 Domain。")
        lines.extend(f"- {f['name']}（ID {f['file_id']}，版本 {f['version']}） {STATUS[f['status']]}" for f in files)
        if state["partial"]:
            lines.append("还有未检查的匹配文件，本次仅返回前 4 个。")
        yield sse("tool", id=uid, tool=tool, status="completed")
        yield sse("delta", content="\n".join(lines))
        if patrol is None:
            yield sse("done")
    except (TimeoutError, ValueError, KernelAdapterError, OpenAIError) as exc:
        msg = "审批或任务超时" if isinstance(exc, TimeoutError) else str(exc)
        if isinstance(exc, OpenAIError):
            msg = f"模型请求失败（{type(exc).__name__}）"
        for m in members.values():
            yield sse("tool", id=f"{uid}-{m['instance']}", tool="kernel.team." + m["role"],
                      status="failed", error=type(exc).__name__)
        yield sse("tool", id=uid, tool=tool, status="failed", error=type(exc).__name__)
        if patrol is not None:
            raise
        yield sse("error", message=msg)
    finally:
        with anyio.move_on_after(5, shield=True):
            for task in tasks.values():
                task.cancel()
            if team is not None and not complete:
                try:
                    state = await rpc("cancel", team=team)
                    while state["state"] == "running":
                        await asyncio.sleep(.08)
                        state = await rpc("poll", team=team)
                except KernelAdapterError as exc:
                    log.warning("Team cleanup unconfirmed: %s", exc.code)
            await asyncio.gather(*tasks.values(), return_exceptions=True)
