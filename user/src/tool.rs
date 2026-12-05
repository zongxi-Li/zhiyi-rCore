use crate::agent_runtime_abi::*;
use crate::syscall::syscall;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

static REQUEST_ID: AtomicU64 = AtomicU64::new(1);

pub enum Argument<'a> {
    Number(u64),
    Text(&'a str),
    Bytes(&'a [u8]),
}

pub struct Reply<'a> {
    pub tool: u32,
    pub request: u64,
    pub context_sequence: u64,
    pub result_type: u32,
    pub error: i32,
    pub data: &'a [u8],
}

pub fn list(index: usize, out: &mut [u8; TOOL_DESCRIPTOR_SIZE]) -> Result<bool, isize> {
    let ret = syscall(
        SYSCALL_TOOL_LIST,
        [
            RUNTIME_ABI_VERSION as usize,
            index,
            out.as_mut_ptr() as usize,
        ],
    );
    if ret < 0 { Err(ret) } else { Ok(ret != 0) }
}

fn tlv(out: &mut Vec<u8>, kind: u8, value: &[u8]) -> Result<(), isize> {
    if value.len() > TOOL_MAX_INPUT.saturating_sub(out.len().saturating_add(4)) {
        return Err(-22);
    }
    out.try_reserve(4 + value.len()).map_err(|_| -12isize)?;
    out.extend_from_slice(&[kind, 0]);
    out.extend_from_slice(&(value.len() as u16).to_le_bytes());
    out.extend_from_slice(value);
    Ok(())
}

pub fn call<'a>(
    id: u32,
    cap: u64,
    args: &[Argument<'_>],
    out: &'a mut [u8],
) -> Result<Reply<'a>, isize> {
    invoke(id, None, cap, args, out)
}

pub fn call_named<'a>(
    name: &str,
    cap: u64,
    args: &[Argument<'_>],
    out: &'a mut [u8],
) -> Result<Reply<'a>, isize> {
    invoke(0, Some(name), cap, args, out)
}

fn invoke<'a>(
    id: u32,
    name: Option<&str>,
    cap: u64,
    args: &[Argument<'_>],
    out: &'a mut [u8],
) -> Result<Reply<'a>, isize> {
    if args.len() > TOOL_MAX_ARGS {
        return Err(-22);
    }
    let mut request = Vec::new();
    request
        .try_reserve_exact(TOOL_REQUEST_HEADER)
        .map_err(|_| -12isize)?;
    request.resize(TOOL_REQUEST_HEADER, 0);
    if let Some(name) = name {
        tlv(&mut request, ARG_TEXT, name.as_bytes())?;
    }
    for arg in args {
        match arg {
            Argument::Number(n) => tlv(&mut request, ARG_U64, &n.to_le_bytes())?,
            Argument::Text(s) => tlv(&mut request, ARG_TEXT, s.as_bytes())?,
            Argument::Bytes(b) => tlv(&mut request, ARG_BYTES, b)?,
        }
    }
    request[..4].copy_from_slice(&RUNTIME_ABI_VERSION.to_le_bytes());
    let size = request.len() as u32;
    request[4..8].copy_from_slice(&size.to_le_bytes());
    request[8..12].copy_from_slice(&id.to_le_bytes());
    request[12..14].copy_from_slice(&(args.len() as u16).to_le_bytes());
    request[24..32].copy_from_slice(&cap.to_le_bytes());
    let bytes = call_packet(&mut request, out)?;
    Ok(Reply {
        tool: le_u32(bytes, 4).ok_or(-5isize)?,
        request: le_u64(bytes, 8).ok_or(-5isize)?,
        error: le_u32(bytes, 20).ok_or(-5isize)? as i32,
        result_type: le_u32(bytes, 24).ok_or(-5isize)?,
        context_sequence: le_u64(bytes, 32).ok_or(-5isize)?,
        data: bytes.get(TOOL_RESPONSE_HEADER..).ok_or(-5isize)?,
    })
}

/// Assign a request ID in the current process. Serialize calls across threads.
pub fn call_packet<'a>(request: &mut [u8], out: &'a mut [u8]) -> Result<&'a [u8], isize> {
    if !(TOOL_REQUEST_HEADER..=TOOL_MAX_INPUT).contains(&request.len())
        || le_u32(request, 4) != Some(request.len() as u32)
    {
        return Err(-22);
    }
    let id = REQUEST_ID
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .map_err(|_| -75isize)?;
    request[16..24].copy_from_slice(&id.to_le_bytes());
    let ret = syscall(
        SYSCALL_TOOL_CALL,
        [
            request.as_ptr() as usize,
            out.as_mut_ptr() as usize,
            out.len(),
        ],
    );
    if ret < 0 {
        Err(ret)
    } else {
        out.get(..ret as usize).ok_or(-5)
    }
}
