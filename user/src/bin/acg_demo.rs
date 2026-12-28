#![no_std]
#![no_main]

#[unsafe(no_mangle)]
fn main(_: usize, args: &[&str]) -> i32 {
    user_lib::acg::main(args, false)
}
