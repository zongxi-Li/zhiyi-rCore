"""HTTP endpoints shared by the browser and Electron Guest panels."""

import asyncio

from fastapi import APIRouter, HTTPException
from pydantic import BaseModel, Field

from adapters.kernel.protocols import KernelAdapterError
from standalone.guest_watch_report import WatchReport


class GuestTerminalInput(BaseModel):
    input: str = ""


class GuestFileWatchStart(BaseModel):
    file_id: int = Field(gt=0, lt=1 << 64)
    generate_report: bool = False


def guest_routes(provider, classify_file=None):
    router = APIRouter(prefix="/ai")

    @router.get("/chat/guest-workspace")
    async def guest_workspace():
        try:
            ping = await provider.backend.call("system.ping")
        except KernelAdapterError as exc:
            return {"status": "offline", "error": exc.code}
        return {"status": "connected", "boot_id": ping["boot_id"], "bridge_pid": ping["bridge_pid"]}

    async def _guest_terminal_rpc(method: str, parameters: dict):
        try:
            response = await provider.backend.call(method, parameters, side_effect=True, tool_name=method)
        except KernelAdapterError as exc:
            status, message = {
                "METHOD_NOT_FOUND": (501, "当前 rCore 镜像未启用 Guest 终端"),
                "GUEST_TERMINAL_CLOSED": (409, "Guest 终端已退出，请重新连接"),
            }.get(exc.code, (503, str(exc)))
            raise HTTPException(status, detail={"code": exc.code, "message": message}) from exc
        return response["result"]


    @router.post("/chat/guest-terminal/open")
    async def open_guest_terminal():
        return await _guest_terminal_rpc("terminal.open", {})


    @router.post("/chat/guest-terminal/exchange")
    async def exchange_guest_terminal(request: GuestTerminalInput):
        if len(request.input.encode("utf-8")) > 32:
            raise HTTPException(400, detail={"code": "GUEST_TERMINAL_INPUT_LIMIT", "message": "单次输入最多 32 字节"})
        return await _guest_terminal_rpc("terminal.exchange", {"input": request.input})


    @router.get("/chat/guest-files")
    async def guest_files(offset: int = 0):
        """Read the Guest root directory through the AOB bridge (never the host filesystem)."""
        if offset < 0 or offset > 4096:
            raise HTTPException(400, detail={"code": "GUEST_FILE_OFFSET_INVALID", "message": "目录偏移无效"})
        try:
            response = await provider.backend.call("fs.list", {"offset": offset}, tool_name="guest.files.list")
        except KernelAdapterError as exc:
            raise HTTPException(503, detail={"code": exc.code, "message": str(exc)}) from exc
        return response.get("result", {})


    @router.get("/chat/guest-agent-files")
    async def guest_agent_files(after: int = 0):
        if not 0 <= after < 1 << 64:
            raise HTTPException(400, detail={"message": "Guest 文件游标无效"})
        try:
            response = await provider.backend.call("file.search", {"after": after}, tool_name="guest.agent-files.list")
        except KernelAdapterError as exc:
            raise HTTPException(503, detail={"code": exc.code, "message": str(exc)}) from exc
        page = response["result"]
        return {"entries": page["files"], "next_offset": page["next"], "has_more": bool(page["next"])}


    @router.get("/chat/guest-agent-file")
    async def guest_agent_file(file_id: int, offset: int = 0):
        if not 0 < file_id < 1 << 64 or not 0 <= offset <= 64 * 1024:
            raise HTTPException(400, detail={"message": "Guest 文件 ID 或读取位置无效"})
        try:
            response = await provider.backend.call(
                "file.read_content", {"file_id": file_id, "offset": offset, "limit": 480},
                tool_name="guest.agent-files.read",
            )
        except KernelAdapterError as exc:
            status = 403 if exc.code == "NOT_AUTHORIZED" else 503
            raise HTTPException(status, detail={"code": exc.code, "message": str(exc)}) from exc
        return response["result"]


    _watch_report: WatchReport | None = None
    _watch_start_lock = asyncio.Lock()


    async def _guest_watch_rpc(method: str, params: dict, *, side_effect: bool = False):
        try:
            response = await provider.backend.call(method, params, side_effect=side_effect, tool_name=method)
        except KernelAdapterError as exc:
            status, message = {
                "METHOD_NOT_FOUND": (501, "当前 rCore 镜像不支持指定文件监视"),
                "GUEST_WATCH_BUSY": (409, "已有巡检等待中，请先停止该巡检"),
                "NOT_AUTHORIZED": (403, "Guest 拒绝监视此文件"),
            }.get(exc.code, (503, str(exc)))
            raise HTTPException(status, detail={"code": exc.code, "message": message}) from exc
        return {**response["result"], "boot_id": response.get("boot_id")}


    @router.post("/chat/guest-file-watch")
    async def guest_file_watch_start(request: GuestFileWatchStart):
        nonlocal _watch_report
        async with _watch_start_lock:
            if _watch_report and _watch_report.task and not _watch_report.task.done():
                raise HTTPException(409, detail={"message": "已有自动巡检在运行"})
            if request.generate_report and classify_file is not None:
                manifest = await _guest_watch_rpc("system.capabilities", {})
                if "agent.worker_snapshot" not in manifest["features"]:
                    raise HTTPException(501, detail={"message": "当前 rCore 镜像尚未接入 Worker 正文凭证"})
            status = await _guest_watch_rpc("watch.start", {"file_id": request.file_id}, side_effect=True)
            if not request.generate_report or classify_file is None:
                return status
            _watch_report = report = WatchReport(status["boot_id"], status["watch_id"], request.file_id)
            report.task = asyncio.create_task(report.run(provider, classify_file))
            return report.public(status)


    @router.get("/chat/guest-file-watch")
    async def guest_file_watch_status():
        status = await _guest_watch_rpc("watch.status", {})
        return _watch_report.public(status) if _watch_report else status


    @router.delete("/chat/guest-file-watch/{watch_id}")
    async def guest_file_watch_cancel(watch_id: int, boot_id: str):
        status = await _guest_watch_rpc("watch.status", {})
        if status["boot_id"] != boot_id or status.get("watch_id") != watch_id:
            raise HTTPException(409, detail={"message": "Guest 已重启，请刷新巡检状态"})
        return await _guest_watch_rpc("watch.cancel", {"watch_id": watch_id}, side_effect=True)


    @router.get("/chat/guest-file")
    async def guest_file(path: str, offset: int = 0, limit: int = 256):
        """Read a bounded UTF-8 Guest file preview through the AOB bridge."""
        if not path or len(path) > 127 or path in {".", ".."} or "/" in path or "\\" in path:
            raise HTTPException(400, detail={"code": "GUEST_FILE_PATH_INVALID", "message": "仅支持 Guest 根目录文件"})
        if offset < 0 or offset > 1_048_576 or limit < 1 or limit > 256:
            raise HTTPException(400, detail={"code": "GUEST_FILE_RANGE_INVALID", "message": "读取范围无效"})
        try:
            response = await provider.backend.call(
                "fs.read", {"path": path, "offset": offset, "limit": limit}, tool_name="guest.files.read"
            )
        except KernelAdapterError as exc:
            status = {
                "FILE_NOT_FOUND": 404,
                "FILE_BINARY": 415,
            }.get(exc.code, 503)
            message = "Guest 文件不是 UTF-8 文本，暂不支持预览" if exc.code == "FILE_BINARY" else str(exc)
            raise HTTPException(status, detail={"code": exc.code, "message": message}) from exc
        return response.get("result", {})


    @router.get("/chat/guest-workspace/files")
    async def guest_workspace_files(cursor: str = "0:0"):
        """One directory view over files visible to the current Guest Bridge."""
        parts = cursor.split(":")
        if len(parts) != 2 or any(part != "-" and (
            not part.isascii() or not part.isdecimal() or len(part) > 20
        ) for part in parts):
            raise HTTPException(400, detail={"message": "Guest 文件游标无效"})
        agent_after, root_offset = (None if part == "-" else int(part) for part in parts)
        if (agent_after is not None and agent_after >= 1 << 64
                or root_offset is not None and root_offset > 4096):
            raise HTTPException(400, detail={"message": "Guest 文件游标无效"})
        sources = []
        if agent_after is not None:
            sources.append(("agent", "受保护文件", agent_after, guest_agent_files(agent_after)))
        if root_offset is not None:
            sources.append(("root", "用户态根目录", root_offset, guest_files(root_offset)))
        pages = await asyncio.gather(*(request for _, _, _, request in sources), return_exceptions=True)
        entries, warnings = [], []
        next_parts = {"agent": "-", "root": "-"}
        for (source, label, offset, _), page in zip(sources, pages):
            if isinstance(page, HTTPException):
                message = page.detail.get("message") if isinstance(page.detail, dict) else page.detail
                warnings.append(f"{label}：{message}")
                next_parts[source] = str(offset)
                continue
            if isinstance(page, BaseException):
                raise page
            for entry in page["entries"]:
                if source == "agent":
                    file_id = entry["file_id"]
                    entries.append({"key": f"agent/{file_id}", "path": entry["name"], "fileId": file_id})
                else:
                    entries.append({"key": f"root/{entry['name']}", "path": entry["name"]})
            if page["has_more"]:
                next_offset = int(page["next_offset"])
                if next_offset <= offset:
                    raise HTTPException(502, detail={"message": f"{label}返回了无效的分页位置"})
                next_parts[source] = str(next_offset)
        if sources and len(warnings) == len(sources):
            raise HTTPException(503, detail={"message": "；".join(warnings)})
        next_cursor = ":".join(next_parts.values())
        return {"entries": entries, "next_cursor": None if next_cursor == "-:-" else next_cursor,
                "warnings": warnings}


    @router.get("/chat/guest-workspace/file")
    async def guest_workspace_file(key: str, offset: int = 0):
        """Resolve a directory entry to its Guest reader without guessing by filename."""
        source, _, reference = key.partition("/")
        if source == "root":
            return await guest_file(reference, offset)
        if source == "agent" and reference.isascii() and reference.isdecimal() and len(reference) <= 20:
            return await guest_agent_file(int(reference), offset)
        raise HTTPException(400, detail={"message": "Guest 文件标识无效"})

    async def close():
        if _watch_report and _watch_report.task:
            _watch_report.task.cancel()
            await asyncio.gather(_watch_report.task, return_exceptions=True)

    return router, close
