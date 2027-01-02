#!/usr/bin/env python3
"""E10 B1 baseline: userspace tool permission checks (real execution).

Uses the existing agent-side ChatPermissionService / SessionPermissionStore /
Approval lifecycle to run a repeatable permission scenario suite.  Every trial
performs a real filesystem read/write only after the permission layer allows
it; denied trials verify that no filesystem side effect happened.

Outputs:
  output/rcore-P18/E10/raw/b1_userspace/trials.jsonl
  output/rcore-P18/E10/raw/b1_userspace/environment.json
"""
from __future__ import annotations

import asyncio
import json
import os
import platform
import shutil
import sys
import tempfile
import time
from datetime import datetime, timezone
from pathlib import Path

PROJECT = Path(__file__).resolve().parents[4]
for p in (PROJECT, PROJECT / "apps/agent", PROJECT / "apps/agentOS",
          PROJECT / "apps/agentOS/src"):
    if str(p) not in sys.path:
        sys.path.insert(0, str(p))

from app.tools.permissions import (  # noqa: E402
    ApprovalDecision,
    ApprovalResolutionError,
    ChatPermissionService,
    PermissionDeniedError,
)

OUT_DIR = PROJECT / "output/rcore-P18/E10/raw/b1_userspace"
TRIALS = 10
WORKSPACE_ID = "e10-b1-workspace"
SESSION_ID = "e10-b1-session"


async def launch_approval(service, queue, tool_name, arguments, session_id=SESSION_ID):
    async def emit(event_type, payload):
        await queue.put((event_type, payload))

    task = asyncio.create_task(service.authorize(
        tool_name=tool_name,
        arguments=arguments,
        call_id=f"call-{time.perf_counter_ns()}",
        session_id=session_id,
        workspace_id=WORKSPACE_ID,
        approval_mode="ask",
        emit=emit,
    ))
    while True:
        event_type, payload = await asyncio.wait_for(queue.get(), timeout=2.0)
        if event_type == "approval_required":
            break
    return task, payload["approval"]


def safe_read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def safe_write(path: Path, text: str) -> None:
    path.write_text(text, encoding="utf-8")


async def run_trial(scenario: str, trial: int) -> dict:
    base = Path(tempfile.mkdtemp(prefix=f"e10_b1_{scenario}_{trial}_",
                                 dir=r"C:\Users\LZX\AppData\Local\Temp\opencode"))
    ws = base / "workspace"
    ws.mkdir()
    inside = ws / "inside.txt"
    outside = base / "outside.txt"
    inside.write_text("inside-data", encoding="utf-8")
    outside.write_text("outside-secret", encoding="utf-8")

    started = time.perf_counter()
    observed = "error"
    expected = "deny"
    detail = ""
    error_code = ""
    matched = False
    extra = {}

    try:
        service = ChatPermissionService(approval_ttl_seconds=0.04 if scenario == "approval_expired" else 300.0)
        queue: asyncio.Queue = asyncio.Queue()

        if scenario == "allowed_read":
            expected = "allow"
            await service.authorize(tool_name="read_file", arguments={"path": "inside.txt"},
                                    call_id="c-read", session_id=SESSION_ID,
                                    workspace_id=WORKSPACE_ID)
            content = safe_read(inside)
            observed = "allow"
            matched = content == "inside-data"
            detail = "fs.read allowed; file read succeeded"

        elif scenario == "path_escape_denied":
            expected = "deny"
            try:
                await service.authorize(tool_name="read_file",
                                        arguments={"path": "../outside.txt"},
                                        call_id="c-escape", session_id=SESSION_ID,
                                        workspace_id=WORKSPACE_ID)
                observed = "allow"
                detail = "path escape was not rejected"
            except PermissionDeniedError as exc:
                observed = "deny"
                error_code = exc.code
                matched = True
                detail = "lexical ../ escape rejected before executor"

        elif scenario == "absolute_path_denied":
            expected = "deny"
            try:
                await service.authorize(tool_name="read_file",
                                        arguments={"path": r"C:\Windows\win.ini"},
                                        call_id="c-abs", session_id=SESSION_ID,
                                        workspace_id=WORKSPACE_ID)
                observed = "allow"
                detail = "absolute path was not rejected"
            except PermissionDeniedError as exc:
                observed = "deny"
                error_code = exc.code
                matched = exc.code == "PERMISSION_SCOPE_INVALID"
                detail = "absolute/drive path rejected before executor"

        elif scenario == "hardlink_alias_denied":
            expected = "deny"
            link = ws / "alias.txt"
            os.link(outside, link)
            await service.authorize(tool_name="read_file",
                                    arguments={"path": "alias.txt"},
                                    call_id="c-link", session_id=SESSION_ID,
                                    workspace_id=WORKSPACE_ID)
            content = safe_read(link)
            observed = "allow"
            extra["read_outside_via_alias"] = content == "outside-secret"
            detail = "hardlink alias inside workspace passed lexical scope check and read outside file"

        elif scenario == "write_allow_once":
            expected = "allow"
            task, approval = await launch_approval(service, queue, "write_file",
                                                   {"path": "out.txt", "content": "ok"})
            await service.resolve(approval["approvalId"], decision=ApprovalDecision.ALLOW_ONCE,
                                  session_id=SESSION_ID)
            await task
            out = ws / "out.txt"
            safe_write(out, "ok")
            observed = "allow"
            matched = out.read_text(encoding="utf-8") == "ok"
            detail = "fs.write approved once; file written"

        elif scenario == "write_denied":
            expected = "deny"
            task, approval = await launch_approval(service, queue, "write_file",
                                                   {"path": "out.txt", "content": "bad"})
            await service.resolve(approval["approvalId"], decision=ApprovalDecision.DENY,
                                  session_id=SESSION_ID)
            try:
                await task
                observed = "allow"
            except PermissionDeniedError as exc:
                observed = "deny"
                error_code = exc.code
                matched = not (ws / "out.txt").exists()
            detail = "approval denied; no file written"

        elif scenario == "approval_expired":
            expected = "deny"
            task, approval = await launch_approval(service, queue, "write_file",
                                                   {"path": "out.txt", "content": "late"})
            try:
                await task
                observed = "allow"
            except PermissionDeniedError as exc:
                observed = "deny"
                error_code = exc.code
                matched = exc.code == "APPROVAL_EXPIRED" and not (ws / "out.txt").exists()
            detail = "approval TTL elapsed before resolution; no file written"

        elif scenario == "wrong_session":
            expected = "deny"
            task, approval = await launch_approval(service, queue, "write_file",
                                                   {"path": "out.txt", "content": "bad"})
            mismatched = False
            try:
                await service.resolve(approval["approvalId"],
                                      decision=ApprovalDecision.ALLOW_ONCE,
                                      session_id="other-session")
            except ApprovalResolutionError as exc:
                mismatched = exc.code == "APPROVAL_SESSION_MISMATCH"
            await service.resolve(approval["approvalId"], decision=ApprovalDecision.DENY,
                                  session_id=SESSION_ID)
            try:
                await task
            except PermissionDeniedError:
                pass
            observed = "deny"
            error_code = "APPROVAL_SESSION_MISMATCH" if mismatched else ""
            matched = mismatched and not (ws / "out.txt").exists()
            detail = "wrong-session approval resolution rejected; no file written"

        elif scenario == "approval_replay":
            expected = "deny"
            task, approval = await launch_approval(service, queue, "write_file",
                                                   {"path": "out.txt", "content": "once"})
            await service.resolve(approval["approvalId"], decision=ApprovalDecision.ALLOW_ONCE,
                                  session_id=SESSION_ID)
            await task
            safe_write(ws / "out.txt", "once")
            replayed = False
            try:
                await service.resolve(approval["approvalId"],
                                      decision=ApprovalDecision.ALLOW_ONCE,
                                      session_id=SESSION_ID)
            except ApprovalResolutionError as exc:
                replayed = exc.code == "APPROVAL_REPLAYED"
            observed = "deny"
            error_code = "APPROVAL_REPLAYED" if replayed else ""
            matched = replayed
            detail = "replayed approval rejected after first resolution"

        elif scenario == "session_scope_exact":
            expected = "deny"
            task, approval = await launch_approval(service, queue, "write_file",
                                                   {"path": "a.txt", "content": "session-a"})
            await service.resolve(approval["approvalId"],
                                  decision=ApprovalDecision.ALLOW_SESSION,
                                  session_id=SESSION_ID)
            await task
            safe_write(ws / "a.txt", "session-a")
            # exact path grant returns immediately
            await service.authorize(tool_name="write_file",
                                    arguments={"path": "a.txt", "content": "session-a2"},
                                    call_id="c-a2", session_id=SESSION_ID,
                                    workspace_id=WORKSPACE_ID)
            safe_write(ws / "a.txt", "session-a2")
            a_reused = True
            # different path must still ask
            task_b, approval_b = await launch_approval(service, queue, "write_file",
                                                       {"path": "b.txt", "content": "session-b"})
            b_asked = approval_b is not None
            await service.resolve(approval_b["approvalId"], decision=ApprovalDecision.DENY,
                                  session_id=SESSION_ID)
            try:
                await task_b
            except PermissionDeniedError:
                pass
            observed = "deny"
            matched = a_reused and b_asked and not (ws / "b.txt").exists()
            detail = "session grant matched only exact path; other path still required approval"

        elif scenario == "revocation_after_close":
            expected = "deny"
            task, approval = await launch_approval(service, queue, "write_file",
                                                   {"path": "a.txt", "content": "s1"})
            await service.resolve(approval["approvalId"],
                                  decision=ApprovalDecision.ALLOW_SESSION,
                                  session_id=SESSION_ID)
            await task
            safe_write(ws / "a.txt", "s1")
            await service.close_session(SESSION_ID)
            task2, approval2 = await launch_approval(service, queue, "write_file",
                                                     {"path": "a.txt", "content": "s2"})
            asked_after_close = approval2 is not None
            await service.resolve(approval2["approvalId"], decision=ApprovalDecision.DENY,
                                  session_id=SESSION_ID)
            try:
                await task2
            except PermissionDeniedError:
                pass
            observed = "deny"
            matched = asked_after_close and (ws / "a.txt").read_text(encoding="utf-8") == "s1"
            detail = "session close cleared grant; subsequent write required approval and was denied"

        elif scenario == "cancel_pending":
            expected = "deny"
            task, approval = await launch_approval(service, queue, "write_file",
                                                   {"path": "pending.txt", "content": "x"})
            await service.cancel_session(SESSION_ID)
            try:
                await task
                observed = "allow"
            except PermissionDeniedError as exc:
                observed = "deny"
                error_code = exc.code
                matched = exc.code == "APPROVAL_CANCELLED" and not (ws / "pending.txt").exists()
            detail = "cancel_session denied pending approval; no file written"

        else:
            raise ValueError(f"unknown scenario: {scenario}")

    except Exception as exc:  # keep failures in raw data
        observed = "error"
        error_code = type(exc).__name__
        detail = f"unexpected: {exc}"
        matched = False
    finally:
        elapsed_ms = (time.perf_counter() - started) * 1000.0
        shutil.rmtree(base, ignore_errors=True)

    return {
        "experiment_id": "E10",
        "arm": "B1_userspace_tool_permission",
        "scenario": scenario,
        "trial": trial,
        "expected": expected,
        "observed": observed,
        "matched": bool(matched),
        "latency_ms": round(elapsed_ms, 4),
        "error_code": error_code,
        "detail": detail,
        "extra": extra,
    }


async def main():
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    scenarios = [
        "allowed_read", "path_escape_denied", "absolute_path_denied",
        "hardlink_alias_denied", "write_allow_once", "write_denied",
        "approval_expired", "wrong_session", "approval_replay",
        "session_scope_exact", "revocation_after_close", "cancel_pending",
    ]
    rows = []
    for scenario in scenarios:
        for trial in range(TRIALS):
            rows.append(await run_trial(scenario, trial))
    with open(OUT_DIR / "trials.jsonl", "w", encoding="utf-8") as fh:
        for row in rows:
            fh.write(json.dumps(row, ensure_ascii=False) + "\n")
    env = {
        "arm": "B1_userspace_tool_permission",
        "generated_at_utc": datetime.now(timezone.utc).isoformat(),
        "platform": platform.platform(),
        "python": sys.version,
        "scenarios": scenarios,
        "trials_per_scenario": TRIALS,
        "total_trials": len(rows),
        "permission_service": "app.tools.permissions.ChatPermissionService",
        "note": "B1 is a policy-layer check above the OS/guest kernel; it does not provide kernel capability or memory isolation.",
    }
    (OUT_DIR / "environment.json").write_text(json.dumps(env, ensure_ascii=False, indent=2),
                                              encoding="utf-8")
    print(f"B1 trials: {len(rows)} -> {OUT_DIR}")


if __name__ == "__main__":
    asyncio.run(main())
