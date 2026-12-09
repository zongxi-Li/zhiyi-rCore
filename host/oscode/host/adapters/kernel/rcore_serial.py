"""Async TCP client for QEMU's UART0 serial server."""
from __future__ import annotations

import asyncio

from adapters.kernel.protocols import KernelAdapterError
from adapters.kernel.rpc_v1 import MAX_FRAME_BYTES


class QemuSerialTcpClient:
    def __init__(
        self,
        host: str = "127.0.0.1",
        port: int = 4321,
        *,
        timeout_seconds: float = 5.0,
        max_frame_bytes: int = MAX_FRAME_BYTES,
    ) -> None:
        if not host or not (1 <= int(port) <= 65535):
            raise ValueError("invalid QEMU serial endpoint")
        if timeout_seconds <= 0:
            raise ValueError("timeout_seconds must be positive")
        self.host, self.port = host, int(port)
        self.timeout_seconds = timeout_seconds
        self.max_frame_bytes = max_frame_bytes
        self._reader: asyncio.StreamReader | None = None
        self._writer: asyncio.StreamWriter | None = None

    async def connect(self) -> None:
        if self._writer is not None and not self._writer.is_closing():
            return
        try:
            self._reader, self._writer = await asyncio.wait_for(
                asyncio.open_connection(
                    self.host, self.port, limit=self.max_frame_bytes + 2
                ),
                self.timeout_seconds,
            )
        except (OSError, TimeoutError, ValueError) as exc:
            raise KernelAdapterError(
                "KERNEL_UNAVAILABLE", "QEMU serial endpoint is unavailable", retryable=True
            ) from exc

    async def read_frame(self) -> bytes:
        if self._reader is None:
            raise KernelAdapterError("KERNEL_UNAVAILABLE", "serial client is not connected", retryable=True)
        try:
            frame = await asyncio.wait_for(self._reader.readline(), self.timeout_seconds)
        except (asyncio.LimitOverrunError, ValueError) as exc:
            raise KernelAdapterError("FRAME_TOO_LARGE", "serial frame exceeds the configured limit") from exc
        except (OSError, TimeoutError) as exc:
            raise KernelAdapterError(
                "KERNEL_DISCONNECTED", "QEMU serial read failed", outcome_unknown=True
            ) from exc
        if not frame:
            raise KernelAdapterError(
                "KERNEL_DISCONNECTED", "QEMU serial connection closed", outcome_unknown=True
            )
        if not frame.endswith(b"\n"):
            raise KernelAdapterError(
                "AOB_INCOMPLETE_FRAME", "serial connection ended during a frame", outcome_unknown=True
            )
        if len(frame) - 1 > self.max_frame_bytes:
            raise KernelAdapterError("FRAME_TOO_LARGE", "serial frame exceeds the configured limit")
        return frame

    async def write_frame(self, frame: bytes) -> None:
        if self._writer is None or self._writer.is_closing():
            raise KernelAdapterError(
                "KERNEL_DISCONNECTED", "serial client is not connected", outcome_unknown=True
            )
        if not frame.endswith(b"\n") or len(frame) - 1 > self.max_frame_bytes:
            raise KernelAdapterError("FRAME_TOO_LARGE", "outgoing serial frame is invalid")
        try:
            self._writer.write(frame)
            await asyncio.wait_for(self._writer.drain(), self.timeout_seconds)
        except (OSError, TimeoutError) as exc:
            raise KernelAdapterError(
                "KERNEL_DISCONNECTED", "QEMU serial write failed", outcome_unknown=True
            ) from exc

    async def close(self) -> None:
        writer, self._writer = self._writer, None
        self._reader = None
        if writer is not None:
            writer.close()
            try:
                await writer.wait_closed()
            except OSError:
                pass


__all__ = ["QemuSerialTcpClient"]
