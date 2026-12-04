//! Userspace mirror of the Agent-OS ABI. Keep field order and repr(C) stable.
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
