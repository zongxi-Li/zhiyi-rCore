use super::{ProcessControlBlock, TaskControlBlock, TaskStatus};
use crate::{p11_stats as stats, sync::UPIntrFreeCell};
use alloc::collections::{BTreeMap, VecDeque};
use alloc::sync::Arc;
use lazy_static::*;

pub struct TaskManager {
    ready_queue: VecDeque<Arc<TaskControlBlock>>,
    priority_queue: VecDeque<Arc<TaskControlBlock>>,
    priority_last: bool,
    floor: u64,
}

/// Group scheduling with two FIFO queues and an optional flat fallback.
impl TaskManager {
    pub fn new() -> Self {
        Self {
            ready_queue: VecDeque::new(),
            priority_queue: VecDeque::new(),
            priority_last: false,
            floor: 0,
        }
    }
    pub fn add(&mut self, task: Arc<TaskControlBlock>, priority: bool) {
        if cfg!(feature = "domain-fair") {
            task.cpu
                .service
                .fetch_max(self.floor, core::sync::atomic::Ordering::Relaxed);
        }
        if priority {
            self.priority_queue.push_back(task);
        } else {
            self.ready_queue.push_back(task);
        }
    }
    // Always charge real elapsed ticks. Pick the smallest normalized service
    // first, then alternate the two FIFOs within the selected group.
    fn fetch_group(&mut self) -> Option<Arc<TaskControlBlock>> {
        use core::sync::atomic::Ordering::Relaxed;
        let first = self
            .ready_queue
            .iter()
            .chain(&self.priority_queue)
            .min_by_key(|t| t.cpu.service.load(Relaxed))?;
        let cpu = first.cpu.clone();
        self.floor = self.floor.max(cpu.service.load(Relaxed));
        let normal = self
            .ready_queue
            .iter()
            .position(|t| Arc::ptr_eq(&t.cpu, &cpu));
        let high = self
            .priority_queue
            .iter()
            .position(|t| Arc::ptr_eq(&t.cpu, &cpu));
        if let Some(i) = high.filter(|_| normal.is_none() || !cpu.priority_last.load(Relaxed)) {
            cpu.priority_last.store(true, Relaxed);
            if let Some(target_weak) = cpu.take_hint() {
                if let Some(target) = target_weak.upgrade() {
                    if Arc::ptr_eq(&cpu, &target.cpu) && target.inner_exclusive_access().inherited != 0
                    {
                        if let Some(j) = self
                            .priority_queue
                            .iter()
                            .position(|t| Arc::ptr_eq(t, &target))
                        {
                            cpu.handoffs.fetch_add(1, Relaxed);
                            stats::inc(stats::HANDOFF_VALID);
                            if j != i {
                                stats::inc(stats::HEAD_CHANGE);
                            }
                            return self.priority_queue.remove(j);
                        }
                    }
                }
                stats::inc(stats::HANDOFF_STALE);
            }
            return self.priority_queue.remove(i);
        }
        cpu.priority_last.store(false, Relaxed);
        self.ready_queue.remove(normal?)
    }
    pub fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
        if cfg!(feature = "domain-fair") {
            return self.fetch_group();
        }
        if !self.priority_queue.is_empty() && (!self.priority_last || self.ready_queue.is_empty()) {
            self.priority_last = true;
            self.priority_queue.pop_front()
        } else {
            self.priority_last = false;
            self.ready_queue.pop_front()
        }
    }
}

lazy_static! {
    pub static ref TASK_MANAGER: UPIntrFreeCell<TaskManager> =
        unsafe { UPIntrFreeCell::new(TaskManager::new()) };
    pub static ref PID2PCB: UPIntrFreeCell<BTreeMap<usize, Arc<ProcessControlBlock>>> =
        unsafe { UPIntrFreeCell::new(BTreeMap::new()) };
}

pub fn add_task(task: Arc<TaskControlBlock>) {
    {
        let mut inner = task.inner_exclusive_access();
        inner.ready_since = crate::timer::get_time_ms();
    }
    let priority = {
        let inner = task.inner_exclusive_access();
        inner.agent_priority || inner.inherited != 0
    };
    TASK_MANAGER.exclusive_access().add(task, priority);
}

pub fn wakeup_task(task: Arc<TaskControlBlock>) {
    let mut task_inner = task.inner_exclusive_access();
    if task_inner.task_status != TaskStatus::Blocked || task_inner.res.is_none() {
        return;
    }
    #[cfg(feature = "acg-adaptive")]
    task_inner.runtime.enter(crate::agent_wait::adaptive::State::Ready);
    task_inner.task_status = TaskStatus::Ready;
    drop(task_inner);
    add_task(task);
}

pub fn fetch_task() -> Option<Arc<TaskControlBlock>> {
    let now = crate::timer::get_time_ms();
    let mut manager = TASK_MANAGER.exclusive_access();
    while let Some(task) = manager.fetch() {
        let (ready, alive) = {
            let inner = task.inner_exclusive_access();
            (inner.ready_since, inner.res.is_some())
        };
        task.cpu.record_wait(now.saturating_sub(ready) as u64);
        if alive {
            return Some(task);
        }
    }
    None
}

pub fn remove_process_tasks(process: &Arc<ProcessControlBlock>) {
    let owner = Arc::as_ptr(process);
    let mut m = TASK_MANAGER.exclusive_access();
    m.ready_queue.retain(|t| t.process.as_ptr() != owner);
    m.priority_queue.retain(|t| t.process.as_ptr() != owner);
}

pub fn pid2process(pid: usize) -> Option<Arc<ProcessControlBlock>> {
    let map = PID2PCB.exclusive_access();
    map.get(&pid).map(Arc::clone)
}

pub fn insert_into_pid2process(pid: usize, process: Arc<ProcessControlBlock>) {
    PID2PCB.exclusive_access().insert(pid, process);
}

pub fn remove_from_pid2process(pid: usize) {
    let mut map = PID2PCB.exclusive_access();
    if map.remove(&pid).is_none() {
        panic!("cannot find pid {} in pid2task!", pid);
    }
}

// Only move an existing ready entry. A blocked recipient stays blocked.
pub fn requeue(task: &Arc<TaskControlBlock>, high: bool) {
    let mut manager = TASK_MANAGER.exclusive_access();
    let queue = if high {
        &mut manager.ready_queue
    } else {
        &mut manager.priority_queue
    };
    if let Some(i) = queue.iter().position(|entry| Arc::ptr_eq(entry, task)) {
        let entry = queue.remove(i).unwrap();
        stats::inc(stats::QUEUE_REQUEUE);
        manager.add(entry, high);
    }
}
