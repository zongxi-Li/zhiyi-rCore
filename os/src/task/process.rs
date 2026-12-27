use crate::capability::CapabilitySpace;
use super::TaskControlBlock;
use super::id::RecycleAllocator;
use super::manager::insert_into_pid2process;
use super::{PidHandle, pid_alloc};
use super::{SignalFlags, add_task};
use crate::agent::{AgentControlBlock, AgentProcessConfig};
use crate::agent_domain::{create_agent_domain, AgentDomainBinding};
use crate::config::USER_STACK_SIZE;
use crate::fs::{File, Stdin, Stdout};
use crate::mm::{KERNEL_SPACE, MemorySet, translated_refmut};
use crate::sync::{Condvar, Mutex, Semaphore, UPIntrFreeCell, UPIntrRefMut};
use crate::trap::{TrapContext, trap_handler};
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec;
use alloc::vec::Vec;

pub struct ProcessControlBlock {
    // immutable
    pub pid: PidHandle,
    pub capability_space: CapabilitySpace,
    // mutable
    inner: UPIntrFreeCell<ProcessControlBlockInner>,
}

pub struct ProcessControlBlockInner {
    pub is_zombie: bool,
    pub memory_set: MemorySet,
    pub parent: Option<Weak<ProcessControlBlock>>,
    pub children: Vec<Arc<ProcessControlBlock>>,
    pub exit_code: i32,
    pub fd_table: Vec<Option<Arc<dyn File + Send + Sync>>>,
    pub signals: SignalFlags,
    pub tasks: Vec<Option<Arc<TaskControlBlock>>>,
    pub task_res_allocator: RecycleAllocator,
    pub mutex_list: Vec<Option<Arc<dyn Mutex>>>,
    pub semaphore_list: Vec<Option<Arc<Semaphore>>>,
    pub condvar_list: Vec<Option<Arc<Condvar>>>,
    pub agent: Option<AgentControlBlock>,
    pub agent_loop: Option<crate::agent_loop::Runtime>,
    /// Logical Agent identity shared by the primary process and its workers.
    pub agent_domain: Option<AgentDomainBinding>,
}

impl ProcessControlBlockInner {
    #[allow(unused)]
    pub fn get_user_token(&self) -> usize {
        self.memory_set.token()
    }

    pub fn alloc_fd(&mut self) -> usize {
        if let Some(fd) = (0..self.fd_table.len()).find(|fd| self.fd_table[*fd].is_none()) {
            fd
        } else {
            self.fd_table.push(None);
            self.fd_table.len() - 1
        }
    }

    pub fn alloc_tid(&mut self) -> usize {
        self.task_res_allocator.alloc()
    }

    pub fn dealloc_tid(&mut self, tid: usize) {
        self.task_res_allocator.dealloc(tid)
    }

    pub fn thread_count(&self) -> usize {
        self.tasks.iter().flatten().count()
    }

    pub fn get_task(&self, tid: usize) -> Arc<TaskControlBlock> {
        self.tasks[tid].as_ref().unwrap().clone()
    }
}

impl ProcessControlBlock {
    pub fn inner_exclusive_access(&self) -> UPIntrRefMut<'_, ProcessControlBlockInner> {
        self.inner.exclusive_access()
    }

    pub fn new(elf_data: &[u8]) -> Arc<Self> {
        // memory_set with elf program headers/trampoline/trap context/user stack
        let (memory_set, ustack_base, entry_point) = MemorySet::from_elf(elf_data);
        // allocate a pid
        let pid_handle = pid_alloc();
        let process = Arc::new(Self {
            pid: pid_handle,
            capability_space: CapabilitySpace::new(),
            inner: unsafe {
                UPIntrFreeCell::new(ProcessControlBlockInner {
                    is_zombie: false,
                    memory_set,
                    parent: None,
                    children: Vec::new(),
                    exit_code: 0,
                    fd_table: vec![
                        // 0 -> stdin
                        Some(Arc::new(Stdin)),
                        // 1 -> stdout
                        Some(Arc::new(Stdout)),
                        // 2 -> stderr
                        Some(Arc::new(Stdout)),
                    ],
                    signals: SignalFlags::empty(),
                    tasks: Vec::new(),
                    task_res_allocator: RecycleAllocator::new(),
                    mutex_list: Vec::new(),
                    semaphore_list: Vec::new(),
                    condvar_list: Vec::new(),
                    agent: None,
                    agent_loop: None,
                    agent_domain: None,
                })
            },
        });
        // create a main thread, we should allocate ustack and trap_cx here
        let task = Arc::new(TaskControlBlock::new(
            Arc::clone(&process),
            ustack_base,
            true,
        ));
        // prepare trap_cx of main thread
        let task_inner = task.inner_exclusive_access();
        let trap_cx = task_inner.get_trap_cx();
        let ustack_top = task_inner.res.as_ref().unwrap().ustack_top();
        let kstack_top = task.kstack.get_top();
        drop(task_inner);
        *trap_cx = TrapContext::app_init_context(
            entry_point,
            ustack_top,
            KERNEL_SPACE.exclusive_access().token(),
            kstack_top,
            linker_symbol_addr!(trap_handler),
        );
        // add main thread to the process
        let mut process_inner = process.inner_exclusive_access();
        process_inner.tasks.push(Some(Arc::clone(&task)));
        drop(process_inner);
        insert_into_pid2process(process.getpid(), Arc::clone(&process));
        // add main thread to scheduler
        add_task(task);
        process
    }

    /// Create an Agent process as a child of parent.
    pub fn new_agent(
        elf_data: &[u8],
        config: AgentProcessConfig,
        parent: Arc<Self>,
    ) -> Result<Arc<Self>, isize> {
        crate::agent_loop::reserve_process()?;
        let (memory_set, ustack_base, entry_point, regions) =
            MemorySet::from_elf_with_agent_context(elf_data, config.context_pages)?;
        let pid_handle = pid_alloc();
        let domain_binding = create_agent_domain(&parent, pid_handle.0).ok_or(-12isize)?;
        let agent = AgentControlBlock::new(config, regions);
        let fd_table: Vec<Option<Arc<dyn File + Send + Sync>>> = if cfg!(feature = "oscode") && config.bridge_boot_id.is_none() {
            #[cfg(feature = "oscode")]
            { vec![Some(Arc::new(crate::fs::NullStdio)), Some(Arc::new(crate::fs::NullStdio)), Some(Arc::new(crate::fs::NullStdio))] }
            #[cfg(not(feature = "oscode"))]
            unreachable!()
        } else {
            vec![Some(Arc::new(Stdin)), Some(Arc::new(Stdout)), Some(Arc::new(Stdout))]
        };
        let process = Arc::new(Self {
            pid: pid_handle,
            capability_space: CapabilitySpace::new(),
            inner: unsafe {
                UPIntrFreeCell::new(ProcessControlBlockInner {
                    is_zombie: false,
                    memory_set,
                    parent: Some(Arc::downgrade(&parent)),
                    children: Vec::new(),
                    exit_code: 0,
                    fd_table,
                    signals: SignalFlags::empty(),
                    tasks: Vec::new(),
                    task_res_allocator: RecycleAllocator::new(),
                    mutex_list: Vec::new(),
                    semaphore_list: Vec::new(),
                    condvar_list: Vec::new(),
                    agent: Some(agent),
                    agent_loop: Some(crate::agent_loop::Runtime::new()),
                    agent_domain: Some(domain_binding),
                })
            },
        });
        parent
            .inner_exclusive_access()
            .children
            .push(Arc::clone(&process));

        let task = Arc::new(TaskControlBlock::new(
            Arc::clone(&process),
            ustack_base,
            true,
        ));
        let task_inner = task.inner_exclusive_access();
        let trap_cx = task_inner.get_trap_cx();
        let ustack_top = task_inner.res.as_ref().unwrap().ustack_top();
        let kstack_top = task.kstack.get_top();
        drop(task_inner);
        *trap_cx = TrapContext::app_init_context(
            entry_point,
            ustack_top,
            KERNEL_SPACE.exclusive_access().token(),
            kstack_top,
            linker_symbol_addr!(trap_handler),
        );

        if let Some(id) = config.bridge_boot_id {
            #[cfg(feature = "oscode")]
            super::cpu::register_bridge(&process);
            let boot_id = alloc::format!("{id:016x}");
            let token = process.inner_exclusive_access().memory_set.token();
            let text = ustack_top - 32;
            let argv = text - 2 * core::mem::size_of::<usize>();
            for (offset, byte) in boot_id.bytes().chain(core::iter::once(0)).enumerate() {
                *translated_refmut(token, (text + offset) as *mut u8) = byte;
            }
            *translated_refmut(token, argv as *mut usize) = text;
            *translated_refmut(token, (argv + core::mem::size_of::<usize>()) as *mut usize) = 0;
            trap_cx.x[2] = argv;
            trap_cx.x[10] = 1;
            trap_cx.x[11] = argv;
        }
        let mut process_inner = process.inner_exclusive_access();
        process_inner.tasks.push(Some(Arc::clone(&task)));
        drop(process_inner);
        insert_into_pid2process(process.getpid(), Arc::clone(&process));
        add_task(task);
        crate::agent_loop::register(&process);
        Ok(process)
    }

    /// Only support processes with a single thread.
    pub fn exec(self: &Arc<Self>, elf_data: &[u8], args: Vec<String>) -> Result<(), isize> {
        if self.inner_exclusive_access().thread_count() != 1 {
            return Err(-22);
        }
        let arg_bytes = (args.len() + 1) * core::mem::size_of::<usize>()
            + args.iter().map(|arg| arg.len() + 1).sum::<usize>();
        if arg_bytes.next_multiple_of(16) > USER_STACK_SIZE {
            return Err(-7);
        }
        // Preserve the Agent Context Region when an Agent replaces its image.
        let agent_pages = self
            .inner_exclusive_access()
            .agent
            .map(|agent| agent.context_quota_pages);
        let (memory_set, ustack_base, entry_point, context_region) =
            if let Some(pages) = agent_pages {
                let (memory_set, ustack_base, entry_point, regions) =
                    MemorySet::from_elf_with_agent_context(elf_data, pages)?;
                (
                    memory_set,
                    ustack_base,
                    entry_point,
                    Some(regions),
                )
            } else {
                let (memory_set, ustack_base, entry_point) = MemorySet::from_user_elf(elf_data)?;
                (memory_set, ustack_base, entry_point, None)
            };
        let new_token = memory_set.token();
        #[cfg(feature = "oscode")]
        super::cpu::forget_bridge(self);
        crate::agent_loop::cancel_beat(self);
        crate::agent_watch::remove(self);
        crate::agent_wait::detach(self);
        crate::capability::reset_snapshot_grants(self.capability_space);
        {
            let mut process_inner = self.inner_exclusive_access();
            process_inner.memory_set = memory_set;
            if let (Some(agent), Some(regions)) =
                (process_inner.agent.as_mut(), context_region)
            {
                agent.reset_context_region(regions);
                agent.heartbeat_interval_ms = 0;
                agent.loop_state = crate::agent::AgentLoopState::Running;
                process_inner.agent_loop = Some(crate::agent_loop::Runtime::new());
            }
        }
        // then we alloc user resource for main thread again
        // since memory_set has been changed
        let task = self.inner_exclusive_access().get_task(0);
        let mut task_inner = task.inner_exclusive_access();
        task_inner.agent_priority = false;
        task_inner.res.as_mut().unwrap().ustack_base = ustack_base;
        task_inner.res.as_mut().unwrap().alloc_user_res();
        task_inner.trap_cx_ppn = task_inner.res.as_mut().unwrap().trap_cx_ppn();
        // push arguments on user stack
        let mut user_sp = task_inner.res.as_mut().unwrap().ustack_top();
        user_sp -= (args.len() + 1) * core::mem::size_of::<usize>();
        let argv_base = user_sp;
        let mut argv: Vec<_> = (0..=args.len())
            .map(|arg| {
                translated_refmut(
                    new_token,
                    (argv_base + arg * core::mem::size_of::<usize>()) as *mut usize,
                )
            })
            .collect();
        *argv[args.len()] = 0;
        for i in 0..args.len() {
            user_sp -= args[i].len() + 1;
            *argv[i] = user_sp;
            let mut p = user_sp;
            for c in args[i].as_bytes() {
                *translated_refmut(new_token, p as *mut u8) = *c;
                p += 1;
            }
            *translated_refmut(new_token, p as *mut u8) = 0;
        }
        // RISC-V psABI requires a 16-byte aligned stack on entry.
        user_sp -= user_sp % 16;
        // initialize trap_cx
        let mut trap_cx = TrapContext::app_init_context(
            entry_point,
            user_sp,
            KERNEL_SPACE.exclusive_access().token(),
            task.kstack.get_top(),
            linker_symbol_addr!(trap_handler),
        );
        trap_cx.x[10] = args.len();
        trap_cx.x[11] = argv_base;
        *task_inner.get_trap_cx() = trap_cx;
        Ok(())
    }

    /// Only support processes with a single thread.
    pub fn fork(self: &Arc<Self>, snapshot: Option<&crate::agent_snapshot::Snapshot>) -> Result<Arc<Self>, isize> {
        let mut parent = self.inner_exclusive_access();
        if parent.thread_count() != 1 {
            return Err(-22);
        }
        if parent.agent.is_some() && !parent.memory_set.can_clone_agent() {
            return Err(-12);
        }
        if parent.agent.is_some() {
            crate::agent_loop::reserve_process()?;
        }
        crate::p11_stats::inc(crate::p11_stats::FORK_CALLS);
        // clone parent's memory_set completely including trampoline/ustacks/trap_cxs
        let memory_set = MemorySet::from_existed_user(&parent.memory_set, snapshot);
        // alloc a pid
        let pid = pid_alloc();
        let child_pid = pid.0;
        let agent_domain = parent.agent_domain.as_ref().map(AgentDomainBinding::worker_binding);
        // copy fd table
        let mut new_fd_table: Vec<Option<Arc<dyn File + Send + Sync>>> = Vec::new();
        for fd in parent.fd_table.iter() {
            if let Some(file) = fd {
                new_fd_table.push(Some(file.clone()));
            } else {
                new_fd_table.push(None);
            }
        }
        // create child process pcb
        let child = Arc::new(Self {
            pid,
            capability_space: CapabilitySpace::new(),
            inner: unsafe {
                UPIntrFreeCell::new(ProcessControlBlockInner {
                    is_zombie: false,
                    memory_set,
                    parent: Some(Arc::downgrade(self)),
                    children: Vec::new(),
                    exit_code: 0,
                    fd_table: new_fd_table,
                    signals: SignalFlags::empty(),
                    tasks: Vec::new(),
                    task_res_allocator: RecycleAllocator::new(),
                    mutex_list: Vec::new(),
                    semaphore_list: Vec::new(),
                    condvar_list: Vec::new(),
                    agent: parent.agent.map(|mut agent| {
                        if let Some(s) = snapshot { agent.context = s.meta; }
                        agent.last_tool_request = 0;
                        agent.heartbeat_interval_ms = 0;
                        agent.loop_state = crate::agent::AgentLoopState::Ready;
                        agent
                    }),
                    agent_loop: parent.agent.map(|_| crate::agent_loop::Runtime::new()),
                    agent_domain: agent_domain.clone(),
                })
            },
        });
        // Register the forked process as a worker in the same logical Agent domain.
        if let Some(binding) = agent_domain.as_ref() {
            if !binding.attach_process(child_pid) {
                return Err(-11);
            }
        }
        // add child
        parent.children.push(Arc::clone(&child));
        // create main thread of child process
        let task = Arc::new(TaskControlBlock::new(
            Arc::clone(&child),
            parent
                .get_task(0)
                .inner_exclusive_access()
                .res
                .as_ref()
                .unwrap()
                .ustack_base(),
            // here we do not allocate trap_cx or ustack again
            // but mention that we allocate a new kstack here
            false,
        ));
        // attach task to child process
        let mut child_inner = child.inner_exclusive_access();
        child_inner.tasks.push(Some(Arc::clone(&task)));
        drop(child_inner);
        // modify kstack_top in trap_cx of this thread
        let task_inner = task.inner_exclusive_access();
        let trap_cx = task_inner.get_trap_cx();
        trap_cx.kernel_sp = task.kstack.get_top();
        drop(task_inner);
        insert_into_pid2process(child.getpid(), Arc::clone(&child));
        // add this thread to scheduler
        add_task(task);
        if parent.agent.is_some() {
            crate::agent_loop::register(&child);
        }
        Ok(child)
    }

    pub fn getpid(&self) -> usize {
        self.pid.0
    }
}
