"""P18 E4/E6 formal batch driver.

Runs in the isolated Docker build container after probe_p18.py patched a
throwaway copy of the tree and built /tmp/k.bin + /tmp/k.img.

Outputs under /results:
  samples.csv  one row per (block, study, case, mode, rtt_ms)
  checks.log   negative protocol checks (invalid inline plans rejected)
  sources.sha256, images.sha256, version, build.log copied by run.sh
"""
import csv
import re
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "acg"))
import run  # noqa: E402

# Host-side schedule used only by host/pack modes and inline plan encoding.
BATCHES = {
    "chain": [1 << i for i in range(8)],
    "diamond": [1, 6, 8],
    "strict": [1, 6, 8, 16],
    "wide": [1, 102, 24, 128, 256],
    "patrol": [1, 14, 16, 32, 64],
}
CORE_CASES = list(BATCHES)
CORE_MODES = ["serial", "host", "pack", "inline", "b2", "k"]
RTT_LEVELS = [0, 1, 5, 10, 20, 50]
RTT_MODES = ["host", "pack", "inline"]
RTT_CASE = "strict"

OUT = Path("/results")
KERNEL = "/tmp/k.bin"
IMAGE = "/tmp/k.img"


def plan_code(case):
    return "in-" + "".join(
        chr(65 + ((mask >> n) & 15)) for mask in BATCHES[case] for n in (8, 4, 0)
    )


class Tap:
    """Log tap that answers the NEXT handshake after an optional delay."""

    def __init__(self, log, state):
        self.log = log
        self.state = state
        self.pending = bytearray()

    def write(self, data):
        self.log.write(data)
        self.pending.extend(data)
        match = re.search(rb"NEXT (\d+) (\d+)!", self.pending)
        if not match:
            return
        state = self.state
        assert state["mode"] in ("host", "pack"), state
        done, staged = map(int, match.groups())
        seq = BATCHES[state["case"]]
        assert (done | staged) == sum(seq[: state["exchanges"]])
        masks = seq if state["mode"] == "pack" else [seq[state["exchanges"]]]
        if state["rtt_ms"]:
            time.sleep(state["rtt_ms"] / 1000.0)
        state["proc"].stdin.write(
            bytes(65 + ((mask >> n) & 15) for mask in masks for n in (8, 4, 0))
        )
        state["proc"].stdin.flush()
        state["exchanges"] += 1
        self.pending.clear()

    def flush(self):
        self.log.flush()


def boot(block, commands):
    """One cold QEMU boot per block; every command shares that boot."""
    out = OUT / "boots" / str(block)
    out.mkdir(parents=True, exist_ok=True)
    import shutil
    import subprocess
    import tempfile

    with tempfile.TemporaryDirectory() as tmp, (out / "serial.log").open("wb") as log:
        disk = Path(tmp) / "disk.img"
        shutil.copyfile(IMAGE, disk)
        args = [
            "qemu-system-riscv64", "-machine", "virt", "-smp", "1",
            "-bios", str(run.ROOT / "bootloader/rustsbi-qemu.bin"),
            "-serial", "stdio", "-display", "none", "-monitor", "none",
            "-device", f"loader,file={KERNEL},addr=0x80200000",
            "-drive", f"file={disk},if=none,format=raw,id=x0",
            "-device", "virtio-blk-device,drive=x0",
            "-device", "virtio-gpu-device",
            "-device", "virtio-keyboard-device",
            "-device", "virtio-mouse-device",
            "-device", "virtio-net-device,netdev=net0",
            "-netdev", "user,id=net0,restrict=on",
        ]
        proc = subprocess.Popen(
            args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, cwd=run.ROOT,
        )
        state = {"proc": proc, "mode": None, "case": None, "rtt_ms": 0,
                 "exchanges": 0}
        try:
            run.read_prompt(proc, log, 45)
            for item in commands:
                cmd, meta = item
                state.update(mode=meta["mode"], case=meta["case"],
                             rtt_ms=meta["rtt_ms"], exchanges=0)
                tap = Tap(log, state)
                rtt = meta["rtt_ms"] / 1000.0
                start = time.perf_counter()
                if rtt:
                    time.sleep(rtt)
                for byte in (cmd + "\n").encode():
                    proc.stdin.write(bytes([byte]))
                    proc.stdin.flush()
                    time.sleep(0.003)
                text = run.read_prompt(proc, tap, 45)
                wall_ms = (time.perf_counter() - start) * 1000.0
                yield cmd, meta, text, wall_ms, state["exchanges"]
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def command_plan(block, rtt_blocks):
    """Yield (command, meta) for the core E4/E6 study and the RTT sensitivity."""
    # ---- core multi-baseline study: 5 graphs x 6 modes, order rotated ----
    for offset in range(len(CORE_CASES)):
        case = CORE_CASES[(offset + block) % len(CORE_CASES)]
        pos = block % len(CORE_MODES)
        for mode in CORE_MODES[pos:] + CORE_MODES[:pos]:
            code = plan_code(case) if mode == "inline" else mode
            yield f"acg_bench {case} {code} 1", dict(
                study="core", case=case, mode=mode, code=code, rtt_ms=0,
            )
    # ---- Bridge RTT sensitivity (exploratory, separate study column) ----
    if block < rtt_blocks:
        for level in RTT_LEVELS:
            pos = (block + level) % len(RTT_MODES)
            for mode in RTT_MODES[pos:] + RTT_MODES[:pos]:
                code = plan_code(RTT_CASE) if mode == "inline" else mode
                yield f"acg_bench {RTT_CASE} {code} 1", dict(
                    study="rtt", case=RTT_CASE, mode=mode, code=code,
                    rtt_ms=level,
                )


def parse_sample(text, meta):
    lines = [l for l in text.splitlines() if l.startswith("ACG_SAMPLE ")]
    assert len(lines) == 1 and "exit=0 domain_release=0" in text, (
        meta, text[-1500:])
    row = dict(t.split("=") for t in lines[0].split()[1:])
    assert all(row[k] in ("1", "true") for k in ("ok", "balanced")), (meta, row)
    assert row["error"] == "0", (meta, row)
    assert row["case"] == meta["case"] and row["mode"] == meta["code"], (
        meta, row)
    assert row["spawned"] == row["reaped"], (meta, row)
    prep, = re.findall(r"PREP (\d+)", text)
    delay, misses, hz = map(
        int, re.findall(r"E3_DELAY ticks=(\d+) misses=(\d+) hz=(\d+)", text)[0])
    assert hz == int(row["hz"]) > 0
    return row, prep, delay, misses


def main():
    blocks = int(sys.argv[1]) if len(sys.argv) > 1 else 30
    rtt_blocks = int(sys.argv[2]) if len(sys.argv) > 2 else 10
    assert blocks >= 1 and 0 <= rtt_blocks <= blocks
    OUT.mkdir(parents=True, exist_ok=True)
    fields = ("block study case mode code rtt_ms ms wall_ms exchanges waits joins "
              "spawned result prep_ms delivery_us misses ticks hz").split()
    with (OUT / "samples.csv").open("w", newline="") as file:
        writer = csv.DictWriter(file, fieldnames=fields, lineterminator="\n")
        writer.writeheader()
        for block in range(blocks):
            print("boot", block, flush=True)
            for cmd, meta, text, wall_ms, exchanges in boot(
                block, command_plan(block, rtt_blocks)
            ):
                row, prep, delay, misses = parse_sample(text, meta)
                expected = (
                    len(BATCHES[meta["case"]]) if meta["mode"] == "host"
                    else int(meta["mode"] == "pack")
                )
                assert exchanges == expected, (meta, exchanges, expected)
                hz = int(row["hz"])
                writer.writerow({
                    "block": block, "study": meta["study"],
                    "case": meta["case"], "mode": meta["mode"],
                    "code": meta["code"], "rtt_ms": meta["rtt_ms"],
                    "ms": round(1000.0 * int(row["ticks"]) / hz, 4),
                    "wall_ms": round(wall_ms, 3),
                    "exchanges": exchanges, "waits": row["waits"],
                    "joins": row["joins"], "spawned": row["spawned"],
                    "result": row["result"],
                    "prep_ms": round(1000.0 * int(prep) / hz, 4),
                    "delivery_us": round(1e6 * delay / hz, 3),
                    "misses": misses,
                    "ticks": row["ticks"], "hz": hz,
                })
                file.flush()
    # Negative protocol checks: malformed inline plans must be rejected
    # before any worker is spawned (spawned=0, error=-22, domain released).
    bad = [
        "acg_bench diamond in-AAC 1",
        "acg_bench diamond in-AAB 1",
        "acg_bench diamond in-AABAAGAAIAAB 1",
    ]
    log = (OUT / "checks.log").open("w")
    for cmd in bad:
        for got, meta, text, wall_ms, exchanges in boot(
            999, [(cmd, dict(study="check", case="diamond", mode="inline",
                              code=cmd.split()[2], rtt_ms=0))]
        ):
            line, = [l for l in text.splitlines() if l.startswith("ACG_SAMPLE ")]
            row = dict(t.split("=") for t in line.split()[1:])
            assert row["spawned"] == "0" and row["reaped"] == "0"
            assert row["error"] == "-22" and row["metrics"] == "1"
            assert "domain_release=0" in text
            log.write(f"OK {cmd}: rejected before dispatch, spawned=0 error=-22\n")
    log.close()
    print("done", blocks, "blocks;", "rtt blocks", rtt_blocks, flush=True)


if __name__ == "__main__":
    main()
