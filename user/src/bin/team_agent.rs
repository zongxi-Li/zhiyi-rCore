#![no_std]
#![no_main]
extern crate alloc;
use alloc::vec::Vec;
use user_lib::{
    AgentDomainInfo, AgentInfo, AgentType, agent_loop,
    agent_runtime_abi::*,
    capability::{CapabilityInfo, CapabilityOp, CapabilityRequest, capability_call},
    get_time, sleep, sys_agent_domain_info, sys_agent_info,
    team_ipc::*,
    tool::Argument::{Bytes, Number},
};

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

fn wait(owner: Peer, tag: u64, deadline: isize) -> Result<Vec<u8>, isize> {
    Ok(wait_message(owner, tag, deadline)?.1)
}

fn wait_message(owner: Peer, tag: u64, deadline: isize) -> Result<(u64, Vec<u8>), isize> {
    while get_time() < deadline {
        if let Some(data) = owner.receive(tag)? {
            return Ok(data);
        }
        agent_loop::wait()?;
    }
    Err(-110)
}

fn audit(data: &[u8], grants: &[u8], field: &[u8]) -> Result<Vec<u8>, isize> {
    if data.len() != grants.len() * 2 || grants.len() % 8 != 0 || data.len() > LIMIT * 16 {
        return Err(-22);
    }
    let mut results = Vec::new();
    for (row, grant) in data.chunks_exact(16).zip(grants.chunks_exact(8)) {
        let id = le_u64(row, 0).ok_or(-22isize)?;
        let version = le_u64(row, 8).ok_or(-22isize)?;
        let handle = le_u64(grant, 0).ok_or(-22isize)?;
        let snapshot = invoke(FS_READ_SNAPSHOT, handle, &[Number(id)])?;
        if le_u64(&snapshot, 0) != Some(version) {
            return Err(-116);
        }
        let bytes = snapshot.get(16..).ok_or(-5isize)?;
        // Do not infer a negative from a truncated record.
        let mut result = b'?';
        if le_u64(&snapshot, 8) == Some(bytes.len() as u64) {
            result = verdict(bytes, field);
        }
        results.push(result);
    }
    Ok(results)
}

// A summary has no model session and no file capabilities. The manager
// joins the versioned candidates with audit flags before dispatch.
fn summarize(checkpoint: &[u8]) -> Result<[u8; 11], isize> {
    let records = checkpoint.get(9..).ok_or(-22isize)?;
    if records.len() % 17 != 0 || records.len() > LIMIT * 17 {
        return Err(-22);
    }
    let mut reply = [0u8; 11];
    reply[..8].copy_from_slice(&checkpoint[1..9]);
    let mut previous = 0;
    for row in records.chunks_exact(17) {
        let id = le_u64(row, 0).ok_or(-22isize)?;
        if id <= previous || le_u64(row, 8).unwrap_or_default() == 0 {
            return Err(-22);
        }
        previous = id;
        let bucket = match row[16] {
            b'!' => 8,
            b'+' => 9,
            b'?' => 10,
            _ => return Err(-22),
        };
        reply[bucket] += 1;
    }
    Ok(reply)
}

fn run() -> Result<(), isize> {
    let deadline = get_time() + DEADLINE;
    let owner = bootstrap()?;
    let mut info = AgentInfo::default();
    if sys_agent_info(0, &mut info) != 0 {
        return Err(-13);
    }
    agent_loop::watch(event_mask(MESSAGE_RECEIVED) | event_mask(HEARTBEAT))?;
    agent_loop::heartbeat_set(1000)?;
    let mut request = owner.grant()?.to_le_bytes().to_vec();
    request.push(info.agent_type as u8);
    owner.send(REQUEST, &request)?;
    let reply = wait(owner, DECISION, deadline)?;
    if info.agent_type == AgentType::General as u32 {
        // One fixed destination with a write-only lease, never a source file.
        let id = le_u64(&reply, 0).ok_or(-22isize)?;
        let handle = le_u64(&reply, 8).filter(|h| *h != 0).ok_or(-22isize)?;
        let content = reply.get(16..).ok_or(-22isize)?;
        let receipt = invoke(FS_WRITE, handle, &[Number(id), Number(0), Bytes(content)])?;
        owner.send(WRITTEN, &receipt)?;
    } else if info.agent_type == AgentType::Coordinator as u32 {
        #[cfg(feature = "team-fault-test")]
        if reply.first() == Some(&0) {
            return Err(-11);
        }
        owner.send(TOTALS, &summarize(&reply)?)?;
    } else if info.agent_type == AgentType::Worker as u32 {
        if !valid_term(&reply) {
            return Err(-22);
        }
        // The Bridge owns the catalog. Only the searcher receives query rows.
        owner.send(SELECT, &reply)?;
        let rows = wait(owner, CANDIDATES, deadline)?;
        if rows != [0] {
            let auditor = Peer {
                pid: le_u64(&rows, 0).ok_or(-22isize)?,
                instance: le_u64(&rows, 8).ok_or(-22isize)?,
                send_cap: le_u64(&rows, 16).ok_or(-22isize)?,
            };
            let refs = rows.get(24..).ok_or(-22isize)?;
            if refs.len() % 16 != 0 || refs.len() > LIMIT * 16 {
                return Err(-22);
            }
            // Only opaque file IDs and pinned versions cross this edge.
            let id = auditor.send(REFS, refs)?;
            owner.send(SENT, &id.to_le_bytes())?;
        }
    } else if info.agent_type == AgentType::Auditor as u32 {
        let search = Peer {
            pid: le_u64(&reply, 0).ok_or(-22isize)?,
            instance: le_u64(&reply, 8).ok_or(-22isize)?,
            send_cap: 0,
        };
        let field = reply.get(16..).ok_or(-22isize)?;
        if !valid_term(field) {
            return Err(-22);
        }
        owner.send(LINK, &search.grant()?.to_le_bytes())?;
        let grants = wait(owner, GRANTS, deadline)?;
        let (id, refs) = wait_message(search, REFS, deadline)?;
        let mut receipt = id.to_le_bytes().to_vec();
        receipt.extend_from_slice(&audit(&refs, &grants, field)?);
        owner.send(FINDINGS, &receipt)?;
    } else {
        return Err(-13);
    }
    Ok(())
}

#[unsafe(no_mangle)]
fn main() -> i32 {
    run().err().unwrap_or(0) as i32
}
