mod context;
mod id;
mod manager;
mod process;
mod processor;
mod signal;
mod switch;
#[allow(clippy::module_inception)]
mod task;

use crate::agent_domain::agent_domain_owner_exited;
use crate::fs::{OpenFlags, open_file};
use crate::sbi::shutdown;
use alloc::sync::Arc;
use lazy_static::*;
use manager::{fetch_task, task_exited};
pub use process::ProcessControlBlock;
use switch::__switch;

pub use context::TaskContext;
pub use id::{IDLE_PID, KernelStack, PidHandle, ProcessIdentity, kstack_alloc, pid_alloc};
pub use manager::{add_task, pid2process, publish_thread, remove_from_pid2process, wakeup_task};
use processor::retire_task;
pub use processor::{
    current_kstack_top, current_process, current_task, current_trap_cx, current_trap_cx_user_va,
    current_user_token, run_tasks, schedule, take_current_task,
};
pub use signal::SignalFlags;
pub use task::{TaskControlBlock, TaskStatus};

pub fn suspend_current_and_run_next() {
    // There must be an application running.
    let task = take_current_task().unwrap();

    // ---- access current TCB exclusively
    let mut task_inner = task.inner_exclusive_access();
    let task_cx_ptr = &mut task_inner.task_cx as *mut TaskContext;
    // Change status to Ready
    task_inner.task_status = TaskStatus::Ready;
    drop(task_inner);
    // ---- release current TCB

    // push back to ready queue.
    add_task(task);
    // jump to scheduling cycle
    schedule(task_cx_ptr);
}

/// The caller must schedule immediately after setting a task's wait state.
pub fn block_current_task(interruptible: bool) -> *mut TaskContext {
    let task = take_current_task().unwrap();
    let mut inner = task.inner_exclusive_access();
    inner.task_status = if interruptible {
        TaskStatus::Blocked
    } else {
        TaskStatus::BlockedIo
    };
    &mut inner.task_cx
}

pub fn current_exit_requested() -> Option<i32> {
    current_process().inner_exclusive_access().exit_requested
}

/// Publish a process-wide exit request once. Blocked syscalls resume so that
/// they can release their stack-owned resources before their threads retire.
pub fn request_process_exit(process: &Arc<ProcessControlBlock>, exit_code: i32) {
    let binding = {
        let mut inner = process.inner_exclusive_access();
        if inner.exit_requested.is_some() || inner.is_zombie {
            return;
        }
        inner.exit_requested = Some(exit_code);
        for task in inner.tasks.iter().flatten() {
            if task.inner_exclusive_access().task_status == TaskStatus::Blocked {
                crate::timer::remove_timer(task);
                wakeup_task(task.clone());
            }
        }
        inner.agent_domain
    };
    if let Some(binding) = binding {
        binding.start_exit(exit_code);
        while let Some(worker) = binding.worker_to_cancel() {
            let process = pid2process(worker.pid)
                .filter(|process| process.identity() == worker)
                .expect("live Domain member has a published PCB");
            request_process_exit(&process, -125);
        }
    }
}

fn finish_process(process: &Arc<ProcessControlBlock>, exit_code: i32) {
    let pid = process.getpid();
    if pid == IDLE_PID {
        println!(
            "[kernel] Idle process exit with exit_code {} ...",
            exit_code
        );
        shutdown(exit_code != 0);
    }

    let binding = {
        let mut inner = process.inner_exclusive_access();
        inner.is_zombie = true;
        inner.exit_code = exit_code;
        let mut init = INITPROC.inner_exclusive_access();
        for child in core::mem::take(&mut inner.children) {
            child.inner_exclusive_access().parent = Some(Arc::downgrade(&INITPROC));
            init.children.push(child);
        }
        drop(init);
        inner.memory_set.retire_user_space();
        inner.agent = None;
        inner.fd_table = Default::default();
        inner.mutex_list = Default::default();
        inner.semaphore_list = Default::default();
        inner.condvar_list = Default::default();
        inner.tasks = Default::default();
        inner.task_res_allocator = id::RecycleAllocator::new();
        inner.agent_domain
    };
    remove_from_pid2process(pid);
    if let Some(binding) = binding {
        binding.finish_exit(exit_code);
    }
    agent_domain_owner_exited(process.identity());
}

pub fn exit_current_and_run_next(exit_code: i32) -> ! {
    let task = current_task().unwrap();
    let process = task.process.upgrade().unwrap();
    let is_main = task.inner_exclusive_access().res.as_ref().unwrap().tid == 0;
    if is_main {
        request_process_exit(&process, exit_code);
    }
    let process_exit_code = process.inner_exclusive_access().exit_requested;
    let res = {
        let mut inner = task.inner_exclusive_access();
        inner.exit_code = Some(process_exit_code.unwrap_or(exit_code));
        inner.task_status = TaskStatus::Exited;
        inner.res.take()
    };
    drop(res);
    crate::timer::remove_timer(&task);
    task_exited();

    if let Some(code) = process_exit_code {
        let has_live_threads = process
            .inner_exclusive_access()
            .tasks
            .iter()
            .flatten()
            .any(|thread| thread.inner_exclusive_access().task_status != TaskStatus::Exited);
        if !has_live_threads {
            finish_process(&process, code);
        }
    }

    // The scheduler drops the running thread's last reference on its own stack.
    retire_task(take_current_task().unwrap());
    drop(task);
    drop(process);
    let mut unused = TaskContext::zero_init();
    schedule(&mut unused);
    unreachable!("retired thread was scheduled");
}

lazy_static! {
    pub static ref INITPROC: Arc<ProcessControlBlock> = {
        let inode = open_file("initproc", OpenFlags::RDONLY).unwrap();
        let v = inode.read_all();
        ProcessControlBlock::new(v.as_slice())
    };
}

pub fn add_initproc() {
    let _initproc = INITPROC.clone();
}

pub fn check_signals_of_current() -> Option<(i32, &'static str)> {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    core::mem::replace(&mut inner.signals, SignalFlags::empty()).check_error()
}

pub fn current_add_signal(signal: SignalFlags) {
    let process = current_process();
    let mut process_inner = process.inner_exclusive_access();
    process_inner.signals |= signal;
}

#[cfg(feature = "agent-domain-test")]
pub use {id::live_kernel_stacks, manager::resources_in_use};
