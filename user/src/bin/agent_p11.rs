#![no_std]
#![no_main]
//! P11 experiment launcher / Agent entry.  Invoked from the Guest shell as
//! `agent_p11 <experiment> <seed>`.  The ordinary launcher writes a tiny
//! deterministic parameter file, creates the Agent (or one per E3 page size),
//! waits for it, releases its domain and prints the final P11_END marker.
extern crate alloc;
use user_lib::{sys_agent_info, AgentInfo};

#[unsafe(no_mangle)]
fn main(_: usize, args: &[&str]) -> i32 {
    let mut info = AgentInfo::default();
    if sys_agent_info(0, &mut info) == 0 {
        let Some(cfg) = user_lib::p11::read_config() else {
            return 2;
        };
        return user_lib::p11::run_agent(&cfg, &info);
    }
    if args.len() < 3 {
        user_lib::println!("usage: agent_p11 <E1..E7> <seed>");
        return 2;
    }
    let experiment = args[1];
    let Ok(seed) = args[2].parse::<u64>() else {
        return 2;
    };
    user_lib::p11::launch(experiment, seed)
}
