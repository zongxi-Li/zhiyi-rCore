#!/usr/bin/env python3
"""Run the P11 boot plan on isolated QEMU instances with fresh disk images.

Every row in the plan is one QEMU launch.  Builds are cached by feature set
and source fingerprint; QEMU runs are serial and never use host port forwards.
"""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import re
import select
import shutil
import signal
import subprocess
import sys
import time
from datetime import datetime, timezone

ROOT = Path(__file__).resolve().parents[2]
FEATURE_BITS = {
    "dep-boost": 1 << 0,
    "path-cow": 1 << 1,
    "live-query": 1 << 2,
    "domain-fair": 1 << 3,
    "slice-handoff": 1 << 4,
    "watch-index": 1 << 5,
    "collab-metrics": 1 << 6,
}
FEATURE_ORDER = ["dep-boost", "path-cow", "live-query", "domain-fair",
                 "slice-handoff", "watch-index", "collab-metrics"]
REQUIRED_COLUMNS = [
    "run_id", "attempt", "experiment", "block", "seed", "variant", "case_id",
    "round", "warmup", "op_id", "phase", "status", "errno", "hz", "start_tick",
    "end_tick", "elapsed_ticks", "agents", "files", "subscribers", "chain",
    "pages", "branches", "dirty_pages", "valid_reports", "expected_reports",
    "digest",
]


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def parse_flags(flags):
    tokens = flags.split()
    if "--no-default-features" not in tokens:
        raise ValueError("plan must pass --no-default-features")
    if "--features" not in tokens:
        features = []
    else:
        i = tokens.index("--features")
        if i + 1 >= len(tokens):
            raise ValueError("missing feature list")
        features = [x for x in tokens[i + 1].split(",") if x]
    unknown = [x for x in features if x not in FEATURE_BITS]
    if unknown:
        raise ValueError(f"unknown features: {unknown}")
    if "slice-handoff" in features and not {"domain-fair", "dep-boost"} <= set(features):
        raise ValueError("slice-handoff requires domain-fair and dep-boost")
    mask = 0
    for name in features:
        mask |= FEATURE_BITS[name]
    return sorted(set(features)), mask


def source_fingerprint():
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    status = subprocess.check_output(["git", "status", "--short"], cwd=ROOT, text=True)
    files = subprocess.check_output(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard"], cwd=ROOT, text=True
    ).splitlines()
    hashes = {}
    for rel in sorted(set(files)):
        if not rel or "__pycache__" in rel or rel.startswith("os/target/") or rel.startswith("qemu-7.0.0/"):
            continue
        # Only source/build relevant trees participate in the fingerprint.
        if not (rel.startswith("os/") or rel.startswith("user/") or rel.startswith("abi/")
                or rel.startswith("easy-fs") or rel.startswith("bootloader/")
                or rel.startswith("docs/experiments/p11/plan.py")):
            continue
        p = ROOT / rel
        if p.is_file():
            hashes[rel] = sha256_file(p)
    digest = sha256_bytes(json.dumps(hashes, sort_keys=True).encode())
    return {"head": head, "status": status, "status_sha256": sha256_bytes(status.encode()),
            "sources_sha256": hashes, "fingerprint": digest}


def host_snapshot():
    def read(name, max_bytes=8192):
        try:
            return Path(name).read_text(errors="replace")[:max_bytes]
        except OSError:
            return None
    try:
        qemus = subprocess.check_output(
            ["ps", "-eo", "pid,pcpu,pmem,etimes,args"], text=True, stderr=subprocess.DEVNULL
        ).splitlines()
        qemus = [line for line in qemus if "qemu-system-riscv64" in line and "ps -eo" not in line]
    except Exception:
        qemus = []
    return {
        "uname": os.uname()._asdict() if hasattr(os.uname(), "_asdict") else list(os.uname()),
        "cpu_count": os.cpu_count(),
        "loadavg": read("/proc/loadavg", 200),
        "meminfo": read("/proc/meminfo", 4096),
        "cgroup_cpu_max": read("/sys/fs/cgroup/cpu.max", 200),
        "cgroup_memory_max": read("/sys/fs/cgroup/memory.max", 200),
        "qemu_processes": qemus[:20],
    }


def tool_versions():
    def cap(args):
        try:
            out = subprocess.check_output(args, cwd=ROOT, text=True,
                                          stderr=subprocess.STDOUT).strip()
            return out
        except Exception as e:
            return f"unavailable: {e}"
    return {
        "rustc": cap(["rustc", "-Vv"]),
        "cargo": cap(["cargo", "-V"]),
        "qemu": cap(["qemu-system-riscv64", "--version"]),
        "python": sys.version,
    }


def build_variant(build_root, flags, mask, fp, timeout=1800):
    features, _ = parse_flags(flags)
    key = sha256_bytes((flags + "|" + fp["fingerprint"]).encode())[:16]
    dest = build_root / key
    manifest_path = dest / "build.json"
    kernel = dest / "os.bin"
    fs_img = dest / "fs.img"
    if manifest_path.is_file() and kernel.is_file() and fs_img.is_file():
        try:
            old = json.loads(manifest_path.read_text())
            if (old.get("collab_flags") == flags and old.get("fingerprint") == fp["fingerprint"]
                    and old.get("kernel_sha256") == sha256_file(kernel)
                    and old.get("fs_base_sha256") == sha256_file(fs_img)):
                return old
        except Exception:
            pass
    dest.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ)
    env["COLLAB_FLAGS"] = flags
    env.pop("OSCODE", None)
    env.pop("TEST", None)
    started = datetime.now(timezone.utc).isoformat()
    t0 = time.monotonic()
    log_path = dest / "build.log"
    with log_path.open("wb") as log:
        proc = subprocess.run(
            ["make", "-C", "os", "build", f"KERNEL_BIN={kernel}", f"FS_IMG={fs_img}"],
            cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT, timeout=timeout,
        )
    if proc.returncode != 0 or not kernel.is_file() or not fs_img.is_file():
        tail = log_path.read_text(errors="replace")[-3000:]
        raise RuntimeError(f"build failed for {flags}: rc={proc.returncode}\n{tail}")
    guest_bins = {}
    user_bin_dir = ROOT / "user/target/riscv64gc-unknown-none-elf/release"
    for name in ("agent_p11", "agent_p11.o"):
        p = user_bin_dir / name
        if p.is_file():
            guest_bins[name] = sha256_file(p)
    result = {
        "collab_flags": flags,
        "features": features,
        "mask": mask,
        "fingerprint": fp["fingerprint"],
        "head": fp["head"],
        "built_at_utc": started,
        "build_seconds": round(time.monotonic() - t0, 3),
        "rustc": tool_versions()["rustc"],
        "qemu": tool_versions()["qemu"],
        "kernel_path": str(kernel),
        "kernel_sha256": sha256_file(kernel),
        "fs_base_sha256": sha256_file(fs_img),
        "guest_binaries_sha256": guest_bins,
    }
    manifest_path.write_text(json.dumps(result, indent=2) + "\n")
    return result


def parse_kv_line(line):
    parts = line.split()
    out = {"_marker": parts[0]}
    for item in parts[1:]:
        if "=" in item:
            k, v = item.split("=", 1)
            out[k] = v
    return out


def easyfs_extract(image_path, target_name):
    """Read one root-level file from an EasyFS image (read-only)."""
    import struct
    data = Path(image_path).read_bytes()
    if len(data) < 512:
        return None
    magic, total, ibm, iarea, dbm, darea = struct.unpack_from("<6I", data, 0)
    if magic != 0x3B800001:
        return None
    inode_start = 1 + ibm
    data_start = 1 + ibm + iarea + dbm
    inode_size = 128
    inodes_per_block = 512 // inode_size
    def block(bid):
        return data[bid * 512:(bid + 1) * 512]
    def inode_at(iid):
        blk = inode_start + iid // inodes_per_block
        off = (iid % inodes_per_block) * inode_size
        b = block(blk)
        size = struct.unpack_from("<I", b, off)[0]
        direct = list(struct.unpack_from("<28I", b, off + 4))
        indirect1, indirect2 = struct.unpack_from("<II", b, off + 4 + 28 * 4)
        return size, direct, indirect1, indirect2
    def inode_blocks(iid):
        size, direct, indirect1, indirect2 = inode_at(iid)
        n = (size + 511) // 512
        out = []
        for i in range(n):
            if i < 28:
                out.append(direct[i])
            elif i < 28 + 128:
                idx = i - 28
                b = block(indirect1)
                out.append(struct.unpack_from("<I", b, idx * 4)[0])
            else:
                last = i - 28 - 128
                a = last // 128
                c = last % 128
                b2 = block(indirect2)
                inner = struct.unpack_from("<I", b2, a * 4)[0]
                b1 = block(inner)
                out.append(struct.unpack_from("<I", b1, c * 4)[0])
        return size, out
    def read_inode(iid):
        size, blocks = inode_blocks(iid)
        raw = b"".join(block(b) for b in blocks)
        return raw[:size]
    root_size, _, _, _ = inode_at(0)
    root = read_inode(0)
    for off in range(0, len(root), 32):
        ent = root[off:off + 32]
        if len(ent) < 32:
            break
        raw_name = ent[:28].split(b"\0", 1)[0]
        try:
            name = raw_name.decode()
        except UnicodeDecodeError:
            continue
        iid = struct.unpack_from("<I", ent, 28)[0]
        if name == target_name:
            return read_inode(iid)
    return None


def program_timeout(experiment, base):
    # E4 catalog construction and E1 fairness sweeps are the longest workloads.
    if experiment == "E4":
        return max(base, 1800)
    return base


def run_one(row, out_root, build, fp, timeout):
    experiment = row["experiment"]
    run_id = row["run_id"]
    row_dir = out_root / experiment / run_id
    row_dir.mkdir(parents=True, exist_ok=True)
    attempt = 1
    if row_dir.exists():
        existing = []
        for p in row_dir.iterdir():
            if p.is_dir() and p.name.startswith("attempt-"):
                try:
                    existing.append(int(p.name.split("-", 1)[1]))
                except ValueError:
                    pass
        attempt = max(existing, default=0) + 1
    attempt_dir = row_dir / f"attempt-{attempt}"
    attempt_dir.mkdir(parents=True, exist_ok=True)

    expected_features, expected_mask = parse_flags(row["collab_flags"])
    qemu_args = [
        "qemu-system-riscv64", "-machine", "virt",
        "-bios", str(ROOT / "bootloader/rustsbi-qemu.bin"),
        "-serial", "stdio", "-display", "none",
        "-device", f"loader,file={build['kernel_path']},addr=0x80200000",
        "-drive", f"file={attempt_dir / 'disk.img'},if=none,format=raw,id=x0",
        "-device", "virtio-blk-device,drive=x0",
        "-device", "virtio-gpu-device",
        "-device", "virtio-keyboard-device",
        "-device", "virtio-mouse-device",
        "-device", "virtio-net-device,netdev=net0",
        "-netdev", "user,id=net0",
    ]
    # Fresh copy of the read-only build image for every boot.
    shutil.copyfile(Path(build["kernel_path"]).with_name("fs.img"), attempt_dir / "disk.img")
    disk_before = sha256_file(attempt_dir / "disk.img")
    version_info = tool_versions()
    env_before = host_snapshot()
    manifest = {
        "run_id": run_id,
        "attempt": attempt,
        "plan_row": row,
        "experiment": experiment,
        "block": int(row["block"]),
        "seed": int(row["seed"]),
        "variant": row["variant"],
        "collab_flags": row["collab_flags"],
        "features": expected_features,
        "expected_mask": expected_mask,
        "source_fingerprint": fp["fingerprint"],
        "source_head": fp["head"],
        "source_status_sha256": fp["status_sha256"],
        "source_manifest": "batch-sources.sha256",
        "kernel_sha256": build["kernel_sha256"],
        "kernel_path": build["kernel_path"],
        "fs_base_sha256": build["fs_base_sha256"],
        "guest_binaries_sha256": build["guest_binaries_sha256"],
        "disk_before_sha256": disk_before,
        "disk_after_sha256": None,
        "disk_kept": False,
        "qemu_args": qemu_args,
        "qemu_version": version_info["qemu"],
        "rustc": version_info["rustc"],
        "cargo": version_info["cargo"],
        "host_before": env_before,
        "host_after": None,
        "started_at_utc": datetime.now(timezone.utc).isoformat(),
        "finished_at_utc": None,
        "wall_seconds": None,
        "exit_code": None,
        "timed_out": False,
        "failure_reason": None,
        "input_digest": sha256_bytes(
            f"{experiment}|{row['seed']}|{experiment == 'E3' and 'P1,8,16' or ''}".encode()
        ),
    }
    cmd = f"agent_p11 {experiment} {row['seed']}\n".encode()
    log_path = attempt_dir / "serial.log"
    output = bytearray()
    timed_out = False
    failure_reason = None
    exit_code = None
    t0 = time.monotonic()
    proc = subprocess.Popen(
        qemu_args, cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT, start_new_session=True,
    )
    sent = False
    prompt_at_send = 0
    deadline = time.monotonic() + program_timeout(experiment, timeout)
    try:
        with log_path.open("wb") as log:
            while True:
                if time.monotonic() >= deadline:
                    timed_out = True
                    failure_reason = "timeout"
                    break
                r, _, _ = select.select([proc.stdout], [], [], 0.2)
                if not r:
                    if proc.poll() is not None:
                        break
                    continue
                chunk = os.read(proc.stdout.fileno(), 65536)
                if not chunk:
                    break
                log.write(chunk)
                log.flush()
                output.extend(chunk)
                tail = output[-len(chunk)-256:]
                if not sent and b">> " in tail:
                    time.sleep(0.08)
                    for byte in cmd:
                        proc.stdin.write(bytes([byte]))
                        proc.stdin.flush()
                        time.sleep(0.003)
                    sent = True
                    prompt_at_send = len(output)
                elif sent and (b">> " in tail and b">> " in output[max(prompt_at_send,len(output)-len(chunk)-4):]
                               or b"Panicked at" in tail or b"panicked at" in tail):
                    break
    finally:
        if proc.poll() is None:
            try:
                os.killpg(proc.pid, signal.SIGTERM)
                proc.wait(timeout=5)
            except Exception:
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except Exception:
                    pass
                try:
                    proc.wait(timeout=5)
                except Exception:
                    pass
    exit_code = proc.poll()
    wall = round(time.monotonic() - t0, 3)
    disk_after = sha256_file(attempt_dir / "disk.img")
    text = bytes(output).decode("utf-8", "replace")
    lines = text.splitlines()
    begins, samples, verifies, ends = [], [], [], []
    # E4 stores its high-rate per-update rows in an EasyFS file to avoid
    # dominating the measurement with SBI UART traps.  Extract it read-only.
    guest_raw = easyfs_extract(attempt_dir / "disk.img", "p11_e4.tsv")
    if guest_raw:
        (attempt_dir / "guest_raw.tsv").write_bytes(guest_raw)
        for line in guest_raw.decode("utf-8", "replace").splitlines():
            line = line.strip()
            if line.startswith("P11_SAMPLE "):
                samples.append(parse_kv_line(line))
    errors = []
    seen_ended = False
    for line in lines:
        line = line.strip()
        if line.startswith("P11_BEGIN "):
            begins.append(parse_kv_line(line))
        elif line.startswith("P11_SAMPLE "):
            samples.append(parse_kv_line(line))
        elif line.startswith("P11_VERIFY "):
            verifies.append(parse_kv_line(line))
        elif line.startswith("P11_ERROR"):
            errors.append(line)
        elif line.startswith("P11_END "):
            ends.append(parse_kv_line(line))
        if line.startswith("P11_END "):
            seen_ended = True
        if re.search(r"panicked at|Panicked|kernel panic|KERNEL PANIC", line):
            errors.append("panic: " + line[:200])
    has_end = bool(ends)
    end_ok = bool(ends) and all(e.get("exit") == "0" and e.get("domain_release") == "0"
                               for e in ends)
    begin_ok = bool(begins)
    actual_masks = []
    for b in begins:
        actual_masks.append(b.get("mask"))
        if b.get("experiment") != experiment:
            errors.append(f"begin experiment mismatch {b.get('experiment')}")
        if b.get("seed") != str(row["seed"]):
            errors.append(f"begin seed mismatch {b.get('seed')}")
        try:
            if int(b.get("mask", "-1")) != expected_mask:
                errors.append(f"feature mask mismatch mask={b.get('mask')} expected={expected_mask}")
            got_features = sorted(x for x in b.get("features", "").split(",") if x)
            if got_features != expected_features:
                errors.append(f"feature list mismatch {got_features} != {expected_features}")
        except ValueError:
            errors.append("invalid mask in P11_BEGIN")
    if not begins:
        errors.append("missing P11_BEGIN")
    verify_ok = bool(verifies) and all(v.get("status") == "ok" for v in verifies)
    if not verifies:
        errors.append("missing P11_VERIFY")
    if experiment == "E3" and len(verifies) != 3:
        errors.append(f"E3 expected 3 per-page verifies, got {len(verifies)}")
    for v in verifies:
        if v.get("status") != "ok":
            errors.append(f"verify failed: {v}")
    if not samples:
        errors.append("missing samples")
    for sample in samples:
        if (sample.get("status") != "ok" or sample.get("seed") != str(row["seed"])
                or sample.get("experiment") != experiment or int(sample.get("hz", 0)) <= 0):
            errors.append("invalid sample: " + str(sample)[:320])
            break
    expected_count = {"E1": 36 if row["variant"] == "fair" else 12,
                      "E2": 66, "E3": 180, "E4": 10514 if row["variant"] == "live" else 10321,
                      "E5": 883, "E6": 36, "E7": 6}
    if experiment in expected_count and len(samples) != expected_count[experiment]:
        errors.append(f"sample count {len(samples)} != {expected_count[experiment]}")
    if experiment == "E7" and any(s.get("history_ok") != "1" or s.get("valid_reports") != "4"
                                  or s.get("branch_results") != "16" for s in samples):
        errors.append("incomplete workflow or parent history mismatch")
    if experiment == "SOAK":
        gauges = ("frames","domains","agents","caps","waits","plans","subs","snapshots","beats")
        if not samples or int(samples[-1]["elapsed_ms"]) < 1800000:
            errors.append("incomplete soak")
        for key in gauges:
            if len({s[key] for s in samples}) != 1:
                errors.append(f"soak drift: {key}")
    if not has_end:
        errors.append("missing P11_END")
        failure_reason = failure_reason or "missing_end"
    if has_end and not end_ok:
        errors.append("P11_END exit/domain_release nonzero")
    if not sent:
        errors.append("command was never sent")
    if timed_out:
        errors.append("timeout")
    if exit_code is not None and exit_code not in (0, -15, -9, 137, 143) and not errors:
        errors.append(f"unexpected qemu exit {exit_code}")
    if errors:
        failure_reason = failure_reason or "; ".join(errors[:5])
    passed = (not timed_out and has_end and end_ok and begin_ok and verify_ok and not errors
              and len(samples) > 0)


    # Write samples.csv in a stable superset schema.
    extra_keys = []
    for s in samples:
        extra_keys.extend(k for k in s if k not in REQUIRED_COLUMNS and k != "_marker")
    extra_keys = sorted(set(extra_keys))
    columns = REQUIRED_COLUMNS + extra_keys
    with (attempt_dir / "samples.csv").open("w", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=columns, lineterminator="\n",
                                extrasaction="ignore")
        writer.writeheader()
        for s in samples:
            out = {c: "NA" for c in columns}
            out.update({k: v for k, v in s.items() if k != "_marker"})
            out["run_id"] = run_id
            out["attempt"] = str(attempt)
            out["experiment"] = experiment
            out["block"] = row["block"]
            out["seed"] = row["seed"]
            out["variant"] = row["variant"]
            writer.writerow(out)
    checks = {
        "passed": passed,
        "experiment": experiment,
        "run_id": run_id,
        "attempt": attempt,
        "expected_mask": expected_mask,
        "expected_features": expected_features,
        "actual_masks": actual_masks,
        "begin_lines": len(begins),
        "verify_lines": len(verifies),
        "verify_ok": verify_ok,
        "sample_count": len(samples),
        "has_end": has_end,
        "end_ok": end_ok,
        "timed_out": timed_out,
        "errors": errors,
        "failure_reason": failure_reason,
        "hz": next((s.get("hz") for s in samples if s.get("hz") not in (None, "NA")), "NA"),
    }
    (attempt_dir / "checks.json").write_text(json.dumps(checks, indent=2) + "\n")
    disk_kept = not passed
    if not disk_kept:
        try:
            (attempt_dir / "disk.img").unlink()
        except OSError:
            pass
    manifest.update({
        "host_after": host_snapshot(),
        "finished_at_utc": datetime.now(timezone.utc).isoformat(),
        "wall_seconds": wall,
        "exit_code": exit_code,
        "timed_out": timed_out,
        "failure_reason": failure_reason,
        "disk_after_sha256": disk_after,
        "disk_kept": disk_kept,
        "passed": passed,
        "serial_sha256": sha256_file(log_path),
        "begin_records": begins,
        "verify_records": verifies,
        "end_records": ends,
    })
    (attempt_dir / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    return {"run_id": run_id, "attempt": attempt, "passed": passed,
            "failure_reason": failure_reason, "wall_seconds": wall,
            "attempt_dir": str(attempt_dir), "checks": checks}


def resume_done(row_dir, fp, build):
    if not row_dir.is_dir():
        return None
    for p in sorted(row_dir.iterdir()):
        if not (p.is_dir() and p.name.startswith("attempt-")):
            continue
        mp, cp = p / "manifest.json", p / "checks.json"
        if not (mp.is_file() and cp.is_file()):
            continue
        try:
            m = json.loads(mp.read_text())
            c = json.loads(cp.read_text())
        except Exception:
            continue
        if (c.get("passed") and m.get("source_fingerprint") == fp["fingerprint"]
                and m.get("kernel_sha256") == build["kernel_sha256"]
                and m.get("expected_mask") == build["mask"]):
            return p
    return None


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--plan", required=True, type=Path)
    p.add_argument("--out", required=True, type=Path)
    p.add_argument("--only", default="", help="comma separated experiment ids, e.g. E3,E4")
    p.add_argument("--resume", action="store_true")
    p.add_argument("--timeout", type=int, default=900, help="per-boot wall timeout seconds")
    p.add_argument("--no-build", action="store_true", help=argparse.SUPPRESS)
    args = p.parse_args()
    out_root = args.out.resolve()
    out_root.mkdir(parents=True, exist_ok=True)
    only = {x.strip() for x in args.only.split(",") if x.strip()}
    with args.plan.open(newline="") as f:
        rows = list(csv.DictReader(f))
    if only:
        unknown = only - {r["experiment"] for r in rows}
        if unknown:
            p.error(f"experiments not present in plan: {sorted(unknown)}")
        rows = [r for r in rows if r["experiment"] in only]
    fp = source_fingerprint()
    versions = tool_versions()
    (out_root / "batch-sources.sha256").write_text(
        "".join(f"{v}  {k}\n" for k, v in sorted(fp["sources_sha256"].items()))
    )
    (out_root / "batch.json").write_text(json.dumps({
        "plan": str(args.plan.resolve()),
        "only": sorted(only),
        "source_fingerprint": fp["fingerprint"],
        "head": fp["head"],
        "status_sha256": fp["status_sha256"],
        "versions": versions,
        "started_at_utc": datetime.now(timezone.utc).isoformat(),
        "rows_total": len(rows),
    }, indent=2) + "\n")
    build_root = ROOT / "os/target/p11-build-cache"
    build_root.mkdir(parents=True, exist_ok=True)
    builds = {}
    results = []
    skipped = 0
    for idx, row in enumerate(rows, 1):
        experiment, run_id = row["experiment"], row["run_id"]
        flags = row["collab_flags"]
        features, mask = parse_flags(flags)
        build = builds.get(flags)
        if build is None:
            if args.no_build:
                raise SystemExit("--no-build requires cached build")
            build = build_variant(build_root, flags, mask, fp)
            builds[flags] = build
        row_dir = out_root / experiment / run_id
        if args.resume:
            done = resume_done(row_dir, fp, build)
            if done is not None:
                skipped += 1
                print(json.dumps({"run_id": run_id, "attempt": done.name,
                                  "passed": True, "skipped": True}), flush=True)
                results.append({"run_id": run_id, "skipped": True, "passed": True,
                                "attempt_dir": str(done)})
                continue
        try:
            result = run_one(row, out_root, build, fp, args.timeout)
        except Exception as e:
            # Preserve a failure record even when launching/building breaks.
            attempt = max([int(p.name[8:]) for p in row_dir.glob("attempt-*") if p.name[8:].isdigit()] or [0]) + 1
            d = row_dir / f"attempt-{attempt}"
            d.mkdir(parents=True, exist_ok=True)
            err = {"passed": False, "errors": [f"driver exception: {e}"], "failure_reason": str(e)}
            (d / "checks.json").write_text(json.dumps(err, indent=2) + "\n")
            (d / "samples.csv").write_text(",".join(REQUIRED_COLUMNS) + "\n")
            (d / "serial.log").write_text("")
            result = {"run_id": run_id, "attempt": attempt, "passed": False,
                      "failure_reason": str(e), "attempt_dir": str(d)}
        results.append(result)
        print(json.dumps({"index": idx, "total": len(rows), **result}), flush=True)
    passed = sum(1 for r in results if r.get("passed"))
    failed = [r for r in results if not r.get("passed")]
    summary = {
        "rows": len(rows),
        "passed": passed,
        "failed": len(failed),
        "skipped": skipped,
        "failures": failed,
        "finished_at_utc": datetime.now(timezone.utc).isoformat(),
        "source_fingerprint": fp["fingerprint"],
    }
    (out_root / "batch-summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps({"summary": {k: summary[k] for k in ("rows", "passed", "failed", "skipped")}}), flush=True)
    return 0 if not failed else 1


if __name__ == "__main__":
    raise SystemExit(main())
