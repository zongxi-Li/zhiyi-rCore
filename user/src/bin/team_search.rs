#![no_std]
#![no_main]
extern crate alloc;
use alloc::vec::Vec;
use user_lib::agent_runtime_abi::le_u64;
use user_lib::team_worker::wait;
use user_lib::{AgentType, team_ipc::*, team_worker::serve};

fn handle(owner: Peer, reply: Vec<u8>, deadline: isize) -> Result<(), isize> {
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

    Ok(())
}
#[unsafe(no_mangle)]
fn main() -> i32 {
    serve(env!("CARGO_BIN_NAME"), AgentType::Worker, handle)
}
