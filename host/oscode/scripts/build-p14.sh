#!/usr/bin/env bash
# Build isolated user disks inside the rCore development container.
set -euo pipefail
cd "$(dirname "$0")/../../.."
out="$PWD/os/target/p14"
mkdir -p "$out"
rustc --edition 2024 --test user/build.rs -o "$out/testproviders"
"$out/testproviders"
rustc --edition 2024 --test user/src/bridge/team_plan.rs -o "$out/testplan"
"$out/testplan"
# Build the matching kernel: a pre-P14-3 kernel cannot sample domain slots.
(cd os && cargo build --release --features oscode --target-dir "$out/kernel" &&
    rust-objcopy --binary-architecture=riscv64 "$out/kernel/riscv64gc-unknown-none-elf/release/os" \
        --strip-all -O binary "$out/os.bin")
for variant in normal fault disagree readonly mismatch minimal; do
    features=oscode
    if [[ "$variant" == fault || "$variant" == disagree ]]; then
        features+=",team-$variant-test"
    fi
    mkdir -p "$out/$variant"
    (cd user && cargo build --release --features "$features" --target-dir "$out/build")
    source_dir="$PWD/user/src/bin"
    binaries="$out/build/riscv64gc-unknown-none-elf/release"
    if [[ "$variant" == mismatch ]]; then
        # Both programs are Coordinators. Only the program registration differs.
        staging="$(mktemp -d "$out/mismatch/elf.XXXXXX")"
        for file in "$source_dir"/*.rs; do
            name="$(basename "$file" .rs)"
            target="$name"
            if [[ "$name" == team_counter ]]; then target=team_summary; fi
            ln -s "$binaries/$target" "$staging/$name"
        done
        binaries="$staging"
    fi
    if [[ "$variant" == readonly || "$variant" == minimal ]]; then
        # Vary only the disk manifest to exercise runtime discovery.
        source_dir="$(mktemp -d "$out/$variant/manifest.XXXXXX")"
        for file in user/src/bin/*.rs; do
            if [[ "$variant" == readonly && "$file" == */team_writer.rs ]]; then continue; fi
            if [[ "$variant" == minimal && "$file" == */ext_*.rs ]]; then continue; fi
            touch "$source_dir/${file##*/}"
        done
    fi
    (cd easy-fs-fuse && cargo run --release -- -s "$source_dir/" \
        -t "$binaries/" --output "$out/$variant/fs.img")
    cp "$out/os.bin" "$out/$variant/os.bin"
    printf 'ARG BASE=rcore-oscode-guest:live-v1\nFROM $BASE\nCOPY os.bin fs.img /guest/\n' > "$out/$variant/Dockerfile"
    tag=p1417
    if [[ "$variant" != normal ]]; then tag+="-$variant"; fi
    echo "docker build --pull=false -t rcore-oscode-guest:$tag os/target/p14/$variant"
done
