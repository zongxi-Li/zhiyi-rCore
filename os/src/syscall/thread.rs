use crate::{
    mm::kernel_token,
    task::{TaskControlBlock, current_task, publish_thread},
    trap::{TrapContext, trap_handler},
};

pub fn sys_thread_create(entry: usize, arg: usize) -> isize {
    let task = current_task().unwrap();
    let process = task.process.upgrade().unwrap();
    let stack_base = task
        .inner_exclusive_access()
        .res
        .as_ref()
        .unwrap()
        .ustack_base();
    let mut tid = 0;
    let result = publish_thread(|| {
        let task = TaskControlBlock::try_new(&process, stack_base, true)?;
        let inner = task.inner_exclusive_access();
        let res = inner.res.as_ref().unwrap();
        tid = res.tid;
        let trap = inner.get_trap_cx();
        *trap = TrapContext::app_init_context(
            entry,
            res.ustack_top(),
            kernel_token(),
            task.kstack.get_top(),
            linker_symbol_addr!(trap_handler),
        );
        trap.x[10] = arg;
        drop(inner);
        let mut inner = process.inner_exclusive_access();
        if inner.tasks.len() <= tid {
            inner.tasks.resize_with(tid + 1, || None);
        }
        inner.tasks[tid] = Some(task.clone());
        Ok(task)
    });
    result.map_or_else(|error| error, |()| tid as isize)
}

pub fn sys_gettid() -> isize {
    current_task()
        .unwrap()
        .inner_exclusive_access()
        .res
        .as_ref()
        .unwrap()
        .tid as isize
}

/// thread does not exist, return -1
/// thread has not exited yet, return -2
/// otherwise, return thread's exit code
pub fn sys_waittid(tid: usize) -> i32 {
    let task = current_task().unwrap();
    let process = task.process.upgrade().unwrap();
    let task_inner = task.inner_exclusive_access();
    let mut process_inner = process.inner_exclusive_access();
    // a thread cannot wait for itself
    if task_inner.res.as_ref().unwrap().tid == tid {
        return -1;
    }
    let mut exit_code: Option<i32> = None;
    let waited_task = process_inner.tasks.get(tid).and_then(Option::as_ref);
    if let Some(waited_task) = waited_task {
        if let Some(waited_exit_code) = waited_task.inner_exclusive_access().exit_code {
            exit_code = Some(waited_exit_code);
        }
    } else {
        // waited thread does not exist
        return -1;
    }
    if let Some(exit_code) = exit_code {
        // dealloc the exited thread
        process_inner.tasks[tid] = None;
        process_inner.dealloc_tid(tid);
        exit_code
    } else {
        // waited thread has not exited
        -2
    }
}
