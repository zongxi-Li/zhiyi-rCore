//! Userspace mirror of the Agent-OS ABI. Keep field order and repr(C) stable.

use crate::context_path_abi::{
    CONTEXT_NO_SLOT, CONTEXT_SUMMARY_MAX, ContextNode, ContextPathInfo, ContextPushArgs,
};
use crate::syscall::{
    sys_context_clear, sys_context_push, sys_context_query, sys_context_rollback,
};

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentType {
    General = 0,
    Monitor = 1,
    Worker = 2,
    Coordinator = 3,
    Auditor = 4,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct AgentInfo {
    pub abi_version: u32,
    pub reserved: u32,
    pub pid: usize,
    pub agent_type: u32,
    pub loop_state: u32,
    pub heartbeat_interval_ms: usize,
    pub context_base: usize,
    pub context_size: usize,
    pub context_pages: usize,
    pub context_count: usize,
    pub context_version: u64,
}

const _: () = {
    use core::mem::{align_of, offset_of, size_of};
    assert!(size_of::<AgentInfo>() == 72 && align_of::<AgentInfo>() == 8);
    assert!(offset_of!(AgentInfo, abi_version) == 0);
    assert!(offset_of!(AgentInfo, reserved) == 4);
    assert!(offset_of!(AgentInfo, pid) == 8);
    assert!(offset_of!(AgentInfo, agent_type) == 16);
    assert!(offset_of!(AgentInfo, loop_state) == 20);
    assert!(offset_of!(AgentInfo, heartbeat_interval_ms) == 24);
    assert!(offset_of!(AgentInfo, context_base) == 32);
    assert!(offset_of!(AgentInfo, context_size) == 40);
    assert!(offset_of!(AgentInfo, context_pages) == 48);
    assert!(offset_of!(AgentInfo, context_count) == 56);
    assert!(offset_of!(AgentInfo, context_version) == 64);
};

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentDomainState {
    Active = 0,
    Degraded = 1,
    Recoverable = 2,
    Recovering = 3,
    Completed = 4,
    Failed = 5,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct AgentDomainInfo {
    pub abi_version: u32,
    pub state: u32,
    pub domain_id: u64,
    pub generation: u64,
    pub process_generation: u64,
    pub owner_pid: usize,
    pub primary_pid: usize,
    pub member_count: usize,
    pub last_exit_code: i32,
    pub has_exit_code: u32,
}

const _: () = {
    use core::mem::{align_of, offset_of, size_of};
    assert!(size_of::<AgentDomainInfo>() == 64 && align_of::<AgentDomainInfo>() == 8);
    assert!(offset_of!(AgentDomainInfo, abi_version) == 0);
    assert!(offset_of!(AgentDomainInfo, state) == 4);
    assert!(offset_of!(AgentDomainInfo, domain_id) == 8);
    assert!(offset_of!(AgentDomainInfo, generation) == 16);
    assert!(offset_of!(AgentDomainInfo, process_generation) == 24);
    assert!(offset_of!(AgentDomainInfo, owner_pid) == 32);
    assert!(offset_of!(AgentDomainInfo, primary_pid) == 40);
    assert!(offset_of!(AgentDomainInfo, member_count) == 48);
    assert!(offset_of!(AgentDomainInfo, last_exit_code) == 56);
    assert!(offset_of!(AgentDomainInfo, has_exit_code) == 60);
};

const EAGAIN: isize = -11;
const EINVAL: isize = -22;

/// Append two byte summaries, returning the kernel-assigned sequence.
pub fn context_push(request: &[u8], result: &[u8], flags: u32) -> Result<u64, isize> {
    if request.len() > CONTEXT_SUMMARY_MAX || result.len() > CONTEXT_SUMMARY_MAX {
        return Err(EINVAL);
    }
    let args = ContextPushArgs {
        request_ptr: request.as_ptr() as u64,
        result_ptr: result.as_ptr() as u64,
        request_len: request.len() as u32,
        result_len: result.len() as u32,
        flags,
        reserved: 0,
    };
    let status = sys_context_push(&args);
    if status < 0 {
        Err(status)
    } else {
        Ok(status as u64)
    }
}

/// Query the entire path, or locate a specific sequence in the path.
pub fn context_query(sequence: Option<u64>) -> Result<ContextPath, isize> {
    if sequence == Some(0) {
        return Err(EINVAL);
    }
    let mut info = ContextPathInfo::default();
    status_result(sys_context_query(sequence.unwrap_or(0), &mut info))?;
    Ok(ContextPath { info })
}

/// Keep the specified node and all earlier live nodes.
pub fn context_rollback(sequence: u64) -> Result<(), isize> {
    status_result(sys_context_rollback(sequence))
}

/// Remove all live nodes, preserving the next sequence.
pub fn context_clear() -> Result<(), isize> {
    status_result(sys_context_clear())
}

fn status_result(status: isize) -> Result<(), isize> {
    if status == 0 { Ok(()) } else { Err(status) }
}

/// Snapshot of the kernel-owned path in the current Agent image.
#[derive(Debug)]
pub struct ContextPath {
    info: ContextPathInfo,
}

impl ContextPath {
    pub fn info(&self) -> &ContextPathInfo {
        &self.info
    }

    /// Read the matching slot of a sequence query directly from the Context Region.
    pub fn matched_node(&self) -> Result<Option<ContextNode>, isize> {
        if self.info.slot == CONTEXT_NO_SLOT {
            Ok(None)
        } else {
            self.read_slot(self.info.slot).map(Some)
        }
    }

    /// Visit nodes from oldest to newest. A stale snapshot stops the iterator with EAGAIN.
    pub fn iter(&self) -> ContextPathIter<'_> {
        ContextPathIter {
            path: self,
            index: 0,
        }
    }

    fn read_slot(&self, slot: u32) -> Result<ContextNode, isize> {
        let address = self.info.base as usize + slot as usize * core::mem::size_of::<ContextNode>();
        // The info and slot originate from the kernel. The region remains mapped for
        // this image, including while another thread of the Agent runs. Use a by-value
        // read and check the version after copying in case that thread changed the ring.
        let node = unsafe { (address as *const ContextNode).read_volatile() };
        if context_query(None)?.info.version != self.info.version {
            return Err(EAGAIN);
        }
        Ok(node)
    }
}

pub struct ContextPathIter<'a> {
    path: &'a ContextPath,
    index: u32,
}

impl Iterator for ContextPathIter<'_> {
    type Item = Result<ContextNode, isize>;

    fn next(&mut self) -> Option<Self::Item> {
        let info = self.path.info();
        if self.index == info.count {
            return None;
        }
        let slot = (info.head + self.index) % info.capacity;
        let node = self.path.read_slot(slot);
        self.index = if node.is_ok() {
            self.index + 1
        } else {
            info.count
        };
        Some(node)
    }
}
