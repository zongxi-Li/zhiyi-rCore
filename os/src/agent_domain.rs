//! Kernel-managed logical identity and lifecycle for Agent execution domains.
//!
//! An AgentDomain is the durable kernel-side identity of an Agent. Processes
//! are execution carriers attached to that identity; they may come and go
//! without changing the logical Agent ID. Semantic planning and large context
//! payloads remain in userspace.

use crate::sync::UPIntrFreeCell;
use crate::task::ProcessControlBlock;
use alloc::collections::BTreeMap;
use alloc::sync::{Arc, Weak};
use alloc::vec;
use alloc::vec::Vec;
use lazy_static::*;

pub const AGENT_DOMAIN_ABI_VERSION: u32 = 1;
pub const MAX_AGENT_DOMAINS: usize = 64;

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

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentProcessRole {
    Primary = 0,
    Worker = 1,
}

#[derive(Clone, Copy, Debug)]
struct AgentMember {
    pid: usize,
    generation: u64,
    role: AgentProcessRole,
}

/// Metadata retained after an authorized Worker file read and process exit.
#[derive(Clone, Copy)]
pub(crate) struct WorkerReadReceipt {
    pub generation: u64,
    pub pid: u64,
    pub instance: u64,
    pub file_id: u64,
    pub handle: u64,
    pub bytes_read: u64,
    pub context_sequence: u64,
    pub snapshot: Option<WorkerReadSnapshot>,
}

#[derive(Clone, Copy)]
pub(crate) struct WorkerReadSnapshot {
    pub version: u64,
    pub file_size: u64,
    pub content: [u8; crate::agent_runtime_abi::WORKER_SNAPSHOT_BYTES],
}

#[derive(Clone, Copy)]
pub(crate) struct MonitorTrace {
    pub generation: u64,
    pub domain_id: u64,
    pub pid: u64,
    pub instance: u64,
    pub primary_pid: u64,
    pub role: AgentProcessRole,
    pub context_version: u64,
    pub context_timestamp_ms: u64,
    pub context_tool_id: u64,
    pub context_errno: i64,
    pub wake: crate::agent_loop::BlockedWake,
    pub dispatches_at_query: u64,
    pub file_id: u64,
    pub match_count: u64,
    pub context_sequence: u64,
}

struct AgentDomainInner {
    heartbeat_trace: Option<MonitorTrace>,
    file_change_trace: Option<MonitorTrace>,
    worker_read_receipt: Option<WorkerReadReceipt>,
    owner: Option<Weak<ProcessControlBlock>>,
    generation: u64,
    state: AgentDomainState,
    primary_pid: usize,
    members: Vec<AgentMember>,
    primary_exit_code: Option<i32>,
    last_exit_code: Option<i32>,
}

impl AgentDomainInner {
    fn owned_by(&self, process: &Arc<ProcessControlBlock>) -> bool {
        self.owner
            .as_ref()
            .is_some_and(|owner| core::ptr::eq(owner.as_ptr(), Arc::as_ptr(process)))
    }
}

pub struct AgentDomain {
    pub(crate) cpu: Arc<crate::task::cpu::Group>,
    id: u64,
    owner_pid: usize,
    inner: UPIntrFreeCell<AgentDomainInner>,
}

/// A per-process binding to a logical AgentDomain.
#[derive(Clone)]
pub struct AgentDomainBinding {
    pub domain: Arc<AgentDomain>,
    pub generation: u64,
    pub role: AgentProcessRole,
}

#[derive(Clone, Copy, Debug)]
pub struct AgentDomainSnapshot {
    pub domain_id: u64,
    pub generation: u64,
    pub state: AgentDomainState,
    pub owner_pid: usize,
    pub primary_pid: usize,
    pub member_count: usize,
    pub last_exit_code: i32,
    pub has_exit_code: bool,
}

/// Stable userspace ABI for querying a process' logical AgentDomain.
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

impl AgentDomain {
    fn new(id: u64, owner: &Arc<ProcessControlBlock>, primary_pid: usize) -> Self {
        Self {
            id,
            cpu: crate::task::cpu::new_domain(owner),
            owner_pid: owner.getpid(),
            inner: unsafe {
                UPIntrFreeCell::new(AgentDomainInner {
                    owner: Some(Arc::downgrade(owner)),
                    worker_read_receipt: None,
                    heartbeat_trace: None,
                    file_change_trace: None,
                    generation: 1,
                    state: AgentDomainState::Active,
                    primary_pid,
                    members: vec![AgentMember {
                        pid: primary_pid,
                        generation: 1,
                        role: AgentProcessRole::Primary,
                    }],
                    primary_exit_code: None,
                    last_exit_code: None,
                })
            },
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub(crate) fn is_owned_by(&self, process: &Arc<ProcessControlBlock>) -> bool {
        self.inner.exclusive_access().owned_by(process)
    }

    pub(crate) fn has_live_member(self: &Arc<Self>, process: &Arc<ProcessControlBlock>) -> bool {
        let pcb = process.inner_exclusive_access();
        let Some(binding) = pcb.agent_domain.as_ref() else { return false };
        if pcb.is_zombie || !Arc::ptr_eq(&binding.domain, self) {
            return false;
        }
        let inner = self.inner.exclusive_access();
        binding.generation == inner.generation && inner.members.iter().any(|member| {
            member.pid == process.getpid() && member.generation == inner.generation
                && member.role == binding.role
        })
    }

    pub(crate) fn worker_read_receipt(
        &self,
        caller: &Arc<ProcessControlBlock>,
        generation: u64,
    ) -> Result<Option<WorkerReadReceipt>, isize> {
        let inner = self.inner.exclusive_access();
        if !inner.owned_by(caller) {
            return Err(-13);
        }
        if inner.generation != generation {
            return Err(-116);
        }
        Ok(inner.worker_read_receipt.filter(|record| record.generation == generation))
    }

    pub(crate) fn monitor_trace(
        &self,
        caller: &Arc<ProcessControlBlock>,
        generation: u64,
        event_kind: u64,
    ) -> Result<Option<MonitorTrace>, isize> {
        use crate::agent_runtime_abi::{FILE_CHANGED, HEARTBEAT};
        let inner = self.inner.exclusive_access();
        if !inner.owned_by(caller) {
            return Err(-13);
        }
        if inner.generation != generation {
            return Err(-116);
        }
        let trace = match event_kind {
            n if n == u64::from(HEARTBEAT) => inner.heartbeat_trace,
            n if n == u64::from(FILE_CHANGED) => inner.file_change_trace,
            _ => return Err(-22),
        };
        Ok(trace.filter(|record| record.generation == generation))
    }

    /// Rotate the active permission epoch without restarting existing members.
    pub(crate) fn rotate(self: &Arc<Self>, expected: u64)
        -> Result<u64, isize>
    {
        let mut inner = self.inner.exclusive_access();
        if inner.generation != expected {
            return Err(-116);
        }
        if inner.state != AgentDomainState::Active {
            return Err(EBUSY);
        }
        let generation = expected.checked_add(1).filter(|generation| *generation <= isize::MAX as u64)
            .ok_or(-75isize)?;
        // Interrupts remain masked across both passes, including PID resolution.
        for member in &inner.members {
            let process = crate::task::pid2process(member.pid).ok_or(-116isize)?;
            let pcb = process.inner_exclusive_access();
            let binding = pcb.agent_domain.as_ref().ok_or(-116isize)?;
            if pcb.is_zombie || binding.generation != expected || member.generation != expected
                || binding.role != member.role || !Arc::ptr_eq(&binding.domain, self) {
                return Err(-116);
            }
        }
        for member in &mut inner.members {
            let process = crate::task::pid2process(member.pid).expect("validated live member");
            let mut pcb = process.inner_exclusive_access();
            pcb.agent_domain.as_mut().unwrap().generation = generation;
            member.generation = generation;
        }
        inner.generation = generation;
        drop(inner);
        crate::agent_wait::rotate(self.id());
        Ok(generation)
    }

    /// Forget the creator and indicate whether there are any members left to drain.
    fn orphan_if_owned_by(&self, process: &Arc<ProcessControlBlock>) -> bool {
        let mut inner = self.inner.exclusive_access();
        if !inner.owned_by(process) {
            return false;
        }
        inner.owner = None;
        inner.members.is_empty()
    }

    pub fn snapshot(&self) -> AgentDomainSnapshot {
        let inner = self.inner.exclusive_access();
        AgentDomainSnapshot {
            domain_id: self.id,
            generation: inner.generation,
            state: inner.state,
            owner_pid: self.owner_pid,
            primary_pid: inner.primary_pid,
            member_count: inner.members.len(),
            last_exit_code: inner.last_exit_code.unwrap_or(0),
            has_exit_code: inner.last_exit_code.is_some(),
        }
    }

    fn attach_member(
        &self,
        pid: usize,
        generation: u64,
        role: AgentProcessRole,
    ) -> bool {
        let mut inner = self.inner.exclusive_access();
        if generation != inner.generation || inner.state != AgentDomainState::Active {
            return false;
        }
        if inner.members.iter().any(|member| member.pid == pid) {
            return false;
        }
        inner.members.push(AgentMember { pid, generation, role });
        true
    }

    fn detach_member(
        &self,
        pid: usize,
        generation: u64,
        role: AgentProcessRole,
        exit_code: i32,
    ) -> bool {
        let mut inner = self.inner.exclusive_access();
        let position = inner
            .members
            .iter()
            .position(|member| member.pid == pid && member.generation == generation);
        let Some(position) = position else {
            return false;
        };
        if inner.members[position].role != role {
            return false;
        }
        inner.members.remove(position);
        inner.last_exit_code = Some(exit_code);
        if role == AgentProcessRole::Primary && generation == inner.generation {
            inner.primary_pid = 0;
            inner.primary_exit_code = Some(exit_code);
        }
        if inner.primary_pid != 0 {
            inner.state = AgentDomainState::Active;
        } else if inner.members.is_empty() {
            let primary_exit = inner.primary_exit_code.unwrap_or(exit_code);
            inner.state = if primary_exit == 0 {
                AgentDomainState::Completed
            } else {
                AgentDomainState::Recoverable
            };
        } else {
            inner.state = AgentDomainState::Degraded;
        }
        inner.owner.is_none() && inner.members.is_empty()
    }

    /// Begin a new process generation after a recoverable failure.
    /// The caller must restore the semantic checkpoint before marking it active.
    pub fn begin_recovery(self: &Arc<Self>, new_primary_pid: usize) -> Option<AgentDomainBinding> {
        let mut inner = self.inner.exclusive_access();
        if inner.owner.is_none()
            || inner.state != AgentDomainState::Recoverable
            || !inner.members.is_empty()
        {
            return None;
        }
        let generation = inner.generation.checked_add(1)?;
        inner.generation = generation;
        inner.state = AgentDomainState::Recovering;
        inner.primary_pid = new_primary_pid;
        inner.primary_exit_code = None;
        inner.last_exit_code = None;
        inner.members.push(AgentMember {
            pid: new_primary_pid,
            generation,
            role: AgentProcessRole::Primary,
        });
        Some(AgentDomainBinding {
            domain: Arc::clone(self),
            generation,
            role: AgentProcessRole::Primary,
        })
    }

    pub fn mark_recovery_active(&self, generation: u64) -> bool {
        let mut inner = self.inner.exclusive_access();
        if inner.generation != generation || inner.state != AgentDomainState::Recovering {
            return false;
        }
        inner.state = AgentDomainState::Active;
        true
    }

    fn can_release(&self) -> bool {
        let inner = self.inner.exclusive_access();
        inner.members.is_empty()
            && matches!(
                inner.state,
                AgentDomainState::Recoverable
                    | AgentDomainState::Completed
                    | AgentDomainState::Failed
            )
    }
}

impl AgentDomainBinding {
    pub fn worker_binding(&self) -> Self {
        Self {
            domain: Arc::clone(&self.domain),
            generation: self.generation,
            role: AgentProcessRole::Worker,
        }
    }

    pub fn attach_process(&self, pid: usize) -> bool {
        self.domain.attach_member(pid, self.generation, self.role)
    }

    pub fn detach_process(&self, pid: usize, exit_code: i32) {
        if self.domain.detach_member(pid, self.generation, self.role, exit_code) {
            // detach_member has released the domain borrow before taking the registry lock.
            let id = self.domain.id();
            AGENT_DOMAIN_MANAGER.exclusive_access().domains.remove(&id);
            crate::capability::domain_removed(id);
        }
    }
}

struct AgentDomainManager {
    next_id: u64,
    domains: BTreeMap<u64, Arc<AgentDomain>>,
}

impl AgentDomainManager {
    fn new() -> Self {
        Self {
            next_id: 1,
            domains: BTreeMap::new(),
        }
    }
}

lazy_static! {
    static ref AGENT_DOMAIN_MANAGER: UPIntrFreeCell<AgentDomainManager> =
        unsafe { UPIntrFreeCell::new(AgentDomainManager::new()) };
}

pub fn create_agent_domain(
    owner: &Arc<ProcessControlBlock>,
    primary_pid: usize,
) -> Option<AgentDomainBinding> {
    let mut manager = AGENT_DOMAIN_MANAGER.exclusive_access();
    if manager.domains.len() >= MAX_AGENT_DOMAINS {
        return None;
    }
    let id = manager.next_id;
    manager.next_id = manager.next_id.checked_add(1)?;
    let domain = Arc::new(AgentDomain::new(id, owner, primary_pid));
    manager.domains.insert(id, Arc::clone(&domain));
    Some(AgentDomainBinding {
        domain,
        generation: 1,
        role: AgentProcessRole::Primary,
    })
}

/// Reap empty domains and orphan live domains when their creator exits.
pub fn agent_domain_owner_exited(owner: &Arc<ProcessControlBlock>) {
    AGENT_DOMAIN_MANAGER
        .exclusive_access()
        .domains
        .retain(|id, domain| {
            if domain.orphan_if_owned_by(owner) {
                crate::capability::domain_removed(*id);
                false
            } else {
                true
            }
        });
}

const ENOENT: isize = -2;
const EACCES: isize = -13;
const EBUSY: isize = -16;

fn owned_domain<'a>(
    manager: &'a AgentDomainManager,
    domain_id: u64,
    owner: &Arc<ProcessControlBlock>,
) -> Result<&'a AgentDomain, isize> {
    let domain = manager.domains.get(&domain_id).ok_or(ENOENT)?;
    if !domain.is_owned_by(owner) {
        return Err(EACCES);
    }
    Ok(domain)
}

pub fn query_owned_agent_domain(
    domain_id: u64,
    owner: &Arc<ProcessControlBlock>,
) -> Result<AgentDomainSnapshot, isize> {
    let manager = AGENT_DOMAIN_MANAGER.exclusive_access();
    Ok(owned_domain(&manager, domain_id, owner)?.snapshot())
}

/// Release a terminal domain. Active domains cannot be removed.
pub fn release_agent_domain(domain_id: u64, owner: &Arc<ProcessControlBlock>) -> Result<(), isize> {
    let mut manager = AGENT_DOMAIN_MANAGER.exclusive_access();
    if !owned_domain(&manager, domain_id, owner)?.can_release() {
        return Err(EBUSY);
    }
    manager.domains.remove(&domain_id);
    crate::capability::domain_removed(domain_id);
    Ok(())
}

pub(crate) fn find_domain(id: u64) -> Option<Arc<AgentDomain>> {
    AGENT_DOMAIN_MANAGER.exclusive_access().domains.get(&id).cloned()
}

pub(crate) fn domain_count() -> usize {
    AGENT_DOMAIN_MANAGER.exclusive_access().domains.len()
}


pub(crate) fn record_worker_read(
    worker: &Arc<ProcessControlBlock>,
    file_id: u64,
    handle: u64,
    bytes_read: u64,
    context_sequence: u64,
    snapshot: Option<WorkerReadSnapshot>,
) {
    let binding = {
        let pcb = worker.inner_exclusive_access();
        if !pcb.agent.as_ref().is_some_and(|agent| agent.agent_type == crate::agent::AgentType::Worker)
        {
            return;
        }
        pcb.agent_domain.clone()
    };
    let Some(binding) = binding else { return };
    let mut domain = binding.domain.inner.exclusive_access();
    if domain.generation == binding.generation {
        domain.worker_read_receipt = Some(WorkerReadReceipt {
            generation: binding.generation,
            pid: worker.getpid() as u64,
            instance: worker.capability_space.instance(),
            file_id,
            handle,
            bytes_read,
            context_sequence,
            snapshot,
        });
    }
}


pub(crate) fn record_monitor_query(
    monitor: &Arc<ProcessControlBlock>,
    file_id: u64,
    match_count: u64,
    context_sequence: u64,
) {
    use crate::agent::AgentType;
    use crate::agent_runtime_abi::{FILE_CHANGED, HEARTBEAT};

    let (binding, wake, dispatches_at_query, context_version, node) = {
        let mut pcb = monitor.inner_exclusive_access();
        if !pcb.agent.as_ref().is_some_and(|agent| agent.agent_type == AgentType::Monitor) {
            return;
        }
        let Some(binding) = pcb.agent_domain.clone() else { return };
        let agent = pcb.agent.as_ref().unwrap();
        let context_version = agent.context.version;
        let Ok(node) = agent.context.read_node(&pcb.memory_set, context_sequence) else { return };
        if node.reserved != crate::agent_runtime_abi::TOOL_CONTEXT_MARKER {
            return;
        }
        let Some(runtime) = pcb.agent_loop.as_mut() else { return };
        let Some(wake) = runtime.blocked_wake.take() else { return };
        (binding, wake, runtime.dispatches, context_version, node)
    };
    let mut domain = binding.domain.inner.exclusive_access();
    if domain.generation != binding.generation {
        return;
    }
    let primary_pid = domain.primary_pid as u64;
    let slot = match wake.event.kind {
        HEARTBEAT => &mut domain.heartbeat_trace,
        FILE_CHANGED => &mut domain.file_change_trace,
        _ => return,
    };
    *slot = Some(MonitorTrace {
        generation: binding.generation,
        domain_id: binding.domain.id(),
        pid: monitor.getpid() as u64,
        instance: monitor.capability_space.instance(),
        primary_pid,
        role: binding.role,
        context_version,
        context_timestamp_ms: node.timestamp,
        context_tool_id: u64::from(crate::agent_runtime_abi::le_u32(&node.request, 8).unwrap()),
        context_errno: i64::from(crate::agent_runtime_abi::le_u32(&node.result, 0).unwrap() as i32),
        wake,
        dispatches_at_query,
        file_id,
        match_count,
        context_sequence,
    });
}
