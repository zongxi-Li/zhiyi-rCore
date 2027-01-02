#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../../../.."
r=$1
c=$(docker run --rm --network none -d --entrypoint sleep -w /src zhiyi-rcore-dev:consolidated 3600)
trap 'docker rm -f "$c" >/dev/null' EXIT
for f in k.bin y.bin k.img; do docker cp "$r/images/$f" "$c:/tmp/$f"; done
docker cp "$r/images.sha256" "$c:/tmp/images.sha256"
docker exec "$c" sha256sum -c /tmp/images.sha256
tar cf - bootloader/rustsbi-qemu.bin docs/experiments/acg/run.py docs/experiments/p15/reuse/wake.py | docker exec -i "$c" tar xf -
docker exec "$c" mkdir /results
status=0
docker exec "$c" python3 -u docs/experiments/p15/reuse/wake.py 30 6 || status=$?
docker cp "$c:/results/." "$r/continued/"
exit "$status"
