//! Bounded cross-Domain protocol used by the Guest team manager and runtime.
use crate::{
    agent_runtime_abi::*,
    tool::{
        self,
        Argument::{Bytes, Number},
    },
};
use alloc::{vec, vec::Vec};

pub const REQUEST: u64 = 0x50313300;
pub const DECISION: u64 = REQUEST + 1;
pub const SELECT: u64 = REQUEST + 2;
pub const CANDIDATES: u64 = REQUEST + 3;
pub const FINDINGS: u64 = REQUEST + 4;
pub const LINK: u64 = REQUEST + 5;
pub const GRANTS: u64 = REQUEST + 6;
pub const REFS: u64 = REQUEST + 7;
pub const SENT: u64 = REQUEST + 8;
pub const TOTALS: u64 = REQUEST + 9;
pub const WRITTEN: u64 = REQUEST + 10;
pub const PRIORITIES: u64 = REQUEST + 11;
pub const ASSIST: u64 = REQUEST + 12;
pub const RESOLUTION: u64 = REQUEST + 13;
pub const LIMIT: usize = 4;
pub const LEASE: u64 = 60000;
pub const DEADLINE: isize = 50000;

pub fn valid_term(bytes: &[u8]) -> bool {
    (1..=72).contains(&bytes.len())
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(b))
}

#[derive(Clone, Copy)]
pub struct Peer {
    pub pid: u64,
    pub instance: u64,
    pub send_cap: u64,
}

pub fn invoke(tool_id: u32, cap: u64, args: &[tool::Argument<'_>]) -> Result<Vec<u8>, isize> {
    let mut out = vec![0; TOOL_MAX_OUTPUT];
    let r = tool::call(tool_id, cap, args, &mut out)?;
    if r.error != 0 {
        return Err(r.error as isize);
    }
    Ok(r.data.to_vec())
}
impl Peer {
    pub fn grant(&self) -> Result<u64, isize> {
        let data = invoke(
            IPC_GRANT,
            0,
            &[Number(self.pid), Number(self.instance), Number(LEASE)],
        )?;
        le_u64(&data, 0).ok_or(-5)
    }
    pub fn send(&self, kind: u64, data: &[u8]) -> Result<u64, isize> {
        let result = invoke(
            SEND_MESSAGE,
            self.send_cap,
            &[
                Number(self.pid),
                Number(self.instance),
                Number(kind),
                Bytes(data),
            ],
        )?;
        le_u64(&result, 0).ok_or(-5)
    }
    pub fn take(&self, kind: u64) -> Result<Option<Vec<u8>>, isize> {
        Ok(self.receive(kind)?.map(|(_, bytes)| bytes))
    }
    pub fn receive(&self, kind: u64) -> Result<Option<(u64, Vec<u8>)>, isize> {
        match invoke(
            RECEIVE_FROM,
            0,
            &[Number(self.pid), Number(self.instance), Number(kind)],
        ) {
            Ok(msg) => Ok(Some((
                le_u64(&msg, 0).ok_or(-5isize)?,
                msg.get(MESSAGE_HEADER..).ok_or(-5isize)?.to_vec(),
            ))),
            Err(-11) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Interpret only a complete record. A positive alert takes precedence.
pub fn verdict(bytes: &[u8], field: &[u8]) -> u8 {
    let mut result = b'?';
    for token in bytes.split(u8::is_ascii_whitespace) {
        if let Some(value) = token.strip_prefix(field).and_then(|v| v.strip_prefix(b"=")) {
            match value {
                b"alert" => {
                    result = b'!';
                    break;
                }
                b"ready" => result = b'+',
                _ => (),
            }
        }
    }
    result
}
