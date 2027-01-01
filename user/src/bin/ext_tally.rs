#![no_std]
#![no_main]
extern crate alloc;
use alloc::vec::Vec;
use user_lib::{AgentType, team_ipc::*, team_worker::serve};

// flags_v1: tag 2, correlation id, one verdict per record. No file metadata.
fn tally(owner: Peer, packet: Vec<u8>, _deadline: isize) -> Result<(), isize> {
    if packet.first() != Some(&2) || !(9..=9 + LIMIT).contains(&packet.len()) {
        return Err(-22);
    }
    let mut receipt = [0u8; 11];
    receipt[..8].copy_from_slice(&packet[1..9]);
    for flag in &packet[9..] {
        match flag {
            b'!' => receipt[8] += 1,
            b'+' => receipt[9] += 1,
            b'?' => receipt[10] += 1,
            _ => return Err(-22),
        }
    }
    owner.send(TOTALS, &receipt)?;
    Ok(())
}

#[unsafe(no_mangle)]
fn main() -> i32 {
    serve(env!("CARGO_BIN_NAME"), AgentType::Coordinator, tally)
}
