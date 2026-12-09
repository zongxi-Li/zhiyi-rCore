"""Start and retire only the QEMU container owned by this OScode process."""

from contextlib import contextmanager
from pathlib import Path
import re
import subprocess
import uuid


def docker(*args, timeout=25, check=True):
    result = subprocess.run(
        ["docker", *args], capture_output=True, text=True, encoding="utf-8", errors="replace",
        timeout=timeout, check=False,
    )
    if check and result.returncode:
        raise RuntimeError(result.stderr.strip() or "Docker 命令失败")
    return result


@contextmanager
def guest_endpoint(port: int | None, image: str, archive: Path):
    if port is not None:
        yield port
        return

    name = "rcore-oscode-" + uuid.uuid4().hex[:12]
    docker("info", "--format", "{{.ServerVersion}}")
    if docker("image", "inspect", image, check=False).returncode:
        if not archive.is_file():
            raise RuntimeError(f"找不到 {image}，请先构建 Guest 镜像或指定 --guest-port")
        docker("image", "load", "-i", str(archive), timeout=180)
    try:
        docker("run", "--detach", "--rm", "--name", name, "--pull", "never",
               "--publish", "127.0.0.1::4321", image)
        mapped = docker("port", name, "4321/tcp").stdout.strip()
        match = re.fullmatch(r"127\.0\.0\.1:(\d+)", mapped)
        if match is None:
            raise RuntimeError("Docker 未返回 Guest 串口的回环端口")
        yield int(match.group(1))
    finally:
        docker("stop", "--time", "2", name, check=False)
