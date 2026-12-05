use super::{ProcessControlBlock, TaskControlBlock, TaskStatus};
use crate::sync::UPIntrFreeCell;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::sync::Arc;
use lazy_static::*;

pub struct TaskManager {
    ready_queue: VecDeque<Arc<TaskControlBlock>>,
    priority_queue: VecDeque<Arc<TaskControlBlock>>,
    priority_last: bool,
}

/// A simple FIFO scheduler.
impl TaskManager {
    pub fn new() -> Self {
        Self {
            ready_queue: VecDeque::new(),
            priority_queue: VecDeque::new(),
            priority_last: false,
        }
    }
    pub fn add(&mut self, task: Arc<TaskControlBlock>, priority: bool) {
        if priority {
            self.priority_queue.push_back(task);
        } else {
            self.ready_queue.push_back(task);
        }
    }
    pub fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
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
    let priority = task.inner_exclusive_access().agent_priority;
    TASK_MANAGER.exclusive_access().add(task, priority);
}

pub fn wakeup_task(task: Arc<TaskControlBlock>) {
    let mut task_inner = task.inner_exclusive_access();
    if task_inner.task_status != TaskStatus::Blocked || task_inner.res.is_none() {
        return;
    }
    task_inner.task_status = TaskStatus::Ready;
    drop(task_inner);
    add_task(task);
}

pub fn fetch_task() -> Option<Arc<TaskControlBlock>> {
    let mut manager = TASK_MANAGER.exclusive_access();
    while let Some(task) = manager.fetch() {
        if task.inner_exclusive_access().res.is_some() {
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
