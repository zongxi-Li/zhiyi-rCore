fn main() {
    println!("cargo:rerun-if-changed=src/linker-qemu.ld");
}
