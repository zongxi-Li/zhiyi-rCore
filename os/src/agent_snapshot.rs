//! Immutable path snapshots. Only the creator can turn one into a fork.
//! A recipient receives a revocable read-only window, never a trusted path.
use crate::{
    agent::AgentContextMeta,
    capability::{self, CapabilityRights as Rights, ResourceType},
    collab::*,
    mm::{self, FrameTracker},
    sync::UPIntrFreeCell,
    task,
};
use alloc::{sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};
pub const BASE: usize = crate::config::USER_VA_END - 0x200000;
pub struct Snapshot {
    id: u64,
    domain: u64,
    owner: u64,
    pub meta: AgentContextMeta,
    pub frames: Vec<Arc<FrameTracker>>,
}
pub struct View {
    cap: u64,
    pub source: Arc<Snapshot>,
}
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
impl Drop for View {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Relaxed);
    }
}
static OBJECTS: UPIntrFreeCell<Vec<Arc<Snapshot>>> = unsafe { UPIntrFreeCell::new(Vec::new()) };
static NEXT: UPIntrFreeCell<u64> = unsafe { UPIntrFreeCell::new(1) };
const LIMIT: usize = 64;

#[cfg(feature = "oscode")]
pub(crate) fn count(domain: u64) -> u64 {
    OBJECTS.exclusive_access().iter().filter(|s| s.domain == domain).count() as u64
}

pub(crate) fn object_count() -> usize {
    OBJECTS.exclusive_access().len()
}

pub fn cleanup(owner: Option<u64>, domain: Option<u64>) {
    OBJECTS.exclusive_access().retain(|s| {
        if Some(s.owner) == owner || Some(s.domain) == domain {
            capability::remove_resource(ResourceType::Snapshot, s.id);
            false
        } else {
            true
        }
    });
}

// Single hart: check on both boundaries, including a resume after another
// Agent revoked the grant. No user instructions execute before the refresh.
pub fn refresh() {
    if ACTIVE.load(Relaxed) == 0 {
        return;
    }
    let p = task::current_process();
    let view = p
        .inner_exclusive_access()
        .memory_set
        .view
        .as_ref()
        .map(|v| (v.cap, v.source.id));
    if let Some((handle, id)) = view {
        if capability::resource_scope(&p, handle, ResourceType::Snapshot, Rights::SNAP_READ)
            != Ok(id)
        {
            p.inner_exclusive_access().memory_set.detach_view();
        }
    }
}

pub fn call(op: usize, [version, ptr, size]: [usize; 3]) -> Result<isize, isize> {
    if !cfg!(feature = "path-cow") {
        return Err(-38);
    }
    if version != VERSION || size != 48 {
        return Err(-22);
    }
    let p = task::current_process();
    let binding = p
        .inner_exclusive_access()
        .agent_domain
        .clone()
        .ok_or(-13isize)?;
    if binding.domain.snapshot().generation != binding.generation {
        return Err(-116);
    }
    let instance = p.capability_space.instance();
    let token = task::current_user_token();
    let mut bytes = [0; 48];
    mm::try_copy_from_user(token, ptr as *const u8, &mut bytes)?;
    let [id, a, b, c, d, e]: Args =
        core::array::from_fn(|i| u64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap()));
    if d | e != 0 {
        return Err(-22);
    }
    match op {
        SNAP_CREATE if id | a | b | c == 0 => {
            let mut objects = OBJECTS.exclusive_access();
            if objects.len() >= LIMIT
                || objects.iter().filter(|s| s.owner == instance).count() >= 4
                || objects
                    .iter()
                    .filter(|s| s.domain == binding.domain.id())
                    .count()
                    >= 16
            {
                return Err(-28);
            }
            objects.try_reserve(1).map_err(|_| -12isize)?;
            let mut next = NEXT.exclusive_access();
            let id = *next;
            if id > isize::MAX as u64 {
                return Err(-75);
            }
            let inner = p.inner_exclusive_access();
            let meta = inner.agent.as_ref().ok_or(-13isize)?.context;
            let frames = inner.memory_set.snapshot_frames()?;
            objects.push(Arc::new(Snapshot {
                id,
                domain: binding.domain.id(),
                owner: instance,
                meta,
                frames,
            }));
            *next += 1;
            Ok(id as isize)
        }
        SNAP_ATTACH if b == 48 && c == 0 => {
            let resource =
                capability::resource_scope(&p, id, ResourceType::Snapshot, Rights::SNAP_READ)?;
            let source = OBJECTS
                .exclusive_access()
                .iter()
                .find(|s| s.id == resource)
                .cloned()
                .ok_or(-116isize)?;
            let m = source.meta;
            let fields = [
                BASE as u64,
                m.size as u64,
                m.head as u64,
                m.count as u64,
                m.version,
                m.next_sequence,
            ];
            mm::validate_user_write(token, a as *mut u8, 48)?;
            let mut inner = p.inner_exclusive_access();
            ACTIVE.fetch_add(1, Relaxed);
            inner.memory_set.attach_view(View { cap: id, source })?;
            for (i, v) in fields.iter().enumerate() {
                if let Err(err) =
                    mm::try_copy_to_user(token, (a as usize + i * 8) as *mut u8, &v.to_le_bytes())
                {
                    inner.memory_set.detach_view();
                    return Err(err);
                }
            }
            Ok(0)
        }
        SNAP_DETACH if id | a | b | c == 0 => {
            if p.inner_exclusive_access().memory_set.detach_view() {
                Ok(0)
            } else {
                Err(-2)
            }
        }
        SNAP_GRANT | SNAP_RELEASE | SNAP_BRANCH => {
            let mut objects = OBJECTS.exclusive_access();
            let index = objects
                .iter()
                .position(|s| s.id == id && s.owner == instance)
                .ok_or(-2isize)?;
            if op == SNAP_GRANT {
                drop(objects);
                return capability::grant_resource(
                    &p,
                    a as usize,
                    b,
                    ResourceType::Snapshot,
                    id,
                    Rights::SNAP_READ,
                    c,
                );
            }
            if a | b | c != 0 {
                return Err(-22);
            }
            if op == SNAP_RELEASE {
                objects.swap_remove(index);
                capability::remove_resource(ResourceType::Snapshot, id);
                return Ok(0);
            }
            let snapshot = objects[index].clone();
            drop(objects);
            Ok(crate::syscall::fork_from(Some(&snapshot)))
        }
        _ => Err(-22),
    }
}
