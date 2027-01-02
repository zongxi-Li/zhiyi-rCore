#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../../../.."
mkdir -p os/target
out=$(mktemp -d os/target/follow346-XXXXXXXX)
echo "$out"
image=zhiyi-rcore-dev:consolidated
c=$(docker run --rm --network none -d --entrypoint sleep -w /src -e CARGO_NET_OFFLINE=true "$image" 7200)
trap 'docker rm -f "$c" >/dev/null' EXIT
docker inspect -f '{{.Image}}' "$c" > "$out/image-id"
git rev-parse HEAD > "$out/head"
tar --exclude='docs/experiments/p15/main' --exclude='docs/experiments/p15/delay' --exclude=target --exclude=__pycache__ -cf - user os easy-fs easy-fs-fuse abi bootloader rust-toolchain.toml docs/experiments/{acg,p15} | docker exec -i "$c" tar xf -
docker exec -i "$c" bash -se <<'BUILD'
mkdir /results
python3 docs/experiments/p15/tuning/follow_probe.py
find user os abi easy-fs easy-fs-fuse bootloader docs rust-toolchain.toml -type f -print0 |sort -z|xargs -0 sha256sum >/results/sources.sha256
qemu-system-riscv64 --version >/results/version
rustc -V >>/results/version
make -C os build KERNEL_BIN=/tmp/k.bin FS_IMG=/tmp/k.img COLLAB_FLAGS='--features collab-metrics,acg-wait-all' >/tmp/build.log 2>&1 || { tail -30 /tmp/build.log; exit 1; }

sha256sum /tmp/{k.bin,k.img} >/results/images.sha256
BUILD
status=0
docker exec "$c" python3 -u docs/experiments/p15/tuning/follow.py "${1:-30}" || status=$?
docker cp "$c:/results/." "$out/"
exit "$status"
