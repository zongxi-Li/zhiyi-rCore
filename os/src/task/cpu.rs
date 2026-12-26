//! Single-hart, work-conserving group scheduling. Nested Agent domains
//! share their creator's budget; fork alone never increases CPU entitlement.
use super::{ProcessControlBlock, TaskControlBlock};
use crate::{agent_domain, mm, sync::UPIntrFreeCell};
use alloc::sync::{Arc, Weak};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
use lazy_static::lazy_static;

pub(crate) struct Group {
    pub service: AtomicU64,
    weight: AtomicU64,
    ticks: AtomicU64,
    dispatches: AtomicU64,
    pub priority_last: core::sync::atomic::AtomicBool,
    pub handoffs: AtomicU64,
    hint: UPIntrFreeCell<Option<Handoff>>,
}
impl Group {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            service: AtomicU64::new(0),
            weight: AtomicU64::new(1),
            ticks: AtomicU64::new(0),
            dispatches: AtomicU64::new(0),
            priority_last: core::sync::atomic::AtomicBool::new(false),
            handoffs: AtomicU64::new(0),
            hint: unsafe { UPIntrFreeCell::new(None) },
        })
    }
    pub fn charge(&self, elapsed: usize) {
        self.ticks.fetch_add(elapsed as u64, Relaxed);
        self.dispatches.fetch_add(1, Relaxed);
        let delta = (elapsed.max(1) as u64).saturating_mul(16) / self.weight.load(Relaxed);
        self.service.fetch_add(delta, Relaxed);
    }
}
lazy_static! {
    static ref NORMAL: Arc<Group> = Group::new();
}
pub fn group(p: &ProcessControlBlock) -> Arc<Group> {
    p.inner_exclusive_access()
        .agent_domain
        .as_ref()
        .map_or_else(|| NORMAL.clone(), |b| b.domain.cpu.clone())
}
pub fn new_domain(owner: &ProcessControlBlock) -> Arc<Group> {
    owner
        .inner_exclusive_access()
        .agent_domain
        .as_ref()
        .map_or_else(Group::new, |b| b.domain.cpu.clone())
}

// A handoff is valid for the remainder of the current hardware quantum only.
// It cannot extend the timer, change group service or bypass the normal FIFO turn.
struct Handoff {
    from: u64,
    target: Weak<TaskControlBlock>,
    deadline: usize,
}
impl Group {
    // Other groups' turns must not consume this group's offer. Only the next
    // eligible priority turn can use it, and only while the edge still exists.
    pub fn offer(&self, from: u64, target: Weak<TaskControlBlock>) {
        if cfg!(feature = "slice-handoff") {
            *self.hint.exclusive_access() = Some(Handoff {
                from,
                target,
                deadline: crate::timer::next_tick(),
            });
        }
    }

    pub fn cancel_offer(&self, from: u64) {
        if cfg!(feature = "slice-handoff") {
            let mut hint = self.hint.exclusive_access();
            if hint.as_ref().is_some_and(|h| h.from == from) {
                *hint = None;
            }
        }
    }

    pub fn take_hint(&self) -> Option<Weak<TaskControlBlock>> {
        if !cfg!(feature = "slice-handoff") {
            return None;
        }
        let hint = self.hint.exclusive_access().take()?;
        (crate::timer::get_time() < hint.deadline).then_some(hint.target)
    }
}

// Owner API: domain 0 is the caller's own CPU group, read-only.
// Nonzero weight changes only a top-level domain with a matching generation.
pub fn control([version, ptr, len]: [usize; 3]) -> Result<isize, isize> {
    if version != crate::collab::VERSION || len != 48 {
        return Err(-22);
    }
    let owner = super::current_process();
    let token = super::current_user_token();
    let mut input = [0u8; 48];
    mm::try_copy_from_user(token, ptr as *const u8, &mut input)?;
    let [id, generation, weight, out, size, reserved]: [u64; 6] =
        core::array::from_fn(|i| u64::from_le_bytes(input[8 * i..8 * i + 8].try_into().unwrap()));
    if reserved != 0 || size != 48 || weight > 16 {
        return Err(-22);
    }
    let account = if id == 0 {
        if weight != 0 || generation != 0 {
            return Err(-13);
        }
        group(&owner)
    } else {
        if owner.inner_exclusive_access().agent.is_some() {
            return Err(-13);
        }
        let domain = agent_domain::find_domain(id).ok_or(-2isize)?;
        if !domain.is_owned_by(&owner) {
            return Err(-13);
        }
        if domain.snapshot().generation != generation {
            return Err(-116);
        }
        domain.cpu.clone()
    };
    mm::validate_user_write(token, out as *mut u8, 48)?;
    if weight != 0 {
        if !cfg!(feature = "domain-fair") {
            return Err(-38);
        }
        account.weight.store(weight, Relaxed);
    }
    let values = [
        account.ticks.load(Relaxed),
        account.dispatches.load(Relaxed),
        account.weight.load(Relaxed),
        account.handoffs.load(Relaxed),
        crate::device_tree::clock_freq() as u64,
        cfg!(feature = "domain-fair") as u64,
    ];
    for (i, v) in values.iter().enumerate() {
        mm::try_copy_to_user(token, (out as usize + i * 8) as *mut u8, &v.to_le_bytes())?;
    }
    Ok(0)
}
