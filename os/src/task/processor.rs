use super::__switch;
use super::{ProcessControlBlock, TaskContext, TaskControlBlock};
use super::{TaskStatus, fetch_task};
use crate::sync::UPIntrFreeCell;
use crate::trap::TrapContext;
use alloc::sync::Arc;
use lazy_static::*;

pub struct Processor {
    current: Option<Arc<TaskControlBlock>>,
    idle_task_cx: TaskContext,
}

impl Processor {
    pub fn new() -> Self {
        Self {
            current: None,
            idle_task_cx: TaskContext::zero_init(),
        }
    }
    fn get_idle_task_cx_ptr(&mut self) -> *mut TaskContext {
        &mut self.idle_task_cx as *mut _
    }
    pub fn take_current(&mut self) -> Option<Arc<TaskControlBlock>> {
        self.current.take()
    }
    pub fn current(&self) -> Option<Arc<TaskControlBlock>> {
        self.current.as_ref().map(Arc::clone)
    }
}

lazy_static! {
    pub static ref PROCESSOR: UPIntrFreeCell<Processor> =
        unsafe { UPIntrFreeCell::new(Processor::new()) };
}

pub fn run_tasks() {
    loop {
        let mut processor = PROCESSOR.exclusive_access();
        #[cfg(feature = "acg-adaptive")]
        crate::agent_wait::adaptive::before_dispatch();
        if let Some(task) = fetch_task() {
            let idle_task_cx_ptr = processor.get_idle_task_cx_ptr();
            #[cfg(feature = "oscode")]
            let mut domain_id = 0;
            if let Some(process) = task.process.upgrade() {
                let mut inner = process.inner_exclusive_access();
                #[cfg(feature = "oscode")]
                if let Some(binding) = &inner.agent_domain {
                    domain_id = binding.domain.id();
                }
                if let Some(agent) = inner.agent.as_mut() {
                    agent.loop_state = crate::agent::AgentLoopState::Running;
                }
                if let Some(runtime) = inner.agent_loop.as_mut() {
                    runtime.dispatches = runtime.dispatches.saturating_add(1);
                }
            }
            // access coming task TCB exclusively
            let next_task_cx_ptr = task.inner.exclusive_session(|task_inner| {
                #[cfg(feature = "acg-adaptive")]
                task_inner.runtime.enter(crate::agent_wait::adaptive::State::Running);
                task_inner.task_status = TaskStatus::Running;
                &task_inner.task_cx as *const TaskContext
            });
            let account = Arc::clone(&task.cpu);
            processor.current = Some(task);
            // release processor manually
            drop(processor);
            let start=crate::timer::get_time();
            unsafe {
                __switch(idle_task_cx_ptr, next_task_cx_ptr);
            }
            let elapsed = crate::timer::get_time().saturating_sub(start);
            account.charge(elapsed);
            #[cfg(feature = "oscode")]
            super::lab::charge(domain_id, elapsed as u64);
        } else {
            drop(processor);
            // Device and timer interrupts can make a blocked task runnable.
            unsafe {
                riscv::register::sstatus::set_sie();
                riscv::asm::wfi();
            }
        }
    }
}

pub fn take_current_task() -> Option<Arc<TaskControlBlock>> {
    PROCESSOR.exclusive_access().take_current()
}

pub fn current_task() -> Option<Arc<TaskControlBlock>> {
    PROCESSOR.exclusive_access().current()
}

pub fn current_process() -> Arc<ProcessControlBlock> {
    current_task().unwrap().process.upgrade().unwrap()
}

pub fn current_user_token() -> usize {
    let task = current_task().unwrap();
    task.get_user_token()
}

pub fn current_trap_cx() -> &'static mut TrapContext {
    current_task()
        .unwrap()
        .inner_exclusive_access()
        .get_trap_cx()
}

pub fn current_trap_cx_user_va() -> usize {
    current_task()
        .unwrap()
        .inner_exclusive_access()
        .res
        .as_ref()
        .unwrap()
        .trap_cx_user_va()
}

pub fn current_kstack_top() -> usize {
    current_task().unwrap().kstack.get_top()
}

pub fn schedule(switched_task_cx_ptr: *mut TaskContext) {
    let idle_task_cx_ptr =
        PROCESSOR.exclusive_session(|processor| processor.get_idle_task_cx_ptr());
    unsafe {
        __switch(switched_task_cx_ptr, idle_task_cx_ptr);
    }
}
