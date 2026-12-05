#![no_std]
#![no_main]

extern crate user_lib;

use user_lib::{exec, fork, wait, yield_};

#[unsafe(no_mangle)]
fn main(_argc: usize, _args: &[&str]) -> i32 {
    if fork() == 0 {
        #[cfg(not(feature = "oscode"))]
        exec("user_shell\0", &[core::ptr::null::<u8>()]);
        #[cfg(feature = "oscode")]
        if let Some(boot_id) = _args.first() {
            // _start's slices point into the original NUL-terminated argv.
            exec("oscode_bridge\0", &[boot_id.as_ptr(), core::ptr::null()]);
        }
    } else {
        loop {
            let mut exit_code: i32 = 0;
            let pid = wait(&mut exit_code);
            if pid == -1 {
                yield_();
                continue;
            }
            /*
            println!(
                "[initproc] Released a zombie process, pid={}, exit_code={}",
                pid,
                exit_code,
            );
            */
        }
    }
    0
}
