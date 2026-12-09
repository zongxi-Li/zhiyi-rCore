"""Strict AOB RPC v1 JSON-lines framing and envelope validation."""
from __future__ import annotations

import json
from typing import Any

from adapters.kernel.protocols import KernelAdapterError

PREFIX = b"@@AOB/1 "
MAX_FRAME_BYTES = 4096  # Prefix + JSON body; newline is excluded.


def _unique_object(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    result: dict[str, Any] = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate JSON object key")
        result[key] = value
    return result


def _string(value: Any, *, maximum: int, field: str) -> None:
    if not isinstance(value, str) or not value or len(value) > maximum:
        raise KernelAdapterError("AOB_INVALID_MESSAGE", f"invalid {field}")


def validate_message(message: dict[str, Any]) -> dict[str, Any]:
    if not isinstance(message, dict):
        raise KernelAdapterError("AOB_INVALID_MESSAGE", "AOB message must be an object")
    kind = message.get("kind")
    if type(message.get("v")) is not int or message["v"] != 1:
        raise KernelAdapterError("PROTOCOL_VERSION_MISMATCH", "expected AOB RPC version 1")

    if kind == "request":
        allowed = {"v", "kind", "id", "session_id", "method", "params", "idempotency_key"}
        required = {"v", "kind", "id", "session_id", "method", "params"}
        if set(message) - allowed or not required.issubset(message):
            raise KernelAdapterError("AOB_INVALID_MESSAGE", "invalid request envelope fields")
        _string(message["id"], maximum=96, field="request id")
        _string(message["session_id"], maximum=64, field="session id")
        _string(message["method"], maximum=96, field="method")
        if not isinstance(message["params"], dict):
            raise KernelAdapterError("AOB_INVALID_MESSAGE", "request params must be an object")
        if "idempotency_key" in message:
            _string(message["idempotency_key"], maximum=96, field="idempotency key")
        return message

    if kind == "response":
        allowed = {"v", "kind", "id", "ok", "result", "error"}
        required = {"v", "kind", "id", "ok"}
        if set(message) - allowed or not required.issubset(message):
            raise KernelAdapterError("AOB_INVALID_MESSAGE", "invalid response envelope fields")
        _string(message["id"], maximum=96, field="response id")
        if not isinstance(message["ok"], bool):
            raise KernelAdapterError("AOB_INVALID_MESSAGE", "response ok must be boolean")
        if message["ok"]:
            if set(message) != {"v", "kind", "id", "ok", "result"} or not isinstance(message["result"], dict):
                raise KernelAdapterError("AOB_INVALID_MESSAGE", "successful response must contain an object result")
        else:
            if set(message) != {"v", "kind", "id", "ok", "error"} or not isinstance(message["error"], dict):
                raise KernelAdapterError("AOB_INVALID_MESSAGE", "failed response must contain an error object")
            error = message["error"]
            if set(error) != {"code", "message", "retryable", "errno"}:
                raise KernelAdapterError("AOB_INVALID_MESSAGE", "invalid response error fields")
            _string(error["code"], maximum=64, field="error code")
            if not isinstance(error["message"], str) or len(error["message"]) > 256:
                raise KernelAdapterError("AOB_INVALID_MESSAGE", "invalid error message")
            if not isinstance(error["retryable"], bool):
                raise KernelAdapterError("AOB_INVALID_MESSAGE", "invalid retryable flag")
            errno = error["errno"]
            if errno is not None and (isinstance(errno, bool) or not isinstance(errno, int)):
                raise KernelAdapterError("AOB_INVALID_MESSAGE", "invalid errno")
        return message

    if kind == "event":
        allowed = {"v", "kind", "session_id", "seq", "event", "data"}
        if set(message) != allowed:
            raise KernelAdapterError("AOB_INVALID_MESSAGE", "invalid event envelope fields")
        _string(message["session_id"], maximum=64, field="event session id")
        seq = message["seq"]
        if isinstance(seq, bool) or not isinstance(seq, int) or seq < 1:
            raise KernelAdapterError("AOB_INVALID_MESSAGE", "invalid event sequence")
        _string(message["event"], maximum=96, field="event name")
        if not isinstance(message["data"], dict):
            raise KernelAdapterError("AOB_INVALID_MESSAGE", "event data must be an object")
        return message

    raise KernelAdapterError("AOB_INVALID_MESSAGE", "unknown AOB message kind")


class RpcV1Codec:
    def __init__(self, max_frame_bytes: int = MAX_FRAME_BYTES) -> None:
        if max_frame_bytes < len(PREFIX) + 2:
            raise ValueError("max frame size is too small")
        self.max_frame_bytes = max_frame_bytes
        self._buffer = bytearray()

    def encode(self, message: dict[str, Any]) -> bytes:
        validate_message(message)
        try:
            body = json.dumps(
                message, ensure_ascii=False, separators=(",", ":"), allow_nan=False
            ).encode("utf-8")
        except (TypeError, ValueError) as exc:
            raise KernelAdapterError("AOB_INVALID_MESSAGE", "AOB message is not JSON serializable") from exc
        frame_body = PREFIX + body
        if len(frame_body) > self.max_frame_bytes:
            raise KernelAdapterError("FRAME_TOO_LARGE", "AOB frame exceeds the configured limit")
        return frame_body + b"\n"

    def encode_request(
        self,
        *,
        request_id: str,
        session_id: str,
        method: str,
        params: dict[str, Any],
        idempotency_key: str | None = None,
    ) -> bytes:
        message: dict[str, Any] = {
            "v": 1,
            "kind": "request",
            "id": request_id,
            "session_id": session_id,
            "method": method,
            "params": params,
        }
        if idempotency_key is not None:
            message["idempotency_key"] = idempotency_key
        return self.encode(message)

    def feed(self, data: bytes) -> list[dict[str, Any]]:
        self._buffer.extend(data)
        messages: list[dict[str, Any]] = []
        while True:
            newline = self._buffer.find(b"\n")
            if newline < 0:
                if len(self._buffer) > self.max_frame_bytes:
                    self._buffer.clear()
                    raise KernelAdapterError("FRAME_TOO_LARGE", "incomplete AOB frame exceeds limit")
                break
            raw = bytes(self._buffer[:newline])
            del self._buffer[:newline + 1]
            if len(raw) > self.max_frame_bytes:
                raise KernelAdapterError("FRAME_TOO_LARGE", "AOB frame exceeds the configured limit")
            if not raw.startswith(PREFIX):
                # QEMU boot diagnostics are not part of the RPC protocol.
                continue
            try:
                value = json.loads(
                    raw[len(PREFIX):].decode("utf-8"),
                    object_pairs_hook=_unique_object,
                    parse_constant=lambda _: (_ for _ in ()).throw(ValueError("invalid JSON constant")),
                )
            except (UnicodeDecodeError, json.JSONDecodeError, ValueError) as exc:
                raise KernelAdapterError("AOB_INVALID_FRAME", "AOB frame is not valid strict UTF-8 JSON") from exc
            if not isinstance(value, dict):
                raise KernelAdapterError("AOB_INVALID_FRAME", "AOB payload must be a JSON object")
            messages.append(validate_message(value))
        return messages

    def finish(self) -> None:
        if self._buffer:
            self._buffer.clear()
            raise KernelAdapterError("AOB_INCOMPLETE_FRAME", "serial stream ended in a partial frame")

    def reset(self) -> None:
        self._buffer.clear()


__all__ = ["MAX_FRAME_BYTES", "PREFIX", "RpcV1Codec", "validate_message"]
