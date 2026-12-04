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
