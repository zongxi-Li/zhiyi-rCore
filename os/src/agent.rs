//! Agent-aware kernel subsystem.
//!
//! Policy and large context payloads remain in userspace. The PCB stores only
//! bounded metadata and the virtual-memory region contract.

pub const AGENT_ABI_VERSION: u32 = 1;
pub const DEFAULT_CONTEXT_PAGES: usize = 8;
pub const MAX_AGENT_CONTEXT_PAGES: usize = 16;
pub const WORKING_CONTEXT_PAGES: usize = 8;
pub const MAX_AGENT_PATH_LEN: usize = 128;

#[derive(Clone, Copy, Debug)]
pub struct AgentRegions {
    pub path_base: usize,
    pub path_size: usize,
    pub working_base: usize,
    pub working_size: usize,
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentType {
    General = 0,
    Monitor = 1,
    Worker = 2,
    Coordinator = 3,
    Auditor = 4,
}

impl AgentType {
    pub fn from_raw(value: usize) -> Option<Self> {
        match value {
            0 => Some(Self::General),
            1 => Some(Self::Monitor),
            2 => Some(Self::Worker),
            3 => Some(Self::Coordinator),
            4 => Some(Self::Auditor),
            _ => None,
        }
    }
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentLoopState {
    Created = 0,
    Ready = 1,
    Running = 2,
    Waiting = 3,
    Completed = 4,
    Failed = 5,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AgentContextMeta {
    /// User virtual address in the owning Agent's address space.
    pub base: usize,
    pub size: usize,
    pub pages: usize,
    /// Physical slot of the oldest live Context Node.
    pub head: usize,
    pub count: usize,
    pub version: u64,
    pub next_sequence: u64,
}

impl AgentContextMeta {
    pub const fn new(base: usize, size: usize, pages: usize) -> Self {
        Self {
            base,
            size,
            pages,
            head: 0,
            count: 0,
            version: 1,
            next_sequence: 1,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct AgentProcessConfig {
    pub agent_type: AgentType,
    pub context_pages: usize,
    pub bridge_boot_id: Option<u64>,
}

#[derive(Clone, Copy, Debug)]
pub struct AgentControlBlock {
    pub agent_type: AgentType,
    pub loop_state: AgentLoopState,
    pub heartbeat_interval_ms: usize,
    pub context_quota_pages: usize,
    pub context: AgentContextMeta,
    pub regions: AgentRegions,
    pub last_tool_request: u64,
}

impl AgentControlBlock {
    pub const fn new(
        config: AgentProcessConfig,
        regions: AgentRegions,
    ) -> Self {
        Self {
            agent_type: config.agent_type,
            loop_state: AgentLoopState::Created,
            heartbeat_interval_ms: 0,
            context_quota_pages: config.context_pages,
            context: AgentContextMeta::new(
                regions.path_base,
                regions.path_size,
                config.context_pages,
            ),
            regions,
            last_tool_request: 0,
        }
    }

    pub fn reset_context_region(&mut self, regions: AgentRegions) {
        self.context = AgentContextMeta::new(
            regions.path_base,
            regions.path_size,
            self.context_quota_pages,
        );
        self.regions = regions;
        self.last_tool_request = 0;
    }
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
    /// Virtual address in the target Agent's address space, not the caller's.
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
