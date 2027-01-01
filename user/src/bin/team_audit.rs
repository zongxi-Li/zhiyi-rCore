#![no_std]
#![no_main]
extern crate alloc;
use alloc::vec::Vec;
use user_lib::agent_runtime_abi::le_u64;
use user_lib::{AgentType, team_ipc::*, team_worker::serve};
use user_lib::{
    agent_runtime_abi::FS_READ_SNAPSHOT,
    team_worker::{wait, wait_message},
    tool::Argument::Number,
};
// One verdict per complete snapshot. Mixed checklists remain pending.
fn checklist(bytes: &[u8]) -> u8 {
    let Ok(text) = core::str::from_utf8(bytes) else {
        return b'?';
    };
    let mut result = b'?';
    for line in text.lines().map(str::trim) {
        let Some(item) = line.strip_prefix("- ") else {
            continue;
        };
        if item
            .strip_prefix("[ ] ")
            .is_some_and(|s| !s.trim().is_empty())
        {
            return b'!';
        }
        if item
            .strip_prefix("[x] ")
            .or_else(|| item.strip_prefix("[X] "))
            .is_some_and(|s| !s.trim().is_empty())
        {
            result = b'+';
        }
    }
    result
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
            result = if field.first() == Some(&0) {
                checklist(bytes)
            } else {
                verdict(bytes, field)
            };
        }
        results.push(result);
    }
    Ok(results)
}

fn handle(owner: Peer, reply: Vec<u8>, deadline: isize) -> Result<(), isize> {
    let search = Peer {
        pid: le_u64(&reply, 0).ok_or(-22isize)?,
        instance: le_u64(&reply, 8).ok_or(-22isize)?,
        send_cap: 0,
    };
    let field = reply.get(16..).ok_or(-22isize)?;
    if !valid_term(field.strip_prefix(&[0]).unwrap_or(field)) {
        return Err(-22);
    }
    owner.send(LINK, &search.grant()?.to_le_bytes())?;
    let grants = wait(owner, GRANTS, deadline)?;
    let (id, refs) = wait_message(search, REFS, deadline)?;
    let mut receipt = id.to_le_bytes().to_vec();
    receipt.extend_from_slice(&audit(&refs, &grants, field)?);
    owner.send(FINDINGS, &receipt)?;

    Ok(())
}
#[unsafe(no_mangle)]
fn main() -> i32 {
    serve(env!("CARGO_BIN_NAME"), AgentType::Auditor, handle)
}
