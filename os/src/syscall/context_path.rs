//! Context Path calls operate only on the calling Agent.

use crate::agent::AgentContextMeta;
use crate::context_path::EINVAL;
use crate::context_path_abi::{CONTEXT_ABI_VERSION, ContextPathInfo, ContextPushArgs};
use crate::mm::{MemorySet, try_copy_from_user, try_copy_to_user};
use crate::task::current_process;

const EACCES: isize = -13;

fn with_context(
    abi: usize,
    reserved: usize,
    operation: impl FnOnce(&mut AgentContextMeta, &mut MemorySet) -> Result<isize, isize>,
) -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    let inner = &mut *inner;
    let Some(agent) = inner.agent.as_mut() else {
        return EACCES;
    };
    if abi != CONTEXT_ABI_VERSION as usize || reserved != 0 {
        return EINVAL;
    }
    operation(&mut agent.context, &mut inner.memory_set).unwrap_or_else(|error| error)
}

pub(super) fn sys_context_push(abi: usize, input: usize, reserved: usize) -> isize {
    with_context(abi, reserved, |path, memory| {
        let mut args = ContextPushArgs::default();
        // Every bit pattern is valid and the ABI layout has no padding.
        let bytes = unsafe {
            core::slice::from_raw_parts_mut(
                core::ptr::from_mut(&mut args).cast(),
                core::mem::size_of::<ContextPushArgs>(),
            )
        };
        try_copy_from_user(memory.token(), input as *const u8, bytes)?;
        path.push_context(memory, args)
    })
}

pub(super) fn sys_context_query(abi: usize, sequence: usize, output: usize) -> isize {
    with_context(abi, 0, |path, memory| {
        let info = path.query_context(memory, sequence as u64)?;
        // All fields are initialized and the ABI layout has no padding.
        let bytes = unsafe {
            core::slice::from_raw_parts(
                core::ptr::from_ref(&info).cast(),
                core::mem::size_of::<ContextPathInfo>(),
            )
        };
        try_copy_to_user(memory.token(), output as *mut u8, bytes)?;
        Ok(0)
    })
}

pub(super) fn sys_context_rollback(abi: usize, sequence: usize, reserved: usize) -> isize {
    with_context(abi, reserved, |path, memory| {
        path.rollback_context(memory, sequence as u64)
    })
}

pub(super) fn sys_context_clear(abi: usize, arg1: usize, arg2: usize) -> isize {
    with_context(abi, arg1 | arg2, |path, memory| path.clear_context(memory))
}
