//! Kernel capability spaces and bounded delegation records.
use crate::agent_domain::{AgentDomain, AgentDomainSnapshot, find_domain};
use crate::sync::UPIntrFreeCell;
use crate::task::{ProcessControlBlock, pid2process};
use crate::timer::get_time_ms;
use alloc::{sync::Arc, vec::Vec};
use lazy_static::lazy_static;

const ENOENT: isize = -2;
const ENOMEM: isize = -12;
const EACCES: isize = -13;
const EINVAL: isize = -22;
const ENOSPC: isize = -28;
const EOVERFLOW: isize = -75;
const ETIMEDOUT: isize = -110;
const EALREADY: isize = -114;
const ESTALE: isize = -116;
const ECANCELED: isize = -125;
const MAX_CAPABILITIES: usize = 1024;
const MAX_DEPTH: u32 = 4;
const MAX_LEASE_MS: u64 = 60_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CapabilitySpace(u64);
impl CapabilitySpace {
    pub fn new() -> Self {
        static NEXT: UPIntrFreeCell<u64> = unsafe { UPIntrFreeCell::new(1) };
        let mut next = NEXT.exclusive_access();
        let id = *next;
        assert!(
            id <= isize::MAX as u64,
            "process instance counter exhausted"
        );
        *next += 1;
        Self(id)
    }

    pub fn instance(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CapabilityHandle(pub u64);

bitflags::bitflags! {
    pub struct CapabilityRights: u64 {
        const QUERY_DOMAIN = 1;
        const DELEGATE = 2;
        const ROTATE_DOMAIN = 4;
        const FILE_READ = crate::agent_runtime_abi::FILE_READ;
        const FILE_WRITE = crate::agent_runtime_abi::FILE_WRITE;
        const FILE_QUERY = crate::agent_runtime_abi::FILE_QUERY;
        const FILE_ATTR = crate::agent_runtime_abi::FILE_ATTR;
        const IPC_SEND = 1 << 12;
        const SNAP_READ = 1 << 13;
    }
}

#[derive(Clone, Copy)]
struct CapabilityLease {
    expiry: u64,
}

impl CapabilityLease {
    fn new(now: u64, ttl: u64) -> Result<Self, isize> {
        if !(1..=MAX_LEASE_MS).contains(&ttl) {
            return Err(EINVAL);
        }
        Ok(Self {
            expiry: now.checked_add(ttl).ok_or(EOVERFLOW)?,
        })
    }
}

#[repr(u64)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ResourceType {
    AgentDomain = 1,
    File = 2,
    Endpoint = 3,
    Snapshot = 4,
}

#[derive(Clone, Copy)]
struct Capability {
    capability_id: CapabilityHandle,
    holder: CapabilitySpace,
    domain_id: u64,
    generation: u64,
    rights: CapabilityRights,
    resource_type: ResourceType,
    resource_id: u64,
    lease: CapabilityLease,
    revoked: bool,
    delegation_depth: u32,
    parent: Option<CapabilityHandle>,
    issuer: CapabilitySpace,
    holder_epoch: u64,
}

#[repr(C)]
pub struct CapabilityInfo {
    pub version: u64,
    pub capability_id: u64,
    pub domain_id: u64,
    pub generation: u64,
    pub rights: u64,
    pub resource_type: u64,
    pub resource_id: u64,
    pub lease_expiry_ms: u64,
    pub delegation_depth: u32,
    pub revoked: u32,
}

const _: () = {
    assert!(core::mem::size_of::<CapabilityInfo>() == 72);
    assert!(core::mem::align_of::<CapabilityInfo>() == 8);
};

struct CapabilityManager {
    next_id: u64,
    entries: Vec<Capability>,
}

impl CapabilityManager {
    fn lookup(&self, handle: CapabilityHandle) -> Option<&Capability> {
        let index = self
            .entries
            .binary_search_by_key(&handle.0, |cap| cap.capability_id.0)
            .ok()?;
        Some(&self.entries[index])
    }

    fn owned(&self, space: CapabilitySpace, handle: CapabilityHandle) -> Result<Capability, isize> {
        self.lookup(handle)
            .filter(|cap| cap.holder == space)
            .copied()
            .ok_or(ENOENT)
    }

    fn effective(&self, cap: Capability, now: u64) -> Result<(CapabilityRights, u64), isize> {
        let mut rights = cap.rights;
        let mut expiry = cap.lease.expiry;
        let mut current = cap;
        loop {
            if current.revoked {
                return Err(ECANCELED);
            }
            if current.lease.expiry <= now {
                return Err(ETIMEDOUT);
            }
            rights &= current.rights;
            expiry = expiry.min(current.lease.expiry);
            let Some(parent) = current.parent else {
                return Ok((rights, expiry));
            };
            current = *self.lookup(parent).ok_or(ECANCELED)?;
            if !current.rights.contains(CapabilityRights::DELEGATE) {
                return Err(EACCES);
            }
        }
    }

    fn check(
        &self,
        caller: &Arc<ProcessControlBlock>,
        cap: Capability,
        now: u64,
    ) -> Result<(Arc<AgentDomain>, CapabilityRights, u64), isize> {
        if cap.resource_type != ResourceType::AgentDomain {
            return Err(EACCES);
        }
        let domain = find_domain(cap.domain_id).ok_or(ENOENT)?;
        if domain.snapshot().generation != cap.generation {
            return Err(ESTALE);
        }
        let eligible = if cap.parent.is_none() {
            domain.is_owned_by(caller)
        } else {
            domain.has_live_member(caller)
        };
        if !eligible {
            return Err(EACCES);
        }
        let (rights, expiry) = self.effective(cap, now)?;
        Ok((domain, rights, expiry))
    }

    fn remove_branches(&mut self, mut remove: impl FnMut(&Capability) -> bool) {
        // Parent handles precede descendants. Remove descendants in the same
        // pass even if their holders did not exit.
        let mut index = 0;
        while index < self.entries.len() {
            let cap = &self.entries[index];
            if remove(cap)
                || cap
                    .parent
                    .is_some_and(|parent| self.lookup(parent).is_none())
            {
                self.entries.remove(index);
            } else {
                index += 1;
            }
        }
    }

    fn insert(&mut self, mut cap: Capability, now: u64) -> Result<isize, isize> {
        if self.entries.len() == MAX_CAPABILITIES {
            self.remove_branches(|cap| {
                cap.revoked
                    || cap.lease.expiry <= now
                    || find_domain(cap.domain_id)
                        .is_none_or(|domain| domain.snapshot().generation != cap.generation)
            });
        }
        if self.entries.len() == MAX_CAPABILITIES {
            return Err(ENOSPC);
        }
        if self.next_id > isize::MAX as u64 {
            return Err(EOVERFLOW);
        }
        self.entries.try_reserve(1).map_err(|_| ENOMEM)?;
        cap.capability_id = CapabilityHandle(self.next_id);
        self.next_id += 1;
        self.entries.push(cap);
        #[cfg(feature = "oscode")]
        crate::task::lab::ISSUED.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        Ok(cap.capability_id.0 as isize)
    }

    fn replace(&mut self, cap: Capability) {
        let index = self
            .entries
            .binary_search_by_key(&cap.capability_id.0, |item| item.capability_id.0)
            .expect("existing capability");
        self.entries[index] = cap;
    }
}

lazy_static! {
    static ref MANAGER: UPIntrFreeCell<CapabilityManager> = unsafe {
        UPIntrFreeCell::new(CapabilityManager {
            next_id: 1,
            entries: Vec::new(),
        })
    };
}

pub fn create(
    caller: &Arc<ProcessControlBlock>,
    domain_id: u64,
    generation: u64,
    rights: CapabilityRights,
    ttl: u64,
) -> Result<isize, isize> {
    let domain = find_domain(domain_id).ok_or(ENOENT)?;
    if !domain.is_owned_by(caller) {
        return Err(EACCES);
    }
    if domain.snapshot().generation != generation {
        return Err(ESTALE);
    }
    let allowed = CapabilityRights::QUERY_DOMAIN | CapabilityRights::DELEGATE | CapabilityRights::ROTATE_DOMAIN;
    if rights.is_empty() || !allowed.contains(rights) {
        return Err(EINVAL);
    }
    let now = get_time_ms() as u64;
    MANAGER.exclusive_access().insert(
        Capability {
            capability_id: CapabilityHandle(0),
            holder: caller.capability_space,
            domain_id,
            generation,
            rights,
            resource_type: ResourceType::AgentDomain,
            resource_id: domain_id,
            lease: CapabilityLease::new(now, ttl)?,
            revoked: false,
            delegation_depth: 0,
            parent: None,
            issuer: caller.capability_space,
            holder_epoch: 0,
        },
        now,
    )
}

pub fn subject(
    caller: &Arc<ProcessControlBlock>,
    domain_id: u64,
    pid: usize,
) -> Result<isize, isize> {
    let domain = find_domain(domain_id).ok_or(ENOENT)?;
    if !domain.is_owned_by(caller) && !domain.has_live_member(caller) {
        return Err(EACCES);
    }
    let recipient = pid2process(pid).ok_or(ENOENT)?;
    if !domain.has_live_member(&recipient) {
        return Err(EACCES);
    }
    Ok(recipient.capability_space.instance() as isize)
}

pub fn delegate(
    caller: &Arc<ProcessControlBlock>,
    handle: CapabilityHandle,
    rights: CapabilityRights,
    ttl: u64,
    pid: usize,
    instance: u64,
) -> Result<isize, isize> {
    let now = get_time_ms() as u64;
    let mut manager = MANAGER.exclusive_access();
    let parent = manager.owned(caller.capability_space, handle)?;
    let (domain, available, expiry) = manager.check(caller, parent, now)?;
    if rights.is_empty() {
        return Err(EINVAL);
    }
    if !available.contains(rights | CapabilityRights::DELEGATE) {
        return Err(EACCES);
    }
    if parent.delegation_depth == MAX_DEPTH {
        return Err(EOVERFLOW);
    }
    let lease = CapabilityLease::new(now, ttl)?;
    if lease.expiry > expiry {
        return Err(EACCES);
    }
    let recipient = pid2process(pid).ok_or(ENOENT)?;
    if !domain.has_live_member(&recipient) {
        return Err(EACCES);
    }
    if recipient.capability_space.instance() != instance {
        return Err(ESTALE);
    }
    manager.insert(
        Capability {
            holder: recipient.capability_space,
            rights,
            lease,
            delegation_depth: parent.delegation_depth + 1,
            parent: Some(handle),
            ..parent
        },
        now,
    )
}

pub fn restrict(
    caller: &Arc<ProcessControlBlock>,
    handle: CapabilityHandle,
    rights: CapabilityRights,
    ttl: u64,
) -> Result<isize, isize> {
    let now = get_time_ms() as u64;
    let mut manager = MANAGER.exclusive_access();
    let mut cap = manager.owned(caller.capability_space, handle)?;
    let (_, available, expiry) = manager.check(caller, cap, now)?;
    if !available.contains(rights) {
        return Err(EACCES);
    }
    let lease = if ttl == 0 {
        CapabilityLease { expiry }
    } else {
        CapabilityLease::new(now, ttl)?
    };
    if lease.expiry > expiry {
        return Err(EACCES);
    }
    cap.rights = rights;
    cap.lease = lease;
    manager.replace(cap);
    Ok(0)
}

pub fn revoke(caller: &Arc<ProcessControlBlock>, handle: CapabilityHandle) -> Result<isize, isize> {
    let mut manager = MANAGER.exclusive_access();
    let mut cap = manager.lookup(handle).copied().ok_or(ENOENT)?;
    if cap.holder != caller.capability_space
        && (cap.resource_type == ResourceType::AgentDomain || cap.issuer != caller.capability_space)
    {
        return Err(ENOENT);
    }
    if cap.revoked {
        return Err(EALREADY);
    }
    if cap.resource_type == ResourceType::AgentDomain {
        manager.check(caller, cap, get_time_ms() as u64)?;
    }
    cap.revoked = true;
    #[cfg(feature = "oscode")]
    crate::task::lab::REVOKED.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    manager.replace(cap);
    Ok(0)
}

pub fn info(
    caller: &Arc<ProcessControlBlock>,
    handle: CapabilityHandle,
) -> Result<CapabilityInfo, isize> {
    let manager = MANAGER.exclusive_access();
    let cap = manager.owned(caller.capability_space, handle)?;
    let now = get_time_ms() as u64;
    let (rights, expiry) = if cap.resource_type == ResourceType::AgentDomain {
        let (_, rights, expiry) = manager.check(caller, cap, now)?;
        (rights, expiry)
    } else {
        validate_resource(caller, cap)?;
        manager.effective(cap, now)?
    };
    Ok(CapabilityInfo {
        version: 1,
        capability_id: cap.capability_id.0,
        domain_id: cap.domain_id,
        generation: cap.generation,
        rights: rights.bits(),
        resource_type: cap.resource_type as u64,
        resource_id: cap.resource_id,
        lease_expiry_ms: expiry,
        delegation_depth: cap.delegation_depth,
        revoked: u32::from(cap.revoked),
    })
}

fn domain_with_right(
    caller: &Arc<ProcessControlBlock>,
    handle: CapabilityHandle,
    domain_id: u64,
    generation: u64,
    right: CapabilityRights,
) -> Result<Arc<AgentDomain>, isize> {
    let manager = MANAGER.exclusive_access();
    let cap = manager.owned(caller.capability_space, handle)?;
    if cap.domain_id != domain_id {
        return Err(EACCES);
    }
    if cap.generation != generation {
        return Err(ESTALE);
    }
    let (domain, effective, _) = manager.check(caller, cap, get_time_ms() as u64)?;
    if !effective.contains(right) {
        return Err(EACCES);
    }
    Ok(domain)
}

pub fn query_domain(
    caller: &Arc<ProcessControlBlock>,
    handle: CapabilityHandle,
    domain_id: u64,
    generation: u64,
) -> Result<AgentDomainSnapshot, isize> {
    Ok(domain_with_right(
        caller,
        handle,
        domain_id,
        generation,
        CapabilityRights::QUERY_DOMAIN,
    )?
    .snapshot())
}

pub fn rotate(
    caller: &Arc<ProcessControlBlock>,
    handle: CapabilityHandle,
    domain_id: u64,
    generation: u64,
) -> Result<isize, isize> {
    let domain = if handle.0 == 0 {
        let domain = find_domain(domain_id).ok_or(ENOENT)?;
        if !domain.is_owned_by(caller) {
            return Err(EACCES);
        }
        domain
    } else {
        domain_with_right(
            caller,
            handle,
            domain_id,
            generation,
            CapabilityRights::ROTATE_DOMAIN,
        )?
    };
    domain.rotate(generation).map(|epoch| epoch as isize)
}

pub fn next(caller: &Arc<ProcessControlBlock>, after: CapabilityHandle) -> Result<isize, isize> {
    let manager = MANAGER.exclusive_access();
    let now = get_time_ms() as u64;
    manager
        .entries
        .iter()
        .find(|cap| {
            cap.holder == caller.capability_space
                && cap.capability_id.0 > after.0
                && if cap.resource_type == ResourceType::AgentDomain {
                    manager.check(caller, **cap, now).is_ok()
                } else {
                    validate_resource(caller, **cap).is_ok() && manager.effective(**cap, now).is_ok()
                }
        })
        .map(|cap| cap.capability_id.0 as isize)
        .ok_or(ENOENT)
}

pub(crate) fn entry_count() -> usize {
    MANAGER.exclusive_access().entries.len()
}

pub(crate) fn lab_count(space: CapabilitySpace) -> u64 {
    let manager = MANAGER.exclusive_access();
    let now = get_time_ms() as u64;
    manager.entries.iter().filter(|c| c.holder == space && manager.effective(**c, now).is_ok()).count() as u64
}

pub fn reset_snapshot_grants(space: CapabilitySpace) {
    MANAGER
        .exclusive_access()
        .remove_branches(|cap| cap.resource_type == ResourceType::Snapshot && cap.holder == space);
}

pub fn process_exited(space: CapabilitySpace) {
    MANAGER
        .exclusive_access()
        .remove_branches(|cap| cap.holder == space || cap.issuer == space);
}

pub fn domain_removed(domain_id: u64) {
    MANAGER
        .exclusive_access()
        .remove_branches(|cap| cap.domain_id == domain_id);
}

fn validate_resource(caller: &Arc<ProcessControlBlock>, cap: Capability) -> Result<(), isize> {
    let domain = find_domain(cap.domain_id).ok_or(ENOENT)?;
    let recipient = caller.inner_exclusive_access().agent_domain.clone().ok_or(EACCES)?;
    if domain.snapshot().generation != cap.generation
        || recipient.generation != cap.holder_epoch
        || recipient.domain.snapshot().generation != recipient.generation
    {
        return Err(ESTALE);
    }
    Ok(())
}

/// The native subsystem must verify grant authority before calling this function.
pub fn grant_resource(
    issuer: &Arc<ProcessControlBlock>, pid: usize, instance: u64,
    kind: ResourceType, resource_id: u64, rights: CapabilityRights, ttl: u64,
) -> Result<isize, isize> {
    let allowed = match kind {
        ResourceType::File => CapabilityRights::FILE_READ | CapabilityRights::FILE_WRITE
            | CapabilityRights::FILE_QUERY | CapabilityRights::FILE_ATTR,
        ResourceType::Endpoint => CapabilityRights::IPC_SEND,
        ResourceType::Snapshot => CapabilityRights::SNAP_READ,
        ResourceType::AgentDomain => return Err(EINVAL),
    };
    if rights.is_empty() || !allowed.contains(rights) {
        return Err(EINVAL);
    }
    let binding = issuer.inner_exclusive_access().agent_domain.clone().ok_or(EACCES)?;
    if binding.domain.snapshot().generation != binding.generation {
        return Err(ESTALE);
    }
    let holder = pid2process(pid).ok_or(ENOENT)?;
    if holder.capability_space.instance() != instance {
        return Err(ESTALE);
    }
    let target = holder.inner_exclusive_access().agent_domain.clone().ok_or(EACCES)?;
    if target.domain.snapshot().generation != target.generation {
        return Err(ESTALE);
    }
    let now = get_time_ms() as u64;
    MANAGER.exclusive_access().insert(Capability {
        capability_id: CapabilityHandle(0),
        holder: holder.capability_space,
        issuer: issuer.capability_space,
        domain_id: binding.domain.id(),
        generation: binding.generation,
        holder_epoch: target.generation,
        rights,
        resource_type: kind,
        resource_id,
        lease: CapabilityLease::new(now, ttl)?,
        revoked: false,
        delegation_depth: 0,
        parent: None,
    }, now)
}

pub fn resource_scope(
    caller: &Arc<ProcessControlBlock>, handle: u64, kind: ResourceType, right: CapabilityRights,
) -> Result<u64, isize> {
    let manager = MANAGER.exclusive_access();
    let cap = manager.owned(caller.capability_space, CapabilityHandle(handle))?;
    if cap.resource_type != kind {
        return Err(EACCES);
    }
    validate_resource(caller, cap)?;
    if !manager.effective(cap, get_time_ms() as u64)?.0.contains(right) {
        return Err(EACCES);
    }
    Ok(cap.resource_id)
}

pub fn remove_resource(kind: ResourceType, id: u64) {
    MANAGER.exclusive_access().remove_branches(|cap| cap.resource_type == kind && cap.resource_id == id);
}
