# Building
TARGET := riscv64gc-unknown-none-elf
MODE := release
KERNEL_ELF := target/$(TARGET)/$(MODE)/os
KERNEL_BIN := $(KERNEL_ELF).bin
DISASM_TMP := target/$(TARGET)/$(MODE)/asm
FS_IMG := ../user/target/$(TARGET)/$(MODE)/fs.img
APPS := ../user/src/bin/*

# BOARD
BOARD := qemu
SBI ?= rustsbi
BOOTLOADER := ../bootloader/$(SBI)-$(BOARD).bin

# GUI
GUI ?= off
ifeq ($(GUI), off)
	GUI_OPTION := -display none
endif

# Building mode argument
ifeq ($(MODE), release)
	MODE_ARG := --release
endif

# KERNEL ENTRY
KERNEL_ENTRY_PA := 0x80200000

# Binutils
OBJDUMP := rust-objdump --arch-name=riscv64
OBJCOPY := rust-objcopy --binary-architecture=riscv64

# Disassembly
DISASM ?= -x

# Run usertests or usershell
TEST ?=
OSCODE ?= 0
SERIAL_PORT ?= 4321
SERIAL := stdio
ifeq ($(OSCODE),1)
ifeq ($(TEST),1)
$(error OSCODE=1 and TEST=1 select different boot modes)
endif
SERIAL = tcp:127.0.0.1:$(SERIAL_PORT),server=on,wait=off,nodelay=on
MODE_FEATURES := --features oscode
endif

build: env $(KERNEL_BIN) fs-img 

env:
	(rustup target list | grep "riscv64gc-unknown-none-elf (installed)") || rustup target add $(TARGET)
	(command -v rust-objcopy >/dev/null && command -v rust-objdump >/dev/null) || cargo install cargo-binutils
	rustup component add rust-src
	rustup component add llvm-tools-preview

$(KERNEL_BIN): kernel
	@$(OBJCOPY) $(KERNEL_ELF) --strip-all -O binary "$@"

fs-img: $(APPS)
	@$(MAKE) -C ../user build OSCODE=$(OSCODE)
	@rm -f "$(FS_IMG)"
	@cd ../easy-fs-fuse && cargo run --release -- -s ../user/src/bin/ -t ../user/target/$(TARGET)/$(MODE)/ --output "$(abspath $(FS_IMG))" $(if $(filter 1,$(TEST)),--test)

$(APPS):

kernel:
	@echo Platform: $(BOARD)
	@cargo build --release $(MODE_FEATURES) $(COLLAB_FLAGS)

clean:
	@cargo clean

disasm: kernel
	@$(OBJDUMP) $(DISASM) $(KERNEL_ELF) | less

disasm-vim: kernel
	@$(OBJDUMP) $(DISASM) $(KERNEL_ELF) > $(DISASM_TMP)
	@nvim $(DISASM_TMP)
	@rm $(DISASM_TMP)

run: run-inner

QEMU_UDP_PORT ?= 6200
QEMU_TCP_PORT ?= 6201
QEMU_FORWARD = ,hostfwd=udp::$(QEMU_UDP_PORT)-:2000,hostfwd=tcp::$(QEMU_TCP_PORT)-:80
QEMU_ARGS = -machine virt \
			 -bios $(BOOTLOADER) \
			 -serial $(SERIAL) \
			 $(GUI_OPTION) \
			 -device "loader,file=$(KERNEL_BIN),addr=$(KERNEL_ENTRY_PA)" \
			 -drive "file=$(FS_IMG),if=none,format=raw,id=x0" \
			 -device virtio-blk-device,drive=x0 \
			 -device virtio-gpu-device \
			 -device virtio-keyboard-device \
			 -device virtio-mouse-device \
			 -device virtio-net-device,netdev=net0 \
			 -netdev user,id=net0$(QEMU_FORWARD)

fdt:
	@qemu-system-riscv64 -M 128m -machine virt,dumpdtb=virt.out
	fdtdump virt.out

QEMU_NAME := qemu-system-riscv64
qemu-version-check:
	@sh scripts/qemu-ver-check.sh $(QEMU_NAME)

run-inner: qemu-version-check build
	@qemu-system-riscv64 $(QEMU_ARGS)

run-existing: qemu-version-check
	@qemu-system-riscv64 $(QEMU_ARGS)

watch-build: kernel fs-img
	@$(OBJCOPY) $(KERNEL_ELF) --strip-all -O binary "$(KERNEL_BIN)"

# The development VM can run alongside a normal VM.
WATCH_MAKE := $(MAKE)
watch: private KERNEL_BIN := @WATCH_KERNEL@
watch: private FS_IMG := @WATCH_IMAGE@
watch: private QEMU_FORWARD :=
ifeq ($(OSCODE),1)
watch: private SERIAL_PORT := 4322
else
watch: private SERIAL := mon:stdio
endif
watch: qemu-version-check
	@python3 scripts/dev-watch.py "$(WATCH_MAKE)" "$(QEMU_NAME)" $(QEMU_ARGS)

debug: qemu-version-check build
	@tmux new-session -d \
		"qemu-system-riscv64 $(QEMU_ARGS) -s -S" && \
		tmux split-window -h "riscv64-unknown-elf-gdb -ex 'file $(KERNEL_ELF)' -ex 'set arch riscv:rv64' -ex 'target remote localhost:1234'" && \
		tmux -2 attach-session -d

gdbserver: qemu-version-check build
	@qemu-system-riscv64 $(QEMU_ARGS) -s -S

gdbclient:
	@riscv64-unknown-elf-gdb -ex 'file $(KERNEL_ELF)' -ex 'set arch riscv:rv64' -ex 'target remote localhost:1234'

.PHONY: build env kernel clean disasm disasm-vim run-inner run-existing watch watch-build fs-img gdbserver gdbclient fdt qemu-version-check
