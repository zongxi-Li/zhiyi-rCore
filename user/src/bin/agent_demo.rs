#![no_std]
#![no_main]

use user_lib::{
    AgentDomainInfo, AgentType, println, sys_agent_create, sys_agent_domain_info,
    sys_agent_domain_release, waitpid,
};

#[unsafe(no_mangle)]
fn main(_: usize, args: &[&str]) -> i32 {
    let kind = match args.last().copied() {
        Some("monitor" | "loop") => AgentType::Monitor,
        Some("knowledge") => AgentType::Coordinator,
        Some("bench") => AgentType::General,
        Some("lease") => AgentType::Auditor,
        _ => {
            println!("usage: agent_demo monitor|loop|knowledge|bench|lease");
            return 2;
        }
    };
    let program = if args.last().copied() == Some("loop") {
        "agent_loop_monitor"
    } else {
        "agent_scenario"
    };
    let pid = sys_agent_create(program, kind, 0);
    if pid < 0 {
        println!("cannot create Agent: {}", pid);
        return 1;
    }
    let mut domain = AgentDomainInfo::default();
    let info = sys_agent_domain_info(pid as usize, &mut domain);
    let mut code = 0;
    let reaped = waitpid(pid as usize, &mut code);
    let release = if info == 0 {
        sys_agent_domain_release(domain.domain_id)
    } else {
        info
    };
    println!(
        "agent_demo pid={} exit={} domain_release={}",
        reaped, code, release
    );
    i32::from(reaped != pid || code != 0 || release < 0)
}
