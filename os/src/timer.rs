use core::cmp::Ordering;

use crate::device_tree::clock_freq;
use crate::sbi::set_timer;
use crate::sync::UPIntrFreeCell;
use crate::task::{ProcessControlBlock, TaskControlBlock, wakeup_task};
use alloc::collections::BinaryHeap;
use alloc::sync::Arc;
use lazy_static::*;
use riscv::register::time;

const TICKS_PER_SEC: usize = 100;
const MSEC_PER_SEC: usize = 1000;

pub fn get_time() -> usize {
    time::read()
}

pub fn get_time_ms() -> usize {
    time::read() / (clock_freq() / MSEC_PER_SEC)
}

static NEXT_TICK: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
pub fn next_tick() -> usize {
    NEXT_TICK.load(core::sync::atomic::Ordering::Relaxed)
}
pub fn set_next_trigger() {
    let deadline = get_time() + clock_freq() / TICKS_PER_SEC;
    NEXT_TICK.store(deadline, core::sync::atomic::Ordering::Relaxed);
    set_timer(deadline);
}

pub struct TimerCondVar {
    pub expire_ms: usize,
    pub task: Arc<TaskControlBlock>,
}

impl PartialEq for TimerCondVar {
    fn eq(&self, other: &Self) -> bool {
        self.expire_ms == other.expire_ms
    }
}
impl Eq for TimerCondVar {}
impl PartialOrd for TimerCondVar {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for TimerCondVar {
    fn cmp(&self, other: &Self) -> Ordering {
        other.expire_ms.cmp(&self.expire_ms)
    }
}

lazy_static! {
    static ref TIMERS: UPIntrFreeCell<BinaryHeap<TimerCondVar>> =
        unsafe { UPIntrFreeCell::new(BinaryHeap::<TimerCondVar>::new()) };
}

pub fn sleep_for(ms: usize) -> Result<(), isize> {
    let expire_ms = get_time_ms().checked_add(ms).ok_or(-22isize)?;
    let task = crate::task::current_task().ok_or(-22isize)?;
    let mut timers = TIMERS.exclusive_access();
    timers.try_reserve(1).map_err(|_| -12isize)?;
    timers.push(TimerCondVar { expire_ms, task });
    let cx = crate::task::block_for(
        #[cfg(feature = "acg-adaptive")]
        crate::agent_wait::adaptive::State::Timer,
    );
    drop(timers);
    crate::task::schedule(cx);
    Ok(())
}

pub fn check_timer() {
    let current_ms = get_time_ms();
    TIMERS.exclusive_session(|timers| {
        while let Some(timer) = timers.peek() {
            if timer.expire_ms <= current_ms {
                wakeup_task(Arc::clone(&timer.task));
                timers.pop();
            } else {
                break;
            }
        }
    });
    crate::agent_loop::tick(current_ms);
}

pub fn remove_process_timers(process: &Arc<ProcessControlBlock>) {
    let owner = Arc::as_ptr(process);
    TIMERS
        .exclusive_access()
        .retain(|t| t.task.process.as_ptr() != owner);
}
