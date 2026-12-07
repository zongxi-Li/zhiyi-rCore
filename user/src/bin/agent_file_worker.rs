#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use user_lib::{
    agent_loop, agent_runtime_abi as abi,
    capability::{CapabilityInfo, CapabilityOp, CapabilityRequest, capability_call},
    get_time, println,
    tool::{self, Argument::Number},
};

#[unsafe(no_mangle)]
fn main() -> i32 {
    let mut output = vec![0; abi::TOOL_MAX_OUTPUT];
    let deadline = get_time() + 300_000;
    if agent_loop::watch(abi::event_mask(abi::HEARTBEAT)).is_err()
        || agent_loop::heartbeat_set(100).is_err()
    {
        return 1;
    }
    while get_time() < deadline {
        let handle = capability_call(CapabilityOp::Next, &CapabilityRequest::default());
        if handle > 0 {
            let mut info = CapabilityInfo::default();
            let request = CapabilityRequest {
                handle: handle as u64,
                output: (&raw mut info) as u64,
                ..CapabilityRequest::default()
            };
            if capability_call(CapabilityOp::Info, &request) == 0
                && info.rights == abi::FILE_READ
                && info.resource_type == 2
            {
                let args = [Number(info.resource_id)];
                match tool::call(abi::FS_READ_SNAPSHOT, handle as u64, &args, &mut output) {
                    Ok(reply) if reply.error == 0 => {
                        println!(
                            "worker read file {} ({} bytes)",
                            info.resource_id,
                            reply.data.len().saturating_sub(16)
                        );
                        return 0;
                    }
                    Ok(reply)
                        if reply.error == -13
                            || reply.error == -2
                            || reply.error == -110
                            || reply.error == -116 => {}
                    _ => return 1,
                }
            }
        }
        if agent_loop::wait().is_err() {
            return 1;
        }
    }
    2
}
