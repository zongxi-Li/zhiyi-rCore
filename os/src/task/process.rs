use super::SignalFlags;
use super::TaskControlBlock;
use super::id::{ProcessIdentity, RecycleAllocator, TaskUserRes};
use super::manager::publish_process;
use super::{PidHandle, pid_alloc};
use crate::agent::{AgentControlBlock, AgentProcessConfig};
use crate::agent_domain::{AgentDomainBinding, create_agent_domain};
use crate::config::USER_STACK_SIZE;
use crate::fs::{File, Stdin, Stdout};
use crate::mm::{KERNEL_SPACE, MemorySet, translated_refmut, try_arc};
use crate::sync::{Condvar, Mutex, Semaphore, UPIntrFreeCell, UPIntrRefMut};
use crate::trap::{TrapContext, trap_handler};
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

pub struct ProcessControlBlock {
    // immutable
    pid: PidHandle,
    // mutable
    inner: UPIntrFreeCell<ProcessControlBlockInner>,
}

pub struct ProcessControlBlockInner {
    pub is_zombie: bool,
    pub exit_requested: Option<i32>,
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

    fn allocate(
        memory_set: MemorySet,
        parent: Option<&Arc<Self>>,
        fd_table: Vec<Option<Arc<dyn File + Send + Sync>>>,
        agent: Option<AgentControlBlock>,
    ) -> Result<Arc<Self>, isize> {
        try_arc(Self {
            pid: pid_alloc()?,
            inner: unsafe {
                UPIntrFreeCell::new(ProcessControlBlockInner {
                    is_zombie: false,
                    exit_requested: None,
                    memory_set,
                    parent: parent.map(Arc::downgrade),
                    children: Vec::new(),
                    exit_code: 0,
                    fd_table,
                    signals: SignalFlags::empty(),
                    tasks: Vec::new(),
                    task_res_allocator: RecycleAllocator::new(),
                    mutex_list: Vec::new(),
                    semaphore_list: Vec::new(),
                    condvar_list: Vec::new(),
                    agent,
                    agent_domain: None,
                })
            },
        })
    }

    fn stdio() -> Result<Vec<Option<Arc<dyn File + Send + Sync>>>, isize> {
        let mut files: Vec<Option<Arc<dyn File + Send + Sync>>> = Vec::new();
        files.try_reserve_exact(3).map_err(|_| -12isize)?;
        files.push(Some(try_arc(Stdin)?));
        let stdout = try_arc(Stdout)?;
        files.push(Some(stdout.clone()));
        files.push(Some(stdout));
        Ok(files)
    }

    fn prepare_main_task(
        process: &Arc<Self>,
        stack_base: usize,
        entry: usize,
    ) -> Result<Arc<TaskControlBlock>, isize> {
        let task = TaskControlBlock::try_new(process, stack_base, true)?;
        let inner = task.inner_exclusive_access();
        *inner.get_trap_cx() = TrapContext::app_init_context(
            entry,
            inner.res.as_ref().unwrap().ustack_top(),
            KERNEL_SPACE.exclusive_access().token(),
            task.kstack.get_top(),
            linker_symbol_addr!(trap_handler),
        );
        drop(inner);
        Ok(task)
    }

    pub fn new(elf_data: &[u8]) -> Arc<Self> {
        let (memory, stack, entry) = MemorySet::try_from_elf(elf_data).expect("init image");
        let process = Self::allocate(memory, None, Self::stdio().expect("init stdio"), None)
            .expect("init process");
        let task = Self::prepare_main_task(&process, stack, entry).expect("init task");
        publish_process(&process, &task, || {
            process
                .inner_exclusive_access()
                .tasks
                .push(Some(task.clone()));
            Ok(())
        })
        .expect("publish init");
        process
    }

    pub fn new_agent(
        elf_data: &[u8],
        config: AgentProcessConfig,
        parent: Arc<Self>,
    ) -> Result<Arc<Self>, isize> {
        if parent.inner_exclusive_access().exit_requested.is_some() {
            return Err(-125);
        }
        let (memory, stack, entry, context_base, context_size) =
            MemorySet::from_elf_with_agent_context(elf_data, config.context_pages)?;
        let agent = AgentControlBlock::new(config, context_base, context_size);
        let process = Self::allocate(memory, Some(&parent), Self::stdio()?, Some(agent))?;
        let task = Self::prepare_main_task(&process, stack, entry)?;
        publish_process(&process, &task, || {
            let mut parent_inner = parent.inner_exclusive_access();
            parent_inner.children.try_reserve(1).map_err(|_| -12isize)?;
            let binding = create_agent_domain(parent.identity(), process.identity())?;
            let mut inner = process.inner_exclusive_access();
            inner.agent_domain = Some(binding);
            inner.tasks.push(Some(task.clone()));
            parent_inner.children.push(process.clone());
            Ok(())
        })?;
        Ok(process)
    }

    /// Only support processes with a single thread.
    pub fn exec(self: &Arc<Self>, elf_data: &[u8], args: Vec<String>) -> Result<(), isize> {
        {
            let inner = self.inner_exclusive_access();
            if inner.exit_requested.is_some() {
                return Err(-125);
            }
            if inner.thread_count() != 1 {
                return Err(-22);
            }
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
        let (mut memory_set, ustack_base, entry_point, context_region) =
            if let Some(pages) = agent_pages {
                let (memory_set, ustack_base, entry_point, context_base, context_size) =
                    MemorySet::from_elf_with_agent_context(elf_data, pages)?;
                (
                    memory_set,
                    ustack_base,
                    entry_point,
                    Some((context_base, context_size)),
                )
            } else {
                let (memory_set, ustack_base, entry_point) = MemorySet::try_from_elf(elf_data)?;
                (memory_set, ustack_base, entry_point, None)
            };
        TaskUserRes::try_map(&mut memory_set, ustack_base, 0)?;
        let new_token = memory_set.token();
        {
            let mut process_inner = self.inner_exclusive_access();
            process_inner.memory_set = memory_set;
            if let (Some(agent), Some((context_base, context_size))) =
                (process_inner.agent.as_mut(), context_region)
            {
                agent.reset_context_region(context_base, context_size);
            }
        }
        // The replacement image and main-thread mappings are now complete.
        let task = self.inner_exclusive_access().get_task(0);
        let mut task_inner = task.inner_exclusive_access();
        task_inner.res.as_mut().unwrap().ustack_base = ustack_base;
        task_inner.trap_cx_ppn = task_inner.res.as_mut().unwrap().trap_cx_ppn();
        // push arguments on user stack
        let mut user_sp = task_inner.res.as_mut().unwrap().ustack_top();
        user_sp -= (args.len() + 1) * core::mem::size_of::<usize>();
        let argv_base = user_sp;
        let write_arg = |index, value| {
            let slot = argv_base + index * core::mem::size_of::<usize>();
            *translated_refmut(new_token, slot as *mut usize) = value;
        };
        write_arg(args.len(), 0);
        for (index, argument) in args.iter().enumerate() {
            user_sp -= argument.len() + 1;
            write_arg(index, user_sp);
            let mut p = user_sp;
            for byte in argument.as_bytes() {
                *translated_refmut(new_token, p as *mut u8) = *byte;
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
    pub fn fork(self: &Arc<Self>) -> Result<Arc<Self>, isize> {
        let parent = self.inner_exclusive_access();
        if parent.thread_count() != 1 {
            return Err(-22);
        }
        let admission = parent
            .agent_domain
            .map(|binding| {
                binding
                    .admission_generation()
                    .map(|generation| (binding, generation))
            })
            .transpose()?;
        let memory = MemorySet::try_clone_user(&parent.memory_set)?;
        let mut files = Vec::new();
        files
            .try_reserve_exact(parent.fd_table.len())
            .map_err(|_| -12isize)?;
        files.extend(parent.fd_table.iter().cloned());
        let stack_base = parent
            .get_task(0)
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .ustack_base();
        let metadata = parent.agent;
        drop(parent);

        let child = Self::allocate(memory, Some(self), files, metadata)?;
        let task = TaskControlBlock::try_new(&child, stack_base, false)?;
        task.inner_exclusive_access().get_trap_cx().kernel_sp = task.kstack.get_top();
        publish_process(&child, &task, || {
            let mut parent = self.inner_exclusive_access();
            parent.children.try_reserve(1).map_err(|_| -12isize)?;
            let binding = admission
                .map(|(binding, generation)| binding.attach_worker(generation, child.identity()))
                .transpose()?;
            let mut inner = child.inner_exclusive_access();
            inner.agent_domain = binding;
            inner.tasks.push(Some(task.clone()));
            parent.children.push(child.clone());
            Ok(())
        })?;
        Ok(child)
    }

    pub fn identity(&self) -> ProcessIdentity {
        self.pid.0
    }

    pub fn getpid(&self) -> usize {
        self.identity().pid
    }
}
