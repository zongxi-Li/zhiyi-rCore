"""OScode Web and Electron's shared launcher."""

import argparse
from contextlib import closing
import os
from pathlib import Path
import socket
import subprocess
import sys
import threading
import time
import webbrowser

import uvicorn

from standalone.guest_process import guest_endpoint
from standalone.model import make_model, read_model_settings
from standalone.server import create_app


def main() -> int:
    default_root = Path(sys.executable).parent if getattr(sys, "frozen", False) else Path(__file__).resolve().parents[1]
    config_root = Path(os.environ.get("LOCALAPPDATA", Path.home() / ".config")) / "rCore OScode"
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--renderer", type=Path, default=default_root / "dist")
    parser.add_argument("--guest-image", default="rcore-oscode-guest:local")
    parser.add_argument("--guest-archive", type=Path, default=default_root / "guest" / "rcore-oscode-guest.tar")
    parser.add_argument("--guest-port", type=int, help="Attach to an existing unbound Guest on this loopback port")
    parser.add_argument("--port", type=int, default=0, help="Loopback HTTP port, default allocated by the OS")
    parser.add_argument("--config", type=Path, default=config_root / "model.env")
    parser.add_argument("--browser", action="store_true")
    parser.add_argument("--parent-stdin", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not (args.renderer / "index.html").is_file():
        parser.error("找不到工作台网页，请先运行 npm run build")
    if args.guest_port is not None and not 1 <= args.guest_port <= 65535:
        parser.error("--guest-port 需要 1–65535")
    try:
        model = make_model(read_model_settings(args.config))
        with guest_endpoint(args.guest_port, args.guest_image, args.guest_archive) as endpoint:
            with closing(socket.socket()) as listener:
                listener.bind(("127.0.0.1", args.port))
                port = listener.getsockname()[1]
                url = f"http://127.0.0.1:{port}"
                app = create_app(endpoint, port, args.renderer, model, owned_guest=args.guest_port is None)
                server = uvicorn.Server(uvicorn.Config(
                    app, host="127.0.0.1", port=port, log_level="warning",
                    access_log=False, timeout_graceful_shutdown=2,
                ))

                def on_ready():
                    while not server.started and not server.should_exit:
                        time.sleep(0.05)
                    if server.started and not server.should_exit:
                        print(f"OSCODE_READY {url}", flush=True)
                        if args.browser:
                            webbrowser.open(url)

                def watch_parent():
                    sys.stdin.buffer.read()
                    server.should_exit = True

                threading.Thread(target=on_ready, daemon=True).start()
                if args.parent_stdin:
                    threading.Thread(target=watch_parent, daemon=True).start()
                server.run(sockets=[listener])
                if not server.started and not server.should_exit:
                    return 1
    except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired) as exc:
        print(f"OScode 启动失败：{exc}", file=sys.stderr, flush=True)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
