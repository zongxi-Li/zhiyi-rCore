"""Coordinate a single Guest watch with the host's model adapter."""
from __future__ import annotations

import asyncio
import base64
import hashlib
import logging
from dataclasses import dataclass, field
from collections.abc import Awaitable, Callable
from typing import Any

logger = logging.getLogger(__name__)


@dataclass
class WatchReport:
    boot_id: str
    watch_id: int
    file_id: int
    state: str = "waiting"
    result: dict[str, Any] = field(default_factory=dict)
    task: asyncio.Task | None = None

    def matches(self, status: dict[str, Any]) -> bool:
        return (self.boot_id, self.watch_id) == (status.get("boot_id"), status.get("watch_id"))

    def public(self, status: dict[str, Any]) -> dict[str, Any]:
        if not self.matches(status):
            return status
        return {**status, "report_state": self.state, **self.result}

    async def run(self, provider, classify: Callable[[str], Awaitable[str]]) -> None:
        try:
            while True:
                await asyncio.sleep(0.35)
                raw = await provider.backend.call("watch.status", {}, tool_name="watch.report.status")
                event = {**raw["result"], "boot_id": raw.get("boot_id")}
                if not self.matches(event) or event["state"] in {"failed", "cancelled"}:
                    self.state = "cancelled"
                    return
                if event["state"] == "triggered":
                    break
            if event.get("event_source") != self.file_id:
                raise ValueError("唤醒事件的文件与巡检目标不一致")
            self.state = "reading"
            source = await self.read_worker_snapshot(provider, event["version"])
            self.state = "analyzing"
            verdict = await classify(source["content"])
            verified = await self.call_tool(provider, "kernel.file.search", {"after": self.file_id - 1})
            if not any(
                item["file_id"] == self.file_id and item["version"] == event["version"]
                for item in verified["files"]
            ):
                raise ValueError("模型判断期间源文件版本发生变化，请重新启动巡检")
            self.state = "writing"
            key = f"guest-watch:{self.boot_id}:{self.watch_id}"
            # FS_CREATE accepts at most 24 bytes. Keep the name stable across retries.
            digest = hashlib.sha256(key.encode("ascii")).hexdigest()[:14]
            name = f"watch-{digest}.txt"
            created = (await provider.execute("kernel.file.create", {"name": name}, idempotency_key=f"{key}:create")).output
            self.check_boot(created)
            report_file = created["file_id"]
            content = (
                f"status={verdict}\nsource_file_id={self.file_id}\nevent_version={event['version']}\nwatch_id={self.watch_id}\n"
                f"worker_instance={source['instance']}\nread_handle={source['handle']}\nbytes_read={source['bytes_read']}\n"
            )
            written = (await provider.execute(
                "kernel.file.write_text", {"file_id": report_file, "content": content}, idempotency_key=f"{key}:write",
            )).output
            self.check_boot(written)
            readback = await self.read_file(provider, report_file)
            if readback["content"] != content:
                raise ValueError("报告回读与写入内容不一致")
            self.result = {
                "report_name": name, "report_file_id": report_file, "verdict": verdict,
                "worker_context_sequence": source["worker_context_sequence"],
                "worker_instance": source["instance"], "worker_handle": source["handle"],
                "worker_bytes_read": source["bytes_read"], "worker_lease_ms": source["lease_ms"],
                "report_context_sequence": written["context_sequence"],
            }
            self.state = "completed"
        except ValueError as exc:
            self.result = {"report_error": str(exc)}
            self.state = "failed"
        except Exception:
            logger.exception("Guest watch report failed, watch_id=%s", self.watch_id)
            self.result = {"report_error": "无法完成巡检报告，请检查 Guest 和模型连接"}
            self.state = "failed"

    def check_boot(self, output: dict[str, Any]) -> None:
        if output.get("boot_id") != self.boot_id:
            raise ValueError("Guest 已重启，旧巡检已失效")

    async def call_tool(self, provider, name: str, arguments: dict[str, Any]) -> dict[str, Any]:
        output = (await provider.execute(name, arguments)).output
        self.check_boot(output)
        return output

    async def read_worker_snapshot(self, provider, version: int) -> dict[str, Any]:
        worker = await self.call_tool(provider, "kernel.agent.create", {
            "path": "agent_file_worker", "agent_type": "worker",
        })
        pid = worker["pid"]
        subject = await self.call_tool(provider, "kernel.agent.subject", {"pid": pid})
        target = {"domain_id": subject["domain_id"], "generation": subject["generation"]}
        grant = await self.call_tool(provider, "kernel.file.grant_read", {
            "file_id": self.file_id, "pid": pid, "instance": subject["instance"], "lease_ms": 10_000,
        })
        if grant["rights"] != ["FILE_READ"]:
            raise ValueError("Guest 未返回 Worker 的只读授权")
        loop = asyncio.get_running_loop()
        deadline = loop.time() + 5
        receipt = None
        while loop.time() < deadline:
            reply = await provider.backend.call("agent.worker_snapshot", target, tool_name="watch.worker_snapshot")
            self.check_boot(reply)
            receipt = reply["result"]["receipt"]
            if receipt is not None:
                status = await self.call_tool(provider, "kernel.domain.info", {"domain_id": target["domain_id"]})
                if status["has_exit_code"]:
                    await self.call_tool(provider, "kernel.domain.release", {"domain_id": target["domain_id"]})
                    if status["last_exit_code"] != 0:
                        raise ValueError("Worker 未正常退出")
                    break
            await asyncio.sleep(0.05)
        else:
            raise ValueError("未取得 Worker 正文凭证和退出结果")
        if (receipt["pid"], receipt["instance"], receipt["file_id"], receipt["handle"]) != (
            pid, subject["instance"], self.file_id, grant["handle"],
        ) or not receipt["worker_context_sequence"]:
            raise ValueError("Worker 正文凭证与本次授权不匹配")
        if receipt["version"] != version:
            raise ValueError("Worker 读取的文件版本与唤醒事件不一致，请重新启动巡检")
        content = base64.b64decode(receipt["content_b64"], validate=True)
        if len(content) != receipt["file_size"] or len(content) != receipt["bytes_read"]:
            raise ValueError("巡检只支持 Worker 可完整读取的短文本（最多 128 字节）")
        try:
            text = content.decode("utf-8")
        except UnicodeDecodeError as exc:
            raise ValueError("巡检目标必须为 UTF-8 文本") from exc
        return {**receipt, "content": text, "lease_ms": grant["lease_ms"]}

    async def read_file(self, provider, file_id: int) -> dict[str, Any]:
        output = (await provider.execute("kernel.file.read", {"file_id": file_id})).output
        self.check_boot(output)
        if not output.get("eof") or not isinstance(output.get("content"), str):
            raise ValueError("巡检只支持可完整读取的短 UTF-8 文本")
        return output
