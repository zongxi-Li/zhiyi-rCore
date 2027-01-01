use crate::{
    AgentDomainInfo, AgentInfo, AgentType, agent_loop,
    agent_runtime_abi::*,
    capability::{CapabilityInfo, CapabilityOp, CapabilityRequest, capability_call},
    get_time, sleep, sys_agent_domain_info, sys_agent_info,
    team_ipc::*,
};
use alloc::vec::Vec;

// The owner grants its endpoint before sending work. No inherited descriptors.
fn bootstrap() -> Result<Peer, isize> {
    let mut domain = AgentDomainInfo::default();
    if sys_agent_domain_info(0, &mut domain) != 0 {
        return Err(-13);
    }
    let deadline = get_time() + 4000;
    while get_time() < deadline {
        let handle = capability_call(CapabilityOp::Next, &CapabilityRequest::default());
        if handle == -2 {
            sleep(10);
            continue;
        }
        let mut info = CapabilityInfo::default();
        if handle <= 0
            || capability_call(
                CapabilityOp::Info,
                &CapabilityRequest {
                    handle: handle as u64,
                    output: core::ptr::addr_of_mut!(info) as u64,
                    ..Default::default()
                },
            ) != 0
            || info.resource_type != 3
        {
            return Err(-13);
        }
        return Ok(Peer {
            pid: domain.owner_pid as u64,
            instance: info.resource_id,
            send_cap: handle as u64,
        });
    }
    Err(-110)
}

pub fn wait(owner: Peer, tag: u64, deadline: isize) -> Result<Vec<u8>, isize> {
    Ok(wait_message(owner, tag, deadline)?.1)
}

pub fn wait_message(owner: Peer, tag: u64, deadline: isize) -> Result<(u64, Vec<u8>), isize> {
    while get_time() < deadline {
        if let Some(data) = owner.receive(tag)? {
            return Ok(data);
        }
        agent_loop::wait()?;
    }
    Err(-110)
}

/// One process serves one job. Registration precedes the owner's decision.
pub fn serve(
    program: &str,
    kind: AgentType,
    handle: fn(Peer, Vec<u8>, isize) -> Result<(), isize>,
) -> i32 {
    run(program, kind, handle).err().unwrap_or(0) as i32
}
fn run(
    program: &str,
    kind: AgentType,
    handle: fn(Peer, Vec<u8>, isize) -> Result<(), isize>,
) -> Result<(), isize> {
    let deadline = get_time() + DEADLINE;
    let owner = bootstrap()?;
    let mut info = AgentInfo::default();
    if sys_agent_info(0, &mut info) != 0 || info.agent_type != kind as u32 {
        return Err(-13);
    }
    agent_loop::watch(event_mask(MESSAGE_RECEIVED) | event_mask(HEARTBEAT))?;
    agent_loop::heartbeat_set(1000)?;
    let mut request = owner.grant()?.to_le_bytes().to_vec();
    request.push(info.agent_type as u8);
    request.extend_from_slice(program.as_bytes());
    owner.send(REQUEST, &request)?;
    let reply = wait(owner, DECISION, deadline)?;

    handle(owner, reply, deadline)
}
