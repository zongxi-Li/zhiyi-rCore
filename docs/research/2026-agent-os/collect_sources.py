"""Archive public research sources with hashes; never fetch credentials or private data."""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import subprocess


def fetch(item, output, proxy):
    target = output / item["file"]
    target.parent.mkdir(parents=True, exist_ok=True)
    timeout = int(item.get("timeout_seconds", 35))
    args = ["curl.exe", "--fail", "--silent", "--show-error", "--location",
            "--http1.1", "--ssl-revoke-best-effort", "--connect-timeout", "8",
            "--max-time", str(timeout), "--max-filesize", str(item.get("max_bytes", 20 * 1024 * 1024)),
            "--user-agent", "rcore-public-research/1.0"]
    if proxy:
        args += ["--proxy", proxy]
    args += ["--output", str(target), item["url"]]
    result = subprocess.run(args, capture_output=True, timeout=timeout + 15)
    record = dict(item, retrieved_at=datetime.now(timezone.utc).isoformat(),
                  exit_code=result.returncode)
    if result.returncode == 0:
        content = target.read_bytes()
        record.update(sha256=hashlib.sha256(content).hexdigest(), bytes=len(content))
    else:
        target.unlink(missing_ok=True)
        record["error"] = result.stderr.decode("utf-8", "replace")
    return record


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--proxy", default="")
    options = parser.parse_args()
    output = options.manifest.parent / "sources"
    output.mkdir(exist_ok=True)
    items = json.loads(options.manifest.read_text(encoding="utf-8"))
    records = []
    with ThreadPoolExecutor(max_workers=4) as executor:
        futures = {executor.submit(fetch, item, output, options.proxy): item for item in items}
        for future in as_completed(futures):
            try:
                record = future.result()
            except Exception as exc:
                record = dict(futures[future], error=str(exc), exit_code=-1)
            records.append(record)
            print(json.dumps(record, ensure_ascii=True), flush=True)
    (output / (options.manifest.stem + "-results.json")).write_text(
        json.dumps(sorted(records, key=lambda x: x["file"]), ensure_ascii=False, indent=2),
        encoding="utf-8")


if __name__ == "__main__":
    main()
