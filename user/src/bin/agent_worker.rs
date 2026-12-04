#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use user_lib::{sleep, sys_agent_info, AgentInfo};

#[unsafe(no_mangle)]
pub fn main(_argc: usize, _argv: &[&str]) -> i32 {
    let mut info = AgentInfo::default();
    let result = sys_agent_info(0, &mut info);
    if result < 0 {
        println!("[agent-worker] sys_agent_info failed: {}", result);
        return result as i32;
    }

    if info.context_base == 0 || info.context_size < 4096 {
        println!("[agent-worker] invalid Context Region");
        return -1;
    }

    let observed = unsafe {
        let context = info.context_base as *mut u8;
        context.write_volatile(0x5a);
        context.read_volatile()
    };
    println!(
        "[agent-worker] pid={}, type={}, context={:#x}, size={}, probe={:#x}",
        info.pid,
        info.agent_type,
        info.context_base,
        info.context_size,
        observed
    );
    if observed != 0x5a {
        return -1;
    }
    // Keep the child alive briefly so the parent can inspect its metadata.
    sleep(100);
    0
}
