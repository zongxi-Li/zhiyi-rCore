//! Agent process creation and metadata syscalls.
use crate::agent::{
    AGENT_ABI_VERSION, AgentInfo, AgentProcessConfig, AgentType, DEFAULT_CONTEXT_PAGES,
    MAX_AGENT_CONTEXT_PAGES, MAX_AGENT_PATH_LEN,
};
use crate::agent_domain::{
    AgentDomainInfo, close_agent_domain, query_owned_agent_domain, release_agent_domain,
};
use crate::fs::{OpenFlags, open_file};
use crate::mm::{translated_str_checked, try_copy_to_user};
use crate::task::{ProcessControlBlock, ProcessIdentity, current_process, current_user_token};
use alloc::sync::Arc;
use core::mem::size_of;

const EACCES: isize = -13;
const EFAULT: isize = -14;
const EINVAL: isize = -22;
const ENOENT: isize = -2;

/// Create a child Agent from an ELF application in the root filesystem.
/// Arguments: path pointer, AgentType value, Context page quota.
pub fn sys_agent_create(path_ptr: usize, agent_type_raw: usize, context_pages: usize) -> isize {
    if path_ptr == 0 {
        return EFAULT;
    }
    let token = current_user_token();
    let path = match translated_str_checked(token, path_ptr as *const u8, MAX_AGENT_PATH_LEN) {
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
    let elf_data = match inode.try_read_all() {
        Ok(data) => data,
        Err(error) => return error,
    };

    let parent = current_process();
    let config = AgentProcessConfig {
        agent_type,
        context_pages: pages,
    };
    match ProcessControlBlock::new_agent(&elf_data, config, parent) {
        Ok(child) => child.getpid() as isize,
        Err(error) => error,
    }
}

/// Query self with pid=0, or one of the caller's direct child Agents.
/// context_base is a virtual address in the target process, not the caller.
pub fn sys_agent_info(pid: usize, info_ptr: usize) -> isize {
    if info_ptr == 0 {
        return EFAULT;
    }

    let caller = current_process();
    let target = match self_or_child(&caller, pid) {
        Ok(target) => target,
        Err(error) => return error,
    };
    let target_pid = target.getpid();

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
        reserved: 0,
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
    // The ABI explicitly initializes all 72 bytes, including the reserved field.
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

fn self_or_child(
    caller: &Arc<ProcessControlBlock>,
    pid: usize,
) -> Result<Arc<ProcessControlBlock>, isize> {
    if pid == 0 || pid == caller.getpid() {
        return Ok(caller.clone());
    }
    caller
        .inner_exclusive_access()
        .children
        .iter()
        .find(|child| child.getpid() == pid)
        .cloned()
        .ok_or(EACCES)
}

pub fn sys_agent_domain_info(pid: usize, info_ptr: usize) -> isize {
    if info_ptr == 0 {
        return EFAULT;
    }
    let target = match self_or_child(&current_process(), pid) {
        Ok(target) => target,
        Err(error) => return error,
    };
    let inner = target.inner_exclusive_access();
    let Some(binding) = inner.agent_domain else {
        return EINVAL;
    };
    let result = binding.query(target.identity(), inner.is_zombie);
    drop(inner);
    result.map_or_else(|error| error, |info| copy_agent_domain_info(info_ptr, info))
}

pub fn sys_agent_domain_info_by_id(domain_id: usize, info_ptr: usize) -> isize {
    if info_ptr == 0 {
        return EFAULT;
    }
    query_owned_agent_domain(domain_id as u64, current_process().identity())
        .map_or_else(|error| error, |info| copy_agent_domain_info(info_ptr, info))
}

fn copy_agent_domain_info(info_ptr: usize, info: AgentDomainInfo) -> isize {
    let bytes = unsafe {
        core::slice::from_raw_parts(
            (&info as *const AgentDomainInfo).cast::<u8>(),
            size_of::<AgentDomainInfo>(),
        )
    };
    match try_copy_to_user(current_user_token(), info_ptr as *mut u8, bytes) {
        Ok(()) => 0,
        Err(error) => error,
    }
}

/// Legacy release can only act on the initial epoch.
pub fn sys_agent_domain_release(domain_id: usize) -> isize {
    sys_agent_domain_release_fenced(domain_id, 1)
}

pub fn sys_agent_process_instance(pid: usize) -> isize {
    self_or_child(&current_process(), pid).map_or_else(
        |error| error,
        |process| process.identity().instance as isize,
    )
}

pub fn sys_agent_domain_transfer(expected: usize, pid: usize, instance: usize) -> isize {
    let process = current_process();
    let Some(binding) = process.inner_exclusive_access().agent_domain else {
        return EINVAL;
    };
    let successor = ProcessIdentity {
        pid,
        instance: instance as u64,
    };
    binding
        .transfer(expected as u64, successor)
        .map_or_else(|error| error, |()| 0)
}

pub fn sys_agent_domain_close(domain_id: usize, expected: usize) -> isize {
    close_agent_domain(
        domain_id as u64,
        expected as u64,
        current_process().identity(),
    )
    .map_or_else(|error| error, |()| 0)
}

pub fn sys_agent_domain_release_fenced(domain_id: usize, expected: usize) -> isize {
    release_agent_domain(
        domain_id as u64,
        expected as u64,
        current_process().identity(),
    )
    .map_or_else(|error| error, |()| 0)
}
