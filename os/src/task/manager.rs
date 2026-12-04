use super::{ProcessControlBlock, TaskControlBlock, TaskStatus};
use crate::sync::UPIntrFreeCell;
use alloc::sync::Arc;
use alloc::{collections::VecDeque, vec::Vec};
use lazy_static::*;

pub struct TaskManager {
    ready_queue: VecDeque<Arc<TaskControlBlock>>,
    live_tasks: usize,
}

/// A simple FIFO scheduler.
impl TaskManager {
    pub fn new() -> Self {
        Self {
            ready_queue: VecDeque::new(),
            live_tasks: 0,
        }
    }
    fn reserve_task(&mut self) -> Result<(), isize> {
        self.ready_queue
            .try_reserve(self.live_tasks + 1 - self.ready_queue.len())
            .map_err(|_| -12isize)
    }

    pub fn add(&mut self, task: Arc<TaskControlBlock>) {
        self.ready_queue.push_back(task);
    }
    pub fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
        self.ready_queue.pop_front()
    }
}

lazy_static! {
    pub static ref TASK_MANAGER: UPIntrFreeCell<TaskManager> =
        unsafe { UPIntrFreeCell::new(TaskManager::new()) };
    static ref PID2PCB: UPIntrFreeCell<Vec<Arc<ProcessControlBlock>>> =
        unsafe { UPIntrFreeCell::new(Vec::new()) };
}

pub fn add_task(task: Arc<TaskControlBlock>) {
    TASK_MANAGER.exclusive_access().add(task);
}

pub fn wakeup_task(task: Arc<TaskControlBlock>) -> bool {
    let mut task_inner = task.inner_exclusive_access();
    if !matches!(
        task_inner.task_status,
        TaskStatus::Blocked | TaskStatus::BlockedIo
    ) {
        return false;
    }
    task_inner.task_status = TaskStatus::Ready;
    drop(task_inner);
    add_task(task);
    true
}

pub fn fetch_task() -> Option<Arc<TaskControlBlock>> {
    TASK_MANAGER.exclusive_access().fetch()
}

pub fn pid2process(pid: usize) -> Option<Arc<ProcessControlBlock>> {
    let map = PID2PCB.exclusive_access();
    map.binary_search_by_key(&pid, |process| process.getpid())
        .ok()
        .map(|index| map[index].clone())
}

/// Reserve both publication slots before invoking the final setup step.
pub fn publish_process(
    process: &Arc<ProcessControlBlock>,
    task: &Arc<TaskControlBlock>,
    setup: impl FnOnce() -> Result<(), isize>,
) -> Result<(), isize> {
    let mut map = PID2PCB.exclusive_access();
    let mut manager = TASK_MANAGER.exclusive_access();
    map.try_reserve(1).map_err(|_| -12isize)?;
    manager.reserve_task()?;
    setup()?;
    let index = map
        .binary_search_by_key(&process.getpid(), |process| process.getpid())
        .unwrap_err();
    map.insert(index, process.clone());
    manager.live_tasks += 1;
    manager.add(task.clone());
    Ok(())
}

pub fn publish_thread(
    setup: impl FnOnce() -> Result<Arc<TaskControlBlock>, isize>,
) -> Result<(), isize> {
    let mut manager = TASK_MANAGER.exclusive_access();
    manager.reserve_task()?;
    let task = setup()?;
    manager.live_tasks += 1;
    manager.add(task);
    Ok(())
}

pub fn task_exited() {
    TASK_MANAGER.exclusive_access().live_tasks -= 1;
}

pub fn remove_from_pid2process(pid: usize) {
    let mut map = PID2PCB.exclusive_access();
    let index = map
        .binary_search_by_key(&pid, |process| process.getpid())
        .expect("published PID");
    map.remove(index);
}

#[cfg(feature = "agent-domain-test")]
pub fn resources_in_use() -> (usize, usize, usize) {
    let processes = PID2PCB.exclusive_access();
    let tasks = TASK_MANAGER.exclusive_access();
    (processes.len(), tasks.live_tasks, tasks.ready_queue.len())
}
