#!/bin/bash
# P18 E4/E6 new formal batch: builds one throwaway kernel with the P15
# instrumentation chain and runs 30 paired blocks, plus a 10-block Bridge RTT
# sensitivity study.  Nothing in the tracked working tree is edited.
set -euo pipefail
cd "$(dirname "$0")/../../.."
blocks="${1:-30}"
rtt_blocks="${2:-10}"
mkdir -p os/target
out=$(mktemp -d os/target/p18-XXXXXXXX)
echo "$out"
image=zhiyi-rcore-dev:consolidated
c=$(docker run --rm --network none -d --entrypoint sleep -w /src -e CARGO_NET_OFFLINE=true "$image" 7200)
trap 'docker rm -f "$c" >/dev/null' EXIT
docker inspect -f '{{.Image}}' "$c" > "$out/image-id"
git rev-parse HEAD > "$out/head"
git status --short > "$out/git-status"
tar --exclude=target --exclude=__pycache__ --exclude=results \
    -cf - user os easy-fs easy-fs-fuse abi bootloader rust-toolchain.toml \
    docs/experiments/acg docs/experiments/p15 docs/experiments/p18 \
    | docker exec -i "$c" tar xf -
status=0
docker exec -i "$c" bash -se -- "$blocks" "$rtt_blocks" <<'BUILD' || status=$?
set -euo pipefail
blocks="$1"; rtt_blocks="$2"
mkdir -p /results
cd /src
python3 docs/experiments/p18/probe_p18.py
find user os abi easy-fs easy-fs-fuse bootloader docs rust-toolchain.toml -type f -print0 \
  | sort -z | xargs -0 sha256sum > /results/sources.sha256
qemu-system-riscv64 --version > /results/version
rustc -V >> /results/version
make -C os build KERNEL_BIN=/tmp/k.bin FS_IMG=/tmp/k.img \
  COLLAB_FLAGS='--features collab-metrics,acg-wait-all' > /tmp/build.log 2>&1 \
  || { tail -60 /tmp/build.log; exit 1; }
cp /tmp/build.log /results/build.log
sha256sum /tmp/k.bin /tmp/k.img > /results/images.sha256
python3 -u docs/experiments/p18/trial.py "$blocks" "$rtt_blocks"
BUILD
docker cp "$c:/results/." "$out/" || true
exit "$status"
