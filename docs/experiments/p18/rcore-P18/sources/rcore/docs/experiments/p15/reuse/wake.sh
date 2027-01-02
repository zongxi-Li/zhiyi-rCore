#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../../../.."
out=$(mktemp -d os/target/yield-XXXXXXXX)
echo "$out"
c=$(docker run --rm --network none -d --entrypoint sleep -w /src -e CARGO_NET_OFFLINE=true zhiyi-rcore-dev:consolidated 7200)
trap 'docker rm -f "$c" >/dev/null' EXIT
docker inspect -f '{{.Image}}' "$c" > "$out/image-id"
git rev-parse HEAD > "$out/head"
tar --exclude=target --exclude=__pycache__ --exclude=results -cf - user os easy-fs easy-fs-fuse abi bootloader rust-toolchain.toml docs/experiments/acg/run.py docs/experiments/p15/{micro.py,instrument.py,reuse} | docker exec -i "$c" tar xf -
docker exec -i "$c" bash -se <<'BUILD'
mkdir /results
python3 docs/experiments/p15/micro.py
find user os abi easy-fs easy-fs-fuse bootloader docs rust-toolchain.toml -type f -print0 |sort -z|xargs -0 sha256sum >/results/sources.sha256
qemu-system-riscv64 --version >/results/version
rustc -V >>/results/version
make -C os build KERNEL_BIN=/tmp/k.bin FS_IMG=/tmp/k.img COLLAB_FLAGS='--features collab-metrics,acg-wait-all' >/tmp/build.log 2>&1 || { tail -48 /tmp/build.log; exit 1; }
make -C os /tmp/y.bin KERNEL_BIN=/tmp/y.bin COLLAB_FLAGS='--features collab-metrics,acg-wait-all,reply-yield' >>/tmp/build.log 2>&1 || { tail -46 /tmp/build.log; exit 1; }
sha256sum /tmp/{k.bin,k.img,y.bin} >/results/images.sha256
BUILD
status=0
docker exec "$c" python3 -u docs/experiments/p15/reuse/wake.py "${1:-30}" || status=$?
docker cp "$c:/results/." "$out/"
exit "$status"
