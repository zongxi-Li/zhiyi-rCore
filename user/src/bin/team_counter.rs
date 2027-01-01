#![no_std]
#![no_main]
extern crate alloc;
use alloc::vec::Vec;
use user_lib::{AgentType, team_ipc::*, team_worker::serve};

// Independent implementation. Only the correlation id and verdicts are
// supplied; this role has neither file identities nor snapshot handles.
fn count_flags(packet: &[u8]) -> Result<[u8; 11], isize> {
    let flags = packet.get(9..).ok_or(-22isize)?;
    if flags.len() > LIMIT || !flags.iter().all(|v| b"!+?".contains(v)) {
        return Err(-22);
    }
    let mut reply = [0; 11];
    reply[..8].copy_from_slice(&packet[1..9]);
    for (i, key) in b"!+?".iter().enumerate() {
        reply[8 + i] = flags.iter().filter(|v| *v == key).count() as u8;
    }
    // Keep the total unchanged to exercise the manager's per-bucket check.
    #[cfg(feature = "team-disagree-test")]
    if reply[9] > 0 {
        reply[9] -= 1;
        reply[8] += 1;
    }
    Ok(reply)
}

fn handle(owner: Peer, reply: Vec<u8>, _deadline: isize) -> Result<(), isize> {
    if reply.first() != Some(&2) {
        return Err(-22);
    }
    owner.send(TOTALS, &count_flags(&reply)?)?;
    Ok(())
}
#[unsafe(no_mangle)]
fn main() -> i32 {
    serve(env!("CARGO_BIN_NAME"), AgentType::Coordinator, handle)
}
