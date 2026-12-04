//! Diagnostics enabled only in the lifecycle-test kernel.
use crate::sync::UPIntrFreeCell;
use crate::task::{ProcessIdentity, current_process, current_user_token};

static NEXT_CONTEXT_FAULT: UPIntrFreeCell<Option<(ProcessIdentity, usize)>> =
    unsafe { UPIntrFreeCell::new(None) };
static FIXTURE: UPIntrFreeCell<usize> = unsafe { UPIntrFreeCell::new(0) };
static FRAME_BUDGET: UPIntrFreeCell<Option<usize>> = unsafe { UPIntrFreeCell::new(None) };

pub struct ContextAllocation;

pub fn context_allocation() -> ContextAllocation {
    let process = current_process().identity();
    let mut pending = NEXT_CONTEXT_FAULT.exclusive_access();
    if pending.as_ref().is_some_and(|(owner, _)| *owner == process) {
        *FRAME_BUDGET.exclusive_access() = pending.take().map(|(_, remaining)| remaining);
    }
    ContextAllocation
}

impl Drop for ContextAllocation {
    fn drop(&mut self) {
        *FRAME_BUDGET.exclusive_access() = None;
    }
}

pub fn frame_failure() -> bool {
    let mut budget = FRAME_BUDGET.exclusive_access();
    match budget.as_mut() {
        Some(0) => true,
        Some(remaining) => {
            *remaining -= 1;
            false
        }
        None => false,
    }
}

pub fn sys_test(operation: usize, arg: usize) -> isize {
    match operation {
        0 => {
            let (processes, tasks, ready) = crate::task::resources_in_use();
            let zombies_waiting_for_init = crate::task::INITPROC
                .inner_exclusive_access()
                .children
                .iter()
                .filter(|child| child.inner_exclusive_access().is_zombie)
                .count();
            let stats = [
                crate::mm::frames_available(),
                crate::mm::heap_bytes_in_use(),
                processes,
                tasks,
                ready,
                crate::task::live_kernel_stacks(),
                crate::timer::timer_count(),
                crate::agent_domain::domain_count(),
                zombies_waiting_for_init,
            ];
            let bytes = unsafe {
                core::slice::from_raw_parts(stats.as_ptr().cast(), core::mem::size_of_val(&stats))
            };
            crate::mm::try_copy_to_user(current_user_token(), arg as *mut u8, bytes)
                .map_or_else(|error| error, |()| 0)
        }
        1 => {
            *NEXT_CONTEXT_FAULT.exclusive_access() = Some((current_process().identity(), arg));
            0
        }
        2 => *FIXTURE.exclusive_access() as isize,
        3 => {
            *FIXTURE.exclusive_access() = arg;
            0
        }
        4 => current_process()
            .inner_exclusive_access()
            .tasks
            .iter()
            .flatten()
            .filter(|task| {
                task.inner_exclusive_access().task_status == crate::task::TaskStatus::Blocked
            })
            .count() as isize,
        _ => -22,
    }
}
