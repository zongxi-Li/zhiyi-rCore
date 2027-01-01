#![no_std]
#![no_main]
extern crate alloc;
use alloc::vec::Vec;
use user_lib::{AgentType, team_ipc::*, team_worker::serve};

fn prioritize(owner: Peer, packet: Vec<u8>, deadline: isize) -> Result<(), isize> {
    let flags = packet.get(9..).ok_or(-22isize)?;
    if !matches!(packet[0], 3..=5) || flags.len() > LIMIT {
        return Err(-22);
    }
    let mut reply = packet[1..9].to_vec();
    let mut uncertain = Vec::new();
    for (index, flag) in flags.iter().enumerate() {
        match flag {
            b'!' => reply.push(index as u8),
            b'?' => uncertain.push(index as u8),
            b'+' => (),
            _ => return Err(-22),
        }
    }
    reply.extend(uncertain);
    // Ask the owner to delegate verification only for a nonempty queue
    // or an explicitly mandatory check. No endpoint or file grant is chosen here.
    if packet[0] != 3 {
        let mut proposal = packet[1..9].to_vec();
        proposal.push(u8::from(packet[0] == 5 || reply.len() > 8));
        let request = owner.send(ASSIST, &proposal)?;
        let decision = user_lib::team_worker::wait(owner, RESOLUTION, deadline)?;
        if decision.len() != 9
            || decision[..8] != request.to_le_bytes()
            || decision[8] != proposal[8]
        {
            return Err(-13);
        }
    }
    owner.send(PRIORITIES, &reply)?;
    Ok(())
}

#[unsafe(no_mangle)]
fn main() -> i32 {
    serve(env!("CARGO_BIN_NAME"), AgentType::Coordinator, prioritize)
}
