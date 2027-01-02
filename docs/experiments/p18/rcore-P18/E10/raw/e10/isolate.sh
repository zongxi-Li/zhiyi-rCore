#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../../.."
r=$1
out=$(mktemp -d os/target/isolate-XXXXXXXX)
echo "$out"
c=$(docker run --rm --network none -d --entrypoint sleep -w /src zhiyi-rcore-dev:consolidated 1200)
trap 'docker rm -f "$c" >/dev/null' EXIT
tar cf - bootloader/rustsbi-qemu.bin docs/experiments/acg/run.py | docker exec -i "$c" tar xf -
for f in k.img k.bin; do docker cp "$r/check/$f" "$c:/tmp/$f"; done
grep -E '/tmp/k\.' "$r/images.sha256" > "$out/image.sha256"
docker cp "$out/image.sha256" "$c:/tmp/sums"
docker exec "$c" sha256sum -c /tmp/sums
status=0
docker exec -i "$c" python3 -u - <<'PY' || status=$?
from pathlib import Path
import sys
sys.path.insert(0,'docs/experiments/acg')
import run
for i in range(10):
    for cmd,t in run.boot('/tmp/k.bin',Path('/tmp/k.img'),Path('/results')/str(i),['cap_smoke','context_smoke']):
        marker={'cap_smoke':'[capability-smoke] PASS','context_smoke':'[context-smoke] PASS'}[cmd]
        assert marker in t,t[-550:]
        print(i,marker)
PY
docker cp "$c:/results/." "$out/"
exit "$status"
