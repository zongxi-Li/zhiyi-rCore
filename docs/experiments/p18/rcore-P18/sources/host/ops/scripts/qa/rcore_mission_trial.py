"""P14-17 paired QEMU trial. No API key or persistent Guest is used."""
import argparse
import asyncio
import csv
import hashlib
import statistics
import subprocess
import sys
import time
from pathlib import Path
from unittest.mock import AsyncMock, patch

ROOT = Path(__file__).resolve().parents[3]
sys.path[:0] = [str(ROOT / path) for path in ("apps/agent", "apps/agentOS/src", "apps/agentOS", ".")]

from app.config import settings
from app.tools.guest_patrol import Patrol
from app.tools.patrol_guest import demo_guest
from app.tools.team_planner import TeamPlan, discover_team

IMAGE = "rcore-oscode-guest:p1417"
DATA = {"healthy": ["ready"] * 3, "mixed": ["missing", "ready", "alert"]}


async def sample(block, case, fixed):
    needs = ("triage", "count", "verify", "save") if fixed else ("triage", "count", "save")
    plan = TeamPlan("scheduler", needs, False)
    async with demo_guest(verify=True) as backend:
        boot = (await backend.call("system.ping"))["boot_id"]
        catalog = await discover_team(backend, boot)
        for name, value in zip(("alpha", "beta", "gamma"), DATA[case]):
            file = (await backend.call("file.create", {"name": name}, side_effect=True))["result"]
            await backend.call("file.write_text", {"file_id": file["file_id"],
                               "content": "scheduler=" + value}, side_effect=True)
        verified_reports = []

        def capture(event, payload):
            if event == "report":
                verified_reports.append(payload)

        runner = Patrol(backend, plan, {}, capture)
        with patch("app.tools.guest_patrol.decide", AsyncMock(return_value="scheduler")):
            start = time.perf_counter()
            await runner.run(boot, catalog)
            elapsed = (time.perf_counter() - start) * 1000
        report, = verified_reports
        members = report["members"]
        verified = fixed or case == "mixed"
        if (len(members) != 5 + int(verified) or not all(m["released"] and m["registered"] for m in members)
                or bool(report.get("verified")) != verified
                or report["queue"] != ([2, 0] if case == "mixed" else [])
                or report["delegation"]["decision"] != ("accepted" if verified else "skipped")):
            raise RuntimeError("inconsistent trial receipt")
        return dict(block=block, case=case, policy="fixed" if fixed else "auto", boot=boot,
                    elapsed_ms=round(elapsed, 3), launches=len(members), released=sum(m["released"] for m in members),
                    decision=report["delegation"]["decision"], request=report["delegation"]["request"],
                    report_sha256=hashlib.sha256(report["body"].encode()).hexdigest())


async def main(args):
    if args.blocks < 1:
        raise ValueError("blocks must be positive")
    settings.RCORE_VERIFY_DEMO_IMAGE = IMAGE
    image = subprocess.check_output(["docker", "inspect", "--type=image", "-f", "{{.Id}}", IMAGE], text=True).strip()
    rows = []
    with args.output.open("x", encoding="utf8", newline="") as f:
        for block in range(1, args.blocks + 1):
            for case in DATA:
                for fixed in ([False, True] if block % 2 else [True, False]):
                    row = await sample(block, case, fixed)
                    row["image"] = image
                    if not rows:
                        writer = csv.DictWriter(f, fieldnames=list(row), lineterminator="\n")
                        writer.writeheader()
                    writer.writerow(row)
                    f.flush()
                    rows.append(row)
                    print(block, case, row["policy"], row["elapsed_ms"], flush=True)
                if rows[-1]["report_sha256"] != rows[-2]["report_sha256"]:
                    raise RuntimeError("paired outputs differ")
    if len({r["boot"] for r in rows}) != len(rows):
        raise RuntimeError("reused Guest")
    for case in DATA:
        series = {p: [r["elapsed_ms"] for r in rows if r["case"] == case and r["policy"] == p]
                  for p in ("auto", "fixed")}
        print(case, "median ms, auto / fixed / paired auto minus fixed",
              *(statistics.median(v) for v in series.values()),
              statistics.median(a - b for a, b in zip(series["auto"], series["fixed"])))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--blocks", type=int, default=6)
    parser.add_argument("--output", type=Path, required=True)
    asyncio.run(main(parser.parse_args()))
