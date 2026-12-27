# Lightweight local build environment; pin the resolved image digest in each run's evidence.
FROM rust:slim-bookworm@sha256:47145dcd375f5f2a29b245a79009b5a341c6001cf42e9bff5f5e5ab9f4abf16a
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential ca-certificates curl git make python3 qemu-system-misc \
    && rm -rf /var/lib/apt/lists/*
RUN rustup target add riscv64gc-unknown-none-elf \
    && rustup component add rust-src llvm-tools \
    && cargo install --locked cargo-binutils
ENV CARGO_NET_GIT_FETCH_WITH_CLI=true
WORKDIR /workspace
