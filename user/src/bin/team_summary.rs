#![no_std]
#![no_main]
extern crate alloc;
use alloc::vec::Vec;
use user_lib::agent_runtime_abi::le_u64;
use user_lib::{AgentType, team_ipc::*, team_worker::serve};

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

fn handle(owner: Peer, reply: Vec<u8>, _deadline: isize) -> Result<(), isize> {
    #[cfg(feature = "team-fault-test")]
    if reply.first() == Some(&0) {
        return Err(-11);
    }
    if !matches!(reply.first(), Some(0 | 1)) {
        return Err(-22);
    }
    owner.send(TOTALS, &summarize(&reply)?)?;
    Ok(())
}
#[unsafe(no_mangle)]
fn main() -> i32 {
    serve(env!("CARGO_BIN_NAME"), AgentType::Coordinator, handle)
}
