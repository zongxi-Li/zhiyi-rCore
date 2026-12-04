#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use user_lib::{
    sys_agent_create, sys_agent_info, waitpid, AgentInfo, AgentType,
};

#[unsafe(no_mangle)]
pub fn main(_argc: usize, _argv: &[&str]) -> i32 {
    println!("[agent-smoke] creating Worker Agent");
    let pid = sys_agent_create("agent_worker", AgentType::Worker, 8);
    if pid <= 0 {
        println!("[agent-smoke] sys_agent_create failed: {}", pid);
        return pid as i32;
    }

    let mut info = AgentInfo::default();
    let result = sys_agent_info(pid as usize, &mut info);
    if result < 0 {
        println!("[agent-smoke] sys_agent_info failed: {}", result);
        return result as i32;
    }
    println!(
        "[agent-smoke] child pid={}, context pages={}, version={}",
        info.pid,
        info.context_pages,
        info.context_version
    );

    let mut exit_code = 0;
    let waited = waitpid(pid as usize, &mut exit_code);
    println!(
        "[agent-smoke] waitpid={}, exit_code={}",
        waited,
        exit_code
    );
    if waited != pid || exit_code != 0 {
        return -1;
    }
    println!("[agent-smoke] PASS");
    0
}
