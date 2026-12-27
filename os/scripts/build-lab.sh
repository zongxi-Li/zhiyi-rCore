#!/bin/sh
# Build a matched pair; a plain "make run" may overwrite the default os.bin.
set -eu
cd "$(dirname "$0")/.."
dest="$PWD/target/oscode-lab"
mkdir -p "$dest"
make watch-build OSCODE=1 KERNEL_BIN="$dest/os.bin" FS_IMG="$dest/fs.img" QEMU_FORWARD=
cd "$dest"
sha256sum os.bin fs.img > SHA256SUMS
