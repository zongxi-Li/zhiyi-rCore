#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../../../.."
dir=$1
c=$(docker run --rm --network none -d --entrypoint sleep -w /src zhiyi-rcore-dev:consolidated 600)
trap 'docker rm -f "$c" >/dev/null' EXIT
tar cf - bootloader/rustsbi-qemu.bin docs/experiments/acg/run.py docs/experiments/p15/tuning/regress.py | docker exec -i "$c" tar xf -
for f in k.bin fast.bin k.img; do docker cp "$dir/check/$f" "$c:/tmp/$f"; done
docker cp "$dir/images.sha256" "$c:/tmp/images.sha256"
docker exec "$c" sha256sum -c /tmp/images.sha256
status=0
docker exec "$c" python3 docs/experiments/p15/tuning/regress.py || status=$?
docker cp "$c:/results/." "$dir/"
exit "$status"
