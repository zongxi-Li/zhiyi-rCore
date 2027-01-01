#![no_std]
#![no_main]
extern crate alloc;
use alloc::vec::Vec;
use user_lib::agent_runtime_abi::le_u64;
use user_lib::{AgentType, team_ipc::*, team_worker::serve};
use user_lib::{
    agent_runtime_abi::FS_WRITE,
    tool::Argument::{Bytes, Number},
};

fn handle(owner: Peer, reply: Vec<u8>, _deadline: isize) -> Result<(), isize> {
    // One fixed destination with a write-only lease, never a source file.
    let id = le_u64(&reply, 0).ok_or(-22isize)?;
    let handle = le_u64(&reply, 8).filter(|h| *h != 0).ok_or(-22isize)?;
    let content = reply.get(16..).ok_or(-22isize)?;
    let receipt = invoke(FS_WRITE, handle, &[Number(id), Number(0), Bytes(content)])?;
    owner.send(WRITTEN, &receipt)?;

    Ok(())
}
#[unsafe(no_mangle)]
fn main() -> i32 {
    serve(env!("CARGO_BIN_NAME"), AgentType::General, handle)
}
