//! Agent process creation and metadata syscalls.
use crate::agent::{
    AgentInfo, AgentProcessConfig, AgentType, AGENT_ABI_VERSION,
    DEFAULT_CONTEXT_PAGES, MAX_AGENT_CONTEXT_PAGES, MAX_AGENT_PATH_LEN,
};
use crate::fs::{open_file, OpenFlags};
use crate::mm::{translated_str_checked, try_copy_to_user};
use crate::task::{
    current_process, current_user_token, ProcessControlBlock,
};
use alloc::sync::Arc;
use core::mem::size_of;

const EACCES: isize = -13;
const EFAULT: isize = -14;
const EINVAL: isize = -22;
const ENOENT: isize = -2;
const ENOEXEC: isize = -8;

fn read_u16(data: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(offset..offset + 2)?.try_into().ok()?))
}

fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(offset..offset + 4)?.try_into().ok()?))
}

fn read_u64(data: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_le_bytes(data.get(offset..offset + 8)?.try_into().ok()?))
}

/// Validate ELF64/RISC-V program-header ranges before the existing loader
/// indexes segment data. Malformed files must not turn a syscall into a panic.
fn valid_agent_elf(data: &[u8]) -> bool {
    if data.len() < 64
        || data.get(0..4) != Some(&b"\x7fELF"[..])
        || data[4] != 2
        || data[5] != 1
        || !matches!(read_u16(data, 16), Some(2) | Some(3))
        || read_u16(data, 18) != Some(243)
    {
        return false;
    }

    let phoff = match read_u64(data, 32) {
        Some(value) if value >= 64 => value,
        _ => return false,
    };
    let phentsize = match read_u16(data, 54) {
        Some(value) if value >= 56 => value as u64,
        _ => return false,
    };
    let phnum = match read_u16(data, 56) {
        Some(value) if value > 0 => value as u64,
        _ => return false,
    };
    let table_size = match phentsize.checked_mul(phnum) {
        Some(value) => value,
        None => return false,
    };
    match phoff.checked_add(table_size) {
        Some(value) if value <= data.len() as u64 => {}
        _ => return false,
    }

    let mut load_segments = 0usize;
    for index in 0..phnum {
        let entry_offset = match phoff.checked_add(index * phentsize) {
            Some(value) => value as usize,
            None => return false,
        };
        if read_u32(data, entry_offset) != Some(1) {
            continue;
        }
        load_segments += 1;
        let file_offset = match read_u64(data, entry_offset + 8) {
            Some(value) => value,
            None => return false,
        };
        let virtual_address = match read_u64(data, entry_offset + 16) {
            Some(value) => value,
            None => return false,
        };
        let file_size = match read_u64(data, entry_offset + 32) {
            Some(value) => value,
            None => return false,
        };
        let memory_size = match read_u64(data, entry_offset + 40) {
            Some(value) => value,
            None => return false,
        };
        if memory_size == 0
            || file_size > memory_size
            || file_offset.checked_add(file_size).map_or(true, |end| end > data.len() as u64)
            || virtual_address.checked_add(memory_size).map_or(true, |end| end > (1u64 << 38))
        {
            return false;
        }
    }
    load_segments > 0
}

/// Create a child Agent from an ELF application in the root filesystem.
/// Arguments: path pointer, AgentType value, Context page quota.
pub fn sys_agent_create(path_ptr: usize, agent_type_raw: usize, context_pages: usize) -> isize {
    if path_ptr == 0 {
        return EFAULT;
    }
    let token = current_user_token();
    let path = match translated_str_checked(
        token,
        path_ptr as *const u8,
        MAX_AGENT_PATH_LEN,
    ) {
        Ok(path) if !path.is_empty() => path,
        Ok(_) => return EINVAL,
        Err(error) => return error,
    };
    let agent_type = match AgentType::from_raw(agent_type_raw) {
        Some(value) => value,
        None => return EINVAL,
    };
    let pages = if context_pages == 0 {
        DEFAULT_CONTEXT_PAGES
    } else {
        context_pages
    };
    if pages == 0 || pages > MAX_AGENT_CONTEXT_PAGES {
        return EINVAL;
    }

    let inode = match open_file(path.as_str(), OpenFlags::RDONLY) {
        Some(inode) => inode,
        None => return ENOENT,
    };
    let elf_data = inode.read_all();
    if !valid_agent_elf(elf_data.as_slice()) {
        return ENOEXEC;
    }

    let parent = current_process();
    let config = AgentProcessConfig {
        agent_type,
        context_pages: pages,
    };
    let child = ProcessControlBlock::new_agent(
        elf_data.as_slice(),
        config,
        Arc::clone(&parent),
    );
    child.getpid() as isize
}

/// Query self with pid=0, or one of the caller's direct child Agents.
/// context_base is a virtual address in the target process, not the caller.
pub fn sys_agent_info(pid: usize, info_ptr: usize) -> isize {
    if info_ptr == 0 {
        return EFAULT;
    }

    let caller = current_process();
    let target_pid = if pid == 0 { caller.getpid() } else { pid };
    let target = if target_pid == caller.getpid() {
        Arc::clone(&caller)
    } else {
        let child = {
            let caller_inner = caller.inner_exclusive_access();
            caller_inner
                .children
                .iter()
                .find(|child| child.getpid() == target_pid)
                .cloned()
        };
        match child {
            Some(process) => process,
            None => return EACCES,
        }
    };

    let agent = {
        let target_inner = target.inner_exclusive_access();
        if target_inner.is_zombie {
            return ENOENT;
        }
        match target_inner.agent {
            Some(agent) => agent,
            None => return EINVAL,
        }
    };
    let info = AgentInfo {
        abi_version: AGENT_ABI_VERSION,
        pid: target_pid,
        agent_type: agent.agent_type as u32,
        loop_state: agent.loop_state as u32,
        heartbeat_interval_ms: agent.heartbeat_interval_ms,
        context_base: agent.context.base,
        context_size: agent.context.size,
        context_pages: agent.context.pages,
        context_count: agent.context.count,
        context_version: agent.context.version,
    };
    let bytes = unsafe {
        core::slice::from_raw_parts(
            (&info as *const AgentInfo).cast::<u8>(),
            size_of::<AgentInfo>(),
        )
    };
    match try_copy_to_user(current_user_token(), info_ptr as *mut u8, bytes) {
        Ok(()) => 0,
        Err(error) => error,
    }
}
