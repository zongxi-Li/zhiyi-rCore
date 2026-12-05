#!/usr/bin/env python3
"""Rebuild RV64 development images and restart the guest on source changes."""

import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time


OS_DIR = Path(__file__).resolve().parents[1]
ROOT = OS_DIR.parent
PACKAGES = ("os", "user", "easy-fs", "easy-fs-fuse")
WATCHED = (
    "abi",
    "bootloader",
    "rust-toolchain.toml",
    *(f"{pkg}/{name}" for pkg in PACKAGES for name in
      ("src", ".cargo", "Cargo.toml", "Cargo.lock", "build.rs", "Makefile")),
)
POLL_SECONDS = 0.35


def snapshot():
    stamps = {}
    for name in WATCHED:
        root = ROOT / name
        for path in root.rglob("*") if root.is_dir() else (root,):
            try:
                if path.is_file() and not path.name.endswith(("~", ".swp", ".swx")):
                    stat = path.stat()
                    stamps[path] = (stat.st_mtime_ns, stat.st_size, stat.st_ino)
            except FileNotFoundError:
                continue  # Editors can replace a file during the scan.
    return stamps


def stop(process, *, group=False):
    if process is None or process.poll() is not None:
        return

    def send(sig):
        try:
            if group:
                os.killpg(process.pid, sig)
            else:
                process.send_signal(sig)
        except ProcessLookupError:
            pass

    send(signal.SIGTERM)
    try:
        process.wait(timeout=3)
    except subprocess.TimeoutExpired:
        send(signal.SIGKILL)
        process.wait()


def watch(make, qemu, qemu_args, output_dir):
    vm = build = None
    seen = None
    slot = 0
    try:
        while True:
            if vm is not None and vm.poll() is not None:
                return vm.returncode
            current = snapshot()
            if current == seen:
                time.sleep(POLL_SECONDS)
                continue
            if seen is not None:
                time.sleep(POLL_SECONDS)
                if snapshot() != current:
                    continue
            seen = current

            staging = output_dir / str(slot)
            staging.mkdir(exist_ok=True)
            kernel, image = staging / "os.bin", staging / "fs.img"
            print("[watch] Building kernel and guest image", flush=True)
            build = subprocess.Popen(
                [make, "watch-build", f"KERNEL_BIN={kernel}", f"FS_IMG={image}"],
                cwd=OS_DIR,
                stdin=subprocess.DEVNULL,
                start_new_session=True,
            )
            status = build.wait()
            build = None
            if status != 0:
                print("[watch] Build failed. Waiting for another save.", flush=True)
                continue
            if vm is not None and vm.poll() is not None:
                return vm.returncode
            if snapshot() != seen:
                continue
            stop(vm)
            print("[watch] Starting QEMU with the new build", flush=True)
            args = [
                arg.replace("@WATCH_KERNEL@", str(kernel)).replace("@WATCH_IMAGE@", str(image))
                for arg in qemu_args
            ]
            vm = subprocess.Popen([qemu, *args], cwd=OS_DIR)
            slot = 1 - slot
    finally:
        stop(build, group=True)
        stop(vm)


def interrupt(_signum, _frame):
    raise KeyboardInterrupt


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, interrupt)
    try:
        with tempfile.TemporaryDirectory(prefix="rcore-watch-") as directory:
            sys.exit(watch(sys.argv[1], sys.argv[2], sys.argv[3:], Path(directory)))
    except KeyboardInterrupt:
        pass
