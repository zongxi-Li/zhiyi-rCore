#!/usr/bin/env bash
# Build and validate in an isolated, offline Docker container from Linux or WSL.
set -euo pipefail
cd "$(dirname "$0")/../../.."
phase=p13
if [[ "${1:-}" == --p14 || "${1:-}" == --p15 || "${1:-}" == --p16 ]]; then
    phase=${1#--}
    shift
fi
reps="${1:-8}"
if [[ $# -gt 1 || ! $reps =~ ^[1-9][0-9]*$ ]]; then
    echo 'Usage: bash docs/experiments/acg/lab.sh [samples-per-group] | --p14 [cold-boots] | --p15 [cold-boots] | --p16 [cold-boots]' >&2
    exit 2
fi
image="${ACG_LAB_IMAGE:-zhiyi-rcore-dev:consolidated}"
engine=''
for candidate in docker docker.exe; do
    if command -v "$candidate" >/dev/null && "$candidate" image inspect --format '{{.Id}}' "$image" >/dev/null 2>&1; then
        engine=$candidate
        break
    fi
done
if [[ -z $engine ]]; then
    echo "No Docker engine with local image $image. Set ACG_LAB_IMAGE to a cached build image." >&2
    exit 1
fi
mkdir -p os/target
out=$(mktemp -d os/target/acg-${phase}-XXXXXXXX)
printf 'Results: %s/%s\n' "$PWD" "$out"
container=$("$engine" run --pull=never -d --network none -w /src -e CARGO_NET_OFFLINE=true --entrypoint /bin/sleep "$image" 7200 | tr -d '[:space:]')
cleanup() {
    "$engine" rm -f "$container" >/dev/null
}
trap cleanup EXIT
trap 'exit 130' INT TERM
"$engine" inspect --format '{{.Image}}' "$container" > "$out/docker-image.txt"
# Stream only inputs. No bind mounts or access to a running lab.
tar --exclude=target --exclude=__pycache__ -cf - user os easy-fs easy-fs-fuse abi docs/experiments/acg bootloader rust-toolchain.toml |
    "$engine" exec -i "$container" tar xf -
status=0
"$engine" exec -i "$container" bash -se -- "$reps" "$phase" <<'BUILD' || status=$?
set -o pipefail
mkdir -p /results/images
find user os easy-fs easy-fs-fuse abi docs/experiments/acg bootloader rust-toolchain.toml -type f -print0 |
    LC_ALL=C sort -z | xargs -0 sha256sum > /results/sources.sha256
(rustc --version; qemu-system-riscv64 --version; python3 -V) | tee /results/versions.txt
rustc --edition 2024 --test user/src/acg/graph.rs -o /tmp/acg-tests
/tmp/acg-tests | tee /results/graph-tests.log
cp bootloader/rustsbi-qemu.bin /results/images/
variants=(default experiment)
reps=$1
if [[ $2 != p13 ]]; then
    variants=(default p13 experiment)
    if [[ $2 == p15 ]]; then variants=(default p13 p14 experiment); fi
    if [[ $2 == p16 ]]; then variants=(default p13 p14 p15 experiment); fi
    reps=8  # Keep the P13 regression size independent of cold boots.
fi
for variant in "${variants[@]}"; do
    name=$variant
    flags=''
    extra=()
    if [[ $variant != default ]]; then
        flags='--features collab-metrics,acg-wait-all'
    fi
    if [[ $variant == p14 ]]; then flags='--features collab-metrics,acg-plan'; fi
    if [[ $variant == p15 ]]; then flags='--features acg-profile'; fi
    if [[ $variant == experiment ]]; then
        name=k
        extra=(--p11)
        if [[ $2 == p16 ]]; then
            flags='--features acg-adaptive'
        elif [[ $2 == p15 ]]; then
            flags='--features acg-profile'
        elif [[ $2 == p14 ]]; then
            flags='--features collab-metrics,acg-plan'
        fi
    fi
    base=/results/images/$name
    make -C os build KERNEL_BIN="$base.bin" FS_IMG="$base.img" COLLAB_FLAGS="$flags" > "/results/build-$name.log" 2>&1 || {
        tail -40 "/results/build-$name.log"
        exit 1
    }
    if [[ $variant == p13 || $variant == p14 || $variant == p15 ]]; then continue; fi
    python3 -B docs/experiments/acg/run.py --variant "$variant" --kernel "$base.bin" --image "$base.img" --out "/results/$variant" --reps "$reps" "${extra[@]}"
done
if [[ $2 == p16 || $2 == p15 ]]; then
    python3 -B docs/experiments/acg/p14.py --images /results/images --out /results/p14-regression --blocks 1
fi
if [[ $2 == p16 ]]; then
    python3 -B docs/experiments/acg/p15.py --images /results/images --out /results/p15-regression --blocks 1
    python3 -B docs/experiments/acg/p16.py --images /results/images --out /results/p16 --blocks "$1"
    python3 -B docs/experiments/acg/replay_p16.py /results
elif [[ $2 == p15 ]]; then
    python3 -B docs/experiments/acg/p15.py --images /results/images --out /results/p15 --blocks "$1"
elif [[ $2 == p14 ]]; then
    python3 -B docs/experiments/acg/p14.py --images /results/images --out /results/p14 --blocks "$1"
fi
cd /results/images
sha256sum *.bin *.img > SHA256SUMS
BUILD
"$engine" exec "$container" tar -C /results -cf - . | tar -C "$out" -xf -
if (( status == 0 )); then
    (cd "$out/images" && sha256sum -c SHA256SUMS)
fi
exit "$status"
