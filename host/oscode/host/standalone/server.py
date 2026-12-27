"""Loopback HTTP host for the OScode renderer."""

from contextlib import asynccontextmanager
import asyncio
from pathlib import Path

from fastapi import FastAPI, Request
from fastapi.responses import JSONResponse
from fastapi.staticfiles import StaticFiles

from adapters.kernel.protocols import KernelAdapterError
from adapters.kernel.rcore_backend import RCoreBackend
from adapters.kernel.rcore_serial import QemuSerialTcpClient
from adapters.kernel.tool_provider import RCoreKernelToolProvider
from standalone.guest_api import guest_routes
from standalone.model import build_chat_routes

CSP = ("default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; "
       "connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'")


def create_app(endpoint: int, port: int, renderer: Path, model, *, owned_guest: bool, p12_demo: bool = False):
    if p12_demo and not owned_guest:
        raise ValueError("演示数据仅可写入新建的临时 Guest")
    backend = RCoreBackend(lambda: QemuSerialTcpClient(port=endpoint, timeout_seconds=3), timeout_seconds=3)
    provider = RCoreKernelToolProvider(backend)
    guest_router, close_watch = guest_routes(provider, model.classify if model else None)

    @asynccontextmanager
    async def lifespan(app):
        try:
            if owned_guest:
                for attempt in range(8):
                    try:
                        await backend.call("file.search", {"after": 0})
                        break
                    except KernelAdapterError as exc:
                        if attempt == 7:
                            raise RuntimeError(f"Guest 未就绪（{exc.code}）") from exc
                        await asyncio.sleep(0.5)
            if p12_demo:
                if "inference.start" not in backend.features:
                    raise RuntimeError("演示需要包含 P12 的 Guest 镜像")
                await seed_search_demo(backend)
            yield
        finally:
            await close_watch()
            await backend.close()
            if model:
                await model.client.close()

    app = FastAPI(title="rCore OScode", docs_url=None, redoc_url=None, openapi_url=None, lifespan=lifespan)
    authority = f"127.0.0.1:{port}"
    origin = f"http://{authority}"

    @app.middleware("http")
    async def local_only(request: Request, call_next):
        if request.headers.get("host") != authority:
            return JSONResponse({"detail": {"message": "只允许本机 OScode 地址"}}, status_code=403)
        if request.method not in {"GET", "HEAD"}:
            if (request.headers.get("X-OScode-Request") != "1"
                    or request.headers.get("origin") not in {None, origin}):
                return JSONResponse({"detail": {"message": "请求未来自当前 OScode 工作台"}}, status_code=403)
        response = await call_next(request)
        response.headers["Content-Security-Policy"] = CSP
        response.headers["X-Content-Type-Options"] = "nosniff"
        response.headers["Referrer-Policy"] = "no-referrer"
        return response

    app.include_router(guest_router)
    app.include_router(build_chat_routes(model, provider, p12_demo=p12_demo))
    app.mount("/", StaticFiles(directory=renderer, html=True), name="workspace")
    return app


async def seed_search_demo(backend):
    """Populate only the throwaway Guest used by the demo or regression test."""
    for name, content in [("alpha", "scheduler=ready"), ("beta", "scheduler=alert"), ("other", "ok")]:
        created = await backend.call("file.create", {"name": name}, side_effect=True)
        await backend.call("file.write_text", {
            "file_id": created["result"]["file_id"], "content": content + " PRIVATE",
        }, side_effect=True)
