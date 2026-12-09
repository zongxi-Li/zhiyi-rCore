# syntax=docker/dockerfile:1
ARG RCORE_BUILD_IMAGE=rcore-dev:latest
FROM ${RCORE_BUILD_IMAGE} AS build
USER root
WORKDIR /src
COPY rust-toolchain.toml ./
COPY abi/ abi/
COPY os/ os/
COPY user/ user/
COPY easy-fs/ easy-fs/
COPY easy-fs-fuse/ easy-fs-fuse/
COPY bootloader/ bootloader/
ARG CARGO_NET_OFFLINE=false
RUN CARGO_NET_OFFLINE="$CARGO_NET_OFFLINE" make -C os build OSCODE=1
RUN set -eu; \
    mkdir -p /runtime/usr/local/bin /runtime/guest /runtime/tmp; \
    chmod 1777 /runtime/tmp; \
    qemu="$(command -v qemu-system-riscv64)"; \
    cp "$qemu" /runtime/usr/local/bin/; \
    ldd "$qemu" | awk '{for (i=1;i<=NF;i++) if ($i ~ /^\//) print $i}' | while read -r lib; do \
      cp -L --parents "$lib" /runtime; \
    done; \
    cp bootloader/rustsbi-qemu.bin /runtime/guest/firmware.bin; \
    cp os/target/riscv64gc-unknown-none-elf/release/os.bin /runtime/guest/os.bin; \
    cp user/target/riscv64gc-unknown-none-elf/release/fs.img /runtime/guest/fs.img

FROM scratch
COPY --from=build /runtime /
EXPOSE 4321
ENTRYPOINT ["/usr/local/bin/qemu-system-riscv64", \
    "-machine", "virt", "-display", "none", "-monitor", "none", \
    "-serial", "tcp:0.0.0.0:4321,server=on,wait=off,nodelay=on", \
    "-bios", "/guest/firmware.bin", "-device", "loader,file=/guest/os.bin,addr=0x80200000", \
    "-drive", "file=/guest/fs.img,if=none,format=raw,id=x0", "-device", "virtio-blk-device,drive=x0", \
    "-device", "virtio-gpu-device", "-device", "virtio-keyboard-device", "-device", "virtio-mouse-device", \
    "-device", "virtio-net-device,netdev=net0", "-netdev", "user,id=net0,restrict=on"]
