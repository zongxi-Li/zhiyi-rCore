//! Agent process creation and metadata syscalls.
use crate::agent_domain::{
    AGENT_DOMAIN_ABI_VERSION, AgentDomainInfo, AgentDomainSnapshot, query_owned_agent_domain,
    release_agent_domain,
};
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

pub fn sys_working_context(version: usize, output: usize, reserved: usize) -> isize {
    use crate::agent_runtime_abi::{RUNTIME_ABI_VERSION, WorkingContextInfo};
    use crate::config::PAGE_SIZE;

    if version != RUNTIME_ABI_VERSION as usize || reserved != 0 {
        return EINVAL;
    }
    let process = current_process();
    let inner = process.inner_exclusive_access();
    let Some(agent) = inner.agent else {
        return EACCES;
    };
    let info = WorkingContextInfo {
        abi_version: RUNTIME_ABI_VERSION,
        page_size: PAGE_SIZE as u32,
        base: agent.regions.working_base as u64,
        size: agent.regions.working_size as u64,
        quota_pages: (agent.regions.working_size / PAGE_SIZE) as u32,
        reserved: 0,
    };
    // This integer-only ABI struct has no padding.
    let bytes = unsafe {
        core::slice::from_raw_parts(core::ptr::from_ref(&info).cast(), size_of::<WorkingContextInfo>())
    };
    try_copy_to_user(inner.get_user_token(), output as *mut u8, bytes).map_or_else(|e| e, |()| 0)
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
    let elf_data = match inode.read_elf() {
        Ok(data) => data,
        Err(error) => return error,
    };

    let parent = current_process();
    let config = AgentProcessConfig {
        agent_type,
        context_pages: pages,
        bridge_boot_id: None,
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


/// Query the logical AgentDomain for self (pid=0) or a direct child process.
pub fn sys_agent_domain_info(pid: usize, info_ptr: usize) -> isize {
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

    let binding = {
        let target_inner = target.inner_exclusive_access();
        match target_inner.agent_domain.clone() {
            Some(binding) => binding,
            None => return EINVAL,
        }
    };
    copy_agent_domain_info(info_ptr, binding.domain.snapshot(), binding.generation)
}

/// Query a domain by logical ID as its creator, independently of child wait/reaping.
pub fn sys_agent_domain_info_by_id(domain_id: usize, info_ptr: usize) -> isize {
    if info_ptr == 0 {
        return EFAULT;
    }
    match query_owned_agent_domain(domain_id as u64, &current_process()) {
        Ok(snapshot) => copy_agent_domain_info(info_ptr, snapshot, 0),
        Err(error) => error,
    }
}

pub(super) fn copy_agent_domain_info(
    info_ptr: usize,
    snapshot: AgentDomainSnapshot,
    process_generation: u64,
) -> isize {
    let info = AgentDomainInfo {
        abi_version: AGENT_DOMAIN_ABI_VERSION,
        state: snapshot.state as u32,
        domain_id: snapshot.domain_id,
        generation: snapshot.generation,
        process_generation,
        owner_pid: snapshot.owner_pid,
        primary_pid: snapshot.primary_pid,
        member_count: snapshot.member_count,
        last_exit_code: snapshot.last_exit_code,
        has_exit_code: snapshot.has_exit_code as u32,
    };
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

/// Release a terminal AgentDomain created by the calling process.
pub fn sys_agent_domain_release(domain_id: usize) -> isize {
    let caller = current_process();
    match release_agent_domain(domain_id as u64, &caller) {
        Ok(()) => 0,
        Err(error) => error,
    }
}
