#!/usr/bin/env bash
# Run in the rCore build environment. Keep the injected ELF and disk isolated.
set -euo pipefail
cd "$(dirname "$0")/../../.."
out="$PWD/os/target/team-fault"
mkdir -p "$out/image"
(
    cd user
    cargo build --release --features oscode,team-fault-test --target-dir "$out/build"
)
(
    cd easy-fs-fuse
    cargo run --release -- -s ../user/src/bin/ \
        -t "$out/build/riscv64gc-unknown-none-elf/release/" --output "$out/image/fs.img"
)
cat > "$out/image/Dockerfile" <<'EOF'
FROM rcore-oscode-guest:team4
COPY fs.img /guest/fs.img
EOF
echo "docker build --pull=false -t rcore-oscode-guest:team-fault os/target/team-fault/image"
