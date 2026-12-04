//! Registry for AgentDomain identities and their live process memberships.
use crate::sync::UPIntrFreeCell;
use crate::task::ProcessIdentity;
use alloc::vec::Vec;
use lazy_static::lazy_static;

pub const AGENT_DOMAIN_ABI_VERSION: u32 = 1;
const MAX_AGENT_DOMAINS: usize = 64;
const ENOENT: isize = -2;
const ENOMEM: isize = -12;
const EACCES: isize = -13;
const EBUSY: isize = -16;
const EOVERFLOW: isize = -75;
const ESTALE: isize = -116;

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Active = 0,
    Completed = 4,
    Failed = 5,
    Closing = 6,
    Created = 7,
    Released = 8,
}

/// This value does not keep a Domain or a process alive. A zombie can still
/// report its old association while the Domain remains in the registry.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct AgentDomainBinding {
    id: u64,
    process: ProcessIdentity,
    joined_generation: u64,
}

#[derive(Clone, Copy)]
struct Member {
    binding: AgentDomainBinding,
    exiting: bool,
}

struct AgentDomain {
    id: u64,
    owner: Option<ProcessIdentity>,
    generation: u64,
    state: State,
    primary: Option<ProcessIdentity>,
    members: Vec<Member>,
    primary_exit_code: Option<i32>,
    last_exit_code: Option<i32>,
}

/// Stable userspace layout. PID fields are for display only.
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
    fn snapshot(&self, joined_generation: u64) -> AgentDomainInfo {
        AgentDomainInfo {
            abi_version: AGENT_DOMAIN_ABI_VERSION,
            state: self.state as u32,
            domain_id: self.id,
            generation: self.generation,
            process_generation: joined_generation,
            owner_pid: self.owner.map_or(0, |owner| owner.pid),
            primary_pid: self.primary.map_or(0, |primary| primary.pid),
            member_count: self.members.len(),
            last_exit_code: self.last_exit_code.unwrap_or(0),
            has_exit_code: self.last_exit_code.is_some() as u32,
        }
    }

    fn check_generation(&self, expected: u64) -> Result<(), isize> {
        if expected == self.generation {
            Ok(())
        } else {
            Err(ESTALE)
        }
    }

    fn add_member(&mut self, process: ProcessIdentity) -> Result<AgentDomainBinding, isize> {
        self.members.try_reserve(1).map_err(|_| ENOMEM)?;
        let binding = AgentDomainBinding {
            id: self.id,
            process,
            joined_generation: self.generation,
        };
        self.members.push(Member {
            binding,
            exiting: false,
        });
        Ok(binding)
    }

    fn live_member(&self, binding: AgentDomainBinding) -> Result<(), isize> {
        if self
            .members
            .iter()
            .any(|member| member.binding == binding && !member.exiting)
        {
            Ok(())
        } else {
            Err(ESTALE)
        }
    }

    fn release(&mut self) -> Result<(), isize> {
        if !self.members.is_empty() || !matches!(self.state, State::Completed | State::Failed) {
            return Err(EBUSY);
        }
        self.state = State::Released;
        Ok(())
    }
}

struct Registry {
    next_id: u64,
    domains: Vec<AgentDomain>,
}

impl Registry {
    fn domain(&mut self, id: u64) -> Result<&mut AgentDomain, isize> {
        self.domains
            .iter_mut()
            .find(|domain| domain.id == id)
            .ok_or(ENOENT)
    }
}

lazy_static! {
    static ref REGISTRY: UPIntrFreeCell<Registry> = unsafe {
        UPIntrFreeCell::new(Registry {
            next_id: 1,
            domains: Vec::new(),
        })
    };
}

/// Publish only after the Primary's PCB and main task are ready.
pub fn create_agent_domain(
    owner: ProcessIdentity,
    primary: ProcessIdentity,
) -> Result<AgentDomainBinding, isize> {
    let mut registry = REGISTRY.exclusive_access();
    if registry.domains.len() == MAX_AGENT_DOMAINS {
        return Err(ENOMEM);
    }
    let id = registry.next_id;
    let next_id = id.checked_add(1).ok_or(EOVERFLOW)?;
    registry.domains.try_reserve(1).map_err(|_| ENOMEM)?;
    let mut domain = AgentDomain {
        id,
        owner: Some(owner),
        generation: 1,
        state: State::Created,
        primary: None,
        members: Vec::new(),
        primary_exit_code: None,
        last_exit_code: None,
    };
    let binding = domain.add_member(primary)?;
    domain.primary = Some(primary);
    domain.state = State::Active;
    registry.domains.push(domain);
    registry.next_id = next_id;
    Ok(binding)
}

impl AgentDomainBinding {
    pub fn query(self, process: ProcessIdentity, zombie: bool) -> Result<AgentDomainInfo, isize> {
        if process != self.process {
            return Err(ESTALE);
        }
        let mut registry = REGISTRY.exclusive_access();
        let domain = registry.domain(self.id)?;
        if !zombie && !domain.members.iter().any(|member| member.binding == self) {
            return Err(ESTALE);
        }
        Ok(domain.snapshot(self.joined_generation))
    }

    pub fn admission_generation(self) -> Result<u64, isize> {
        let mut registry = REGISTRY.exclusive_access();
        let domain = registry.domain(self.id)?;
        domain.live_member(self)?;
        if domain.state != State::Active {
            return Err(EBUSY);
        }
        Ok(domain.generation)
    }

    pub fn attach_worker(self, expected: u64, worker: ProcessIdentity) -> Result<Self, isize> {
        let mut registry = REGISTRY.exclusive_access();
        let domain = registry.domain(self.id)?;
        domain.check_generation(expected)?;
        domain.live_member(self)?;
        if domain.state != State::Active {
            return Err(EBUSY);
        }
        if domain
            .members
            .iter()
            .any(|member| member.binding.process == worker)
        {
            return Err(EBUSY);
        }
        domain.add_member(worker)
    }

    pub fn transfer(self, expected: u64, successor: ProcessIdentity) -> Result<(), isize> {
        let mut registry = REGISTRY.exclusive_access();
        let domain = registry.domain(self.id)?;
        domain.check_generation(expected)?;
        domain.live_member(self)?;
        if domain.primary != Some(self.process) {
            return Err(EACCES);
        }
        if domain.state != State::Active {
            return Err(EBUSY);
        }
        if successor == self.process
            || !domain
                .members
                .iter()
                .any(|member| member.binding.process == successor && !member.exiting)
        {
            return Err(ESTALE);
        }
        domain.generation = domain.generation.checked_add(1).ok_or(EOVERFLOW)?;
        domain.primary = Some(successor);
        domain.owner = Some(successor);
        Ok(())
    }

    /// Mark the instance before it can reenter userspace, and seal the Domain
    /// when the Primary starts exiting. Membership lasts until process teardown.
    pub fn start_exit(self, exit_code: i32) {
        let mut registry = REGISTRY.exclusive_access();
        let Ok(domain) = registry.domain(self.id) else {
            return;
        };
        let Some(member) = domain
            .members
            .iter_mut()
            .find(|member| member.binding == self)
        else {
            return;
        };
        if core::mem::replace(&mut member.exiting, true) {
            return;
        }
        if domain.primary == Some(self.process) {
            domain.state = State::Closing;
            domain.primary_exit_code = Some(exit_code);
        }
    }

    /// Find the next Worker to cancel, without allocating during exit or
    /// keeping a registry borrow while accessing a process.
    pub fn worker_to_cancel(self) -> Option<ProcessIdentity> {
        let mut registry = REGISTRY.exclusive_access();
        let domain = registry.domain(self.id).ok()?;
        if domain.primary != Some(self.process) || domain.primary_exit_code.is_none() {
            return None;
        }
        domain
            .members
            .iter()
            .find(|member| !member.exiting)
            .map(|member| member.binding.process)
    }

    pub fn finish_exit(self, exit_code: i32) {
        let mut registry = REGISTRY.exclusive_access();
        let Ok(domain) = registry.domain(self.id) else {
            return;
        };
        let Some(index) = domain
            .members
            .iter()
            .position(|member| member.binding == self)
        else {
            return;
        };
        domain.members.swap_remove(index);
        domain.last_exit_code = Some(exit_code);
        if domain.primary == Some(self.process) {
            domain.primary = None;
        }
        if domain.members.is_empty() {
            let primary_exit = domain
                .primary_exit_code
                .expect("Primary must exit before its Domain");
            domain.last_exit_code = Some(primary_exit);
            domain.state = if primary_exit == 0 {
                State::Completed
            } else {
                State::Failed
            };
            if domain.owner.is_none() {
                domain.release().expect("terminal Domain");
                registry
                    .domains
                    .retain(|domain| domain.state != State::Released);
            }
        }
    }
}

pub fn agent_domain_owner_exited(owner: ProcessIdentity) {
    let mut registry = REGISTRY.exclusive_access();
    registry.domains.retain_mut(|domain| {
        if domain.owner != Some(owner) {
            return true;
        }
        domain.owner = None;
        domain.release().is_err()
    });
}

pub fn query_owned_agent_domain(id: u64, owner: ProcessIdentity) -> Result<AgentDomainInfo, isize> {
    let mut registry = REGISTRY.exclusive_access();
    let domain = registry.domain(id)?;
    if domain.owner != Some(owner) {
        return Err(EACCES);
    }
    Ok(domain.snapshot(0))
}

pub fn close_agent_domain(id: u64, expected: u64, caller: ProcessIdentity) -> Result<(), isize> {
    let mut registry = REGISTRY.exclusive_access();
    let domain = registry.domain(id)?;
    domain.check_generation(expected)?;
    if domain.owner != Some(caller) && domain.primary != Some(caller) {
        return Err(EACCES);
    }
    if domain.state != State::Active {
        return Err(EBUSY);
    }
    domain.state = State::Closing;
    Ok(())
}

pub fn release_agent_domain(id: u64, expected: u64, owner: ProcessIdentity) -> Result<(), isize> {
    let mut registry = REGISTRY.exclusive_access();
    let domain = registry.domain(id)?;
    domain.check_generation(expected)?;
    if domain.owner != Some(owner) {
        return Err(EACCES);
    }
    domain.release()?;
    registry
        .domains
        .retain(|domain| domain.state != State::Released);
    Ok(())
}

#[cfg(feature = "agent-domain-test")]
pub fn domain_count() -> usize {
    REGISTRY.exclusive_access().domains.len()
}
