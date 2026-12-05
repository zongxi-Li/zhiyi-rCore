#!/usr/bin/env python3
"""Exercise AOB RPC v1 over an actual QEMU serial TCP byte stream."""
import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import time

ROOT = Path(__file__).resolve().parents[2]
PREFIX = b"@@AOB/1 "


class Client:
    def __init__(self, address, transcript):
        self.address = address
        self.transcript = transcript
        self.sock = None
        self.buf = bytearray()
        self.session = "bridge-smoke"
        self.counter = 0
        self.events = []
        self.sequences = {}
        self.diagnostics = []

    def connect(self, process=None):
        until = time.monotonic() + 120
        while time.monotonic() < until:
            if process is not None and process.poll() is not None:
                raise RuntimeError(f"QEMU launch exited with status {process.returncode}")
            try:
                self.sock = socket.create_connection(self.address, timeout=1)
                self.sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                return
            except OSError:
                time.sleep(0.1)
        raise TimeoutError(f"QEMU serial unreachable at {self.address}")

    def close(self):
        if self.sock:
            self.sock.close()
            self.sock = None
        self.buf.clear()

    def request(self, method, params=None, key=None, request_id=None):
        self.counter += 1
        obj = dict(v=1, kind="request", id=request_id or f"{self.session}:{self.counter}",
                   session_id=self.session, method=method, params=params or {})
        if key is not None:
            obj["idempotency_key"] = key
        return obj

    @staticmethod
    def encode(obj):
        return PREFIX + json.dumps(obj, ensure_ascii=False, separators=(",", ":")).encode() + b"\n"

    def send(self, *objects):
        for obj in objects:
            self.record("host", obj)
        self.send_raw(b"".join(self.encode(obj) for obj in objects))

    def send_raw(self, data):
        self.sock.settimeout(5)
        self.sock.sendall(data)

    def record(self, source, message):
        self.transcript.write(json.dumps(dict(source=source, **message), ensure_ascii=False) + "\n")
        self.transcript.flush()

    def receive(self, timeout=6):
        deadline = time.monotonic() + timeout
        while True:
            lf = self.buf.find(b"\n")
            if lf != -1:
                line = bytes(self.buf[:lf])
                del self.buf[:lf + 1]
                if not line.startswith(PREFIX):
                    assert b"Panicked" not in line and b"[kernel] panic" not in line
                    self.diagnostics.append(line)
                    continue
                assert len(line) <= 4096, line
                message = json.loads(line[len(PREFIX):])
                assert message["v"] == 1
                assert message["kind"] in ("event", "response"), message
                self.record("guest", message)
                if message["kind"] == "event":
                    session = message["session_id"]
                    assert message["seq"] > self.sequences.get(session, 0), message
                    self.sequences[session] = message["seq"]
                    self.events.append(message)
                return message
            left = deadline - time.monotonic()
            if left <= 0:
                raise TimeoutError("No complete AOB frame")
            self.sock.settimeout(left)
            try:
                chunk = self.sock.recv(8192)
            except socket.timeout as error:
                raise TimeoutError("No complete AOB frame") from error
            if not chunk:
                raise EOFError("QEMU closed the serial socket")
            self.buf.extend(chunk)

    def response(self, req, startup=False):
        while True:
            msg = self.receive()
            if msg["kind"] == "event":
                continue
            if startup and msg["id"] != req["id"]:
                continue
            assert msg["id"] == req["id"], (msg, req)
            assert ("result" in msg) == msg["ok"] and ("error" in msg) != msg["ok"], msg
            return msg

    def ready(self, initial=False):
        req = self.request("system.hello")
        # A newline establishes a boundary even after a disconnected partial frame.
        self.send_raw(b"\n")
        self.send(req)
        try:
            response = self.response(req, startup=initial)
        except TimeoutError:
            if not initial:
                raise
            self.send_raw(b"\n")
            self.send(req)
            response = self.response(req, startup=True)
        result = success(response)
        assert result["protocol"] == "aob.rpc.v1" and result["guest_os"] == "zhiyi-rCore", result
        assert result["abi"] == dict(agent=1, domain=1, capability=1), result
        assert isinstance(result.get("bridge_pid"), int) and result["bridge_pid"] > 0, result
        assert set(result["features"]) == {
            "system.hello", "system.ping", "system.capabilities", "agent.create", "agent.info",
            "domain.info", "domain.release", "capability.call",
        }, result
        while not self.events or self.events[-1]["event"] != "bridge.ready" \
                or self.events[-1]["session_id"] != self.session:
            event = self.receive()
            assert event["kind"] == "event" or (initial and event["id"] == req["id"]), event
        return result["boot_id"], result["bridge_pid"]

    def call(self, method, params=None, key=None, request_id=None):
        req = self.request(method, params, key, request_id)
        self.send(req)
        return self.response(req)

    def protocol_error(self, line, code="INVALID_REQUEST"):
        self.send_raw(line)
        event = self.receive()
        assert event["kind"] == "event" and event["event"] == "bridge.error", event
        assert event["data"]["code"] == code, event


def success(response):
    assert response["ok"], response
    return response["result"]


def error(response, code, errno=None):
    assert not response["ok"], response
    assert response["error"]["code"] == code, response
    assert response["error"]["errno"] == errno, response


def capability(client, op, request, key=None):
    return client.call("capability.call", dict(operation=op, request=request), key)


def exercise(client):
    boot, bridge_pid = client.ready(initial=True)
    assert len(boot) == 16 and all(c in "0123456789abcdef" for c in boot)
    assert bridge_pid > 0
    assert success(client.call("system.capabilities"))["abi"]["capability"] == 1

    split = client.request("system.ping", request_id="split-\u96ea")
    raw = client.encode(split)
    client.record("host", split)
    client.send_raw(raw[:16])
    try:
        unexpected = client.receive(timeout=0.12)
    except TimeoutError:
        pass
    else:
        raise AssertionError(f"replied to a half frame: {unexpected}")
    client.send_raw(raw[16:])
    assert success(client.response(split))["pong"]
    left = client.request("system.ping")
    right = client.request("system.ping")
    client.send(left, right)
    assert success(client.response(left))["pong"]
    assert success(client.response(right))["pong"]

    client.send_raw(b"\nboot diagnostics without a frame prefix\n")
    client.protocol_error(PREFIX + b"{broken}\n")
    client.protocol_error(PREFIX + b'{"id":"\xff"}\n')
    client.protocol_error(PREFIX + b'{"id":"ambiguous","\\u0069d":"twice"}\n')
    client.protocol_error(PREFIX + b'{"params":{"nested":[{"x":1,"x":2}]}}\n')
    client.protocol_error(PREFIX + b" " * 4090 + b"\n", "FRAME_TOO_LARGE")
    depth_header = PREFIX + b'{"v":1,"kind":"request","id":"bounded-depth","session_id":"bridge-smoke","method":"system.ping","params":{"nested":'
    client.send_raw(depth_header + b"[" * 14 + b"0" + b"]" * 14 + b"}}\n")
    error(client.response({"id": "bounded-depth"}), "INVALID_PARAMS")
    client.protocol_error(depth_header + b"[" * 40 + b"0" + b"]" * 40 + b"}}\n")
    client.protocol_error(depth_header + b"[" + b"0," * 540 + b"0]}}\n")
    wrong = client.request("system.ping")
    wrong["v"] = 2
    client.send(wrong)
    error(client.response(wrong), "PROTOCOL_VERSION_MISMATCH")
    incomplete = client.request("system.ping")
    del incomplete["params"]
    client.send(incomplete)
    error(client.response(incomplete), "INVALID_REQUEST")
    wrong_kind = client.request("system.ping")
    wrong_kind["kind"] = "event"
    client.send(wrong_kind)
    error(client.response(wrong_kind), "INVALID_REQUEST")
    error(client.call("agent.spawn_worker"), "METHOD_NOT_FOUND")
    error(client.call("agent.info", {"pid": 1, "syscall_id": 4001}), "INVALID_PARAMS")

    params = dict(path="infloop", agent_type=2, context_pages=4)
    error(client.call("agent.create", params), "INVALID_PARAMS")
    original = client.request("agent.create", params, "create-loop")
    involved_id = original["id"]
    client.send(original)
    pid = success(client.response(original))["pid"]
    assert pid > 0
    assert any(event["event"] == "request.recorded"
               and event["session_id"] == client.session
               and event["data"] == {"request_id": involved_id}
               for event in client.events)
    client.send(original)
    assert success(client.response(original))["pid"] == pid
    alias = client.request("agent.create", params, "create-loop")
    client.send(alias)
    assert success(client.response(alias))["pid"] == pid
    error(client.call("system.ping", request_id=alias["id"]), "DUPLICATE_ID_CONFLICT")
    error(client.call("system.ping", request_id=involved_id), "DUPLICATE_ID_CONFLICT")
    error(client.call("agent.create", dict(params, context_pages=5), "create-loop"), "DUPLICATE_ID_CONFLICT")

    agent = success(client.call("agent.info", {"pid": pid}))
    assert agent["pid"] == pid and agent["agent_type"] == 2 and agent["context_pages"] == 4, agent
    assert "context_base" not in agent
    info = success(client.call("domain.info", {"pid": pid}))
    domain = info["domain_id"]
    epoch = info["generation"]
    assert domain > 0 and info["primary_pid"] == pid and info["member_count"] == 1, info
    assert success(client.call("domain.info", {"domain_id": domain}))["domain_id"] == domain
    error(client.call("domain.release", {"domain_id": domain}, "release-active"), "KERNEL_ERRNO", -16)
    error(capability(client, 1, {"handle": 987654321}), "KERNEL_ERRNO", -2)
    error(capability(client, 1, {"handle": 1, "output": 4096}), "INVALID_PARAMS")
    error(capability(client, 4096, {}), "INVALID_PARAMS")
    handle = success(capability(client, 0, dict(domain_id=domain, generation=epoch, rights=1, lease_ms=30_000),
                                "create-cap"))["handle"]
    assert success(capability(client, 1, {"handle": handle}))["rights"] == 1
    target = dict(handle=handle, domain_id=domain, generation=epoch)
    assert success(capability(client, 5, target))["domain_id"] == domain
    error(capability(client, 5, dict(target, domain_id=domain + 1)), "NOT_AUTHORIZED", -13)
    error(capability(client, 8, target, "rotate-denied"), "NOT_AUTHORIZED", -13)
    success(capability(client, 4, {"handle": handle}, "revoke-cap"))
    error(capability(client, 5, target), "KERNEL_ERRNO", -125)

    sleeping = success(client.call("agent.create", {"path": "sleep"}, "create-sleep"))["pid"]
    sleeping_domain = success(client.call("domain.info", {"pid": sleeping}))["domain_id"]
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        if success(client.call("domain.info", {"domain_id": sleeping_domain}))["state"] == 4:
            break
        time.sleep(0.025)
    else:
        raise AssertionError("short-lived Agent did not finish")
    assert success(client.call("domain.release", {"domain_id": sleeping_domain}, "release-sleep"))["released"]
    error(client.call("domain.info", {"domain_id": sleeping_domain}), "KERNEL_ERRNO", -2)
    assert not any(b"sleep pass" in line or b"msecs" in line for line in client.diagnostics)

    for _ in range(12):
        success(client.call("system.ping"))
    error(client.call("agent.create", params, "create-loop"), "OUTCOME_UNKNOWN")
    client.close()
    client.connect()
    assert client.ready() == (boot, bridge_pid)
    success(client.call("agent.info", {"pid": pid}))
    client.session = "bridge-reconnected"
    error(client.call("system.ping"), "INVALID_REQUEST")
    assert client.ready() == (boot, bridge_pid)
    error(client.call("agent.create", params, "create-loop"), "OUTCOME_UNKNOWN")
    print(f"[bridge-smoke] PASS boot={boot} bridge_pid={bridge_pid} pid={pid} domain={domain}", flush=True)
    return boot, bridge_pid


@contextmanager
def qemu(host, port, log_path):
    with log_path.open("wb") as output:
        process = subprocess.Popen(
            ["make", "-C", "os", "run", "OSCODE=1", f"SERIAL_HOST={host}", f"SERIAL_PORT={port}"],
            cwd=ROOT, stdin=subprocess.DEVNULL, stdout=output, stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        try:
            yield process
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=4321)
    parser.add_argument("--connect", action="store_true", help="use a running QEMU instead of launching one")
    parser.add_argument("--reboot", action="store_true", help="also check that a fresh QEMU boot changes boot_id")
    parser.add_argument("--output", type=Path, default=ROOT / "os/target/bridge-smoke")
    args = parser.parse_args()
    if args.reboot and args.connect:
        parser.error("--reboot needs a locally launched QEMU")
    args.output.mkdir(parents=True, exist_ok=True)
    with (args.output / "transcript.jsonl").open("w", encoding="utf-8") as transcript:
        client = Client((args.host, args.port), transcript)
        if args.connect:
            try:
                client.connect()
                exercise(client)
            finally:
                client.close()
            return
        with qemu(args.host, args.port, args.output / "qemu.log") as process:
            try:
                client.connect(process)
                first = exercise(client)
            finally:
                client.close()
        if args.reboot:
            with qemu(args.host, args.port, args.output / "reboot.log") as process:
                try:
                    client.connect(process)
                    second = client.ready(initial=True)
                    assert first[0] != second[0], (first, second)
                    print(f"[bridge-smoke] reboot identity changed from {first} to {second}", flush=True)
                finally:
                    client.close()


if __name__ == "__main__":
    main()
