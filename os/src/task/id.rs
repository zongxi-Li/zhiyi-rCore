use super::ProcessControlBlock;
use crate::config::{
    KERNEL_STACK_SIZE, PAGE_SIZE, TRAMPOLINE, TRAP_CONTEXT_BASE, USER_STACK_SIZE, USER_VA_END,
};
use crate::mm::{KERNEL_SPACE, MapPermission, PhysPageNum, VirtAddr};
use crate::sync::UPIntrFreeCell;
use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};
use lazy_static::*;

pub struct RecycleAllocator {
    start: usize,
    current: usize,
    recycled: Vec<usize>,
}

impl RecycleAllocator {
    pub fn new() -> Self {
        Self::new_start(0)
    }
    pub fn new_start(current: usize) -> Self {
        RecycleAllocator {
            start: current,
            current,
            recycled: Vec::new(),
        }
    }
    pub fn try_alloc(&mut self) -> Result<usize, isize> {
        if let Some(id) = self.recycled.pop() {
            return Ok(id);
        }
        // Reserve space to return every issued ID, even during rollback.
        self.recycled
            .try_reserve(self.current - self.start + 1)
            .map_err(|_| -12isize)?;
        let id = self.current;
        self.current = id.checked_add(1).ok_or(-75isize)?;
        Ok(id)
    }
    pub fn dealloc(&mut self, id: usize) {
        assert!(id < self.current);
        assert!(
            !self.recycled.iter().any(|i| *i == id),
            "id {} has been deallocated!",
            id
        );
        self.recycled.push(id);
    }
}

lazy_static! {
    static ref PID_ALLOCATOR: UPIntrFreeCell<RecycleAllocator> =
        unsafe { UPIntrFreeCell::new(RecycleAllocator::new_start(1)) };
    static ref KSTACK_ALLOCATOR: UPIntrFreeCell<RecycleAllocator> =
        unsafe { UPIntrFreeCell::new(RecycleAllocator::new()) };
}

pub const IDLE_PID: usize = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub pid: usize,
    pub instance: u64,
}

pub struct PidHandle(pub ProcessIdentity);

pub fn pid_alloc() -> Result<PidHandle, isize> {
    static NEXT_INSTANCE: UPIntrFreeCell<u64> = unsafe { UPIntrFreeCell::new(1) };
    let mut next = NEXT_INSTANCE.exclusive_access();
    let instance = *next;
    if instance > isize::MAX as u64 {
        return Err(-75);
    }
    let pid = PID_ALLOCATOR.exclusive_access().try_alloc()?;
    *next += 1;
    Ok(PidHandle(ProcessIdentity { pid, instance }))
}

impl Drop for PidHandle {
    fn drop(&mut self) {
        PID_ALLOCATOR.exclusive_access().dealloc(self.0.pid);
    }
}

/// Return (bottom, top) of a kernel stack in kernel space.
pub fn kernel_stack_position(kstack_id: usize) -> (usize, usize) {
    let top = TRAMPOLINE - kstack_id * (KERNEL_STACK_SIZE + PAGE_SIZE);
    let bottom = top - KERNEL_STACK_SIZE;
    (bottom, top)
}

pub struct KernelStack(pub usize);

pub fn kstack_alloc() -> Result<KernelStack, isize> {
    let id = KSTACK_ALLOCATOR.exclusive_access().try_alloc()?;
    let stack = KernelStack(id);
    let (bottom, top) = kernel_stack_position(id);
    KERNEL_SPACE.exclusive_access().try_insert_framed_area(
        bottom.into(),
        top.into(),
        MapPermission::R | MapPermission::W,
    )?;
    Ok(stack)
}

impl Drop for KernelStack {
    fn drop(&mut self) {
        let (kernel_stack_bottom, _) = kernel_stack_position(self.0);
        let kernel_stack_bottom_va: VirtAddr = kernel_stack_bottom.into();
        KERNEL_SPACE
            .exclusive_access()
            .remove_area_with_start_vpn(kernel_stack_bottom_va.into());
        unsafe { core::arch::asm!("sfence.vma") };
        KSTACK_ALLOCATOR.exclusive_access().dealloc(self.0);
    }
}

impl KernelStack {
    #[allow(unused)]
    pub fn push_on_top<T>(&self, value: T) -> *mut T
    where
        T: Sized,
    {
        let kernel_stack_top = self.get_top();
        let ptr_mut = (kernel_stack_top - core::mem::size_of::<T>()) as *mut T;
        unsafe {
            *ptr_mut = value;
        }
        ptr_mut
    }
    pub fn get_top(&self) -> usize {
        let (_, kernel_stack_top) = kernel_stack_position(self.0);
        kernel_stack_top
    }
}

pub struct TaskUserRes {
    pub tid: usize,
    pub ustack_base: usize,
    pub process: Weak<ProcessControlBlock>,
}

fn trap_cx_bottom_from_tid(tid: usize) -> usize {
    TRAP_CONTEXT_BASE - tid * PAGE_SIZE
}

fn ustack_bottom_from_tid(ustack_base: usize, tid: usize) -> usize {
    ustack_base + tid * (PAGE_SIZE + USER_STACK_SIZE)
}

impl TaskUserRes {
    pub fn try_new(
        process: &Arc<ProcessControlBlock>,
        ustack_base: usize,
        alloc_user_res: bool,
    ) -> Result<Self, isize> {
        let mut inner = process.inner_exclusive_access();
        let tid = inner.task_res_allocator.try_alloc()?;
        let slots = tid.saturating_add(1).saturating_sub(inner.tasks.len());
        if inner.tasks.try_reserve(slots).is_err() {
            inner.dealloc_tid(tid);
            return Err(-12);
        }
        if alloc_user_res {
            if let Err(error) = Self::try_map(&mut inner.memory_set, ustack_base, tid) {
                inner.dealloc_tid(tid);
                return Err(error);
            }
        }
        Ok(Self {
            tid,
            ustack_base,
            process: Arc::downgrade(process),
        })
    }

    pub fn try_map(
        memory: &mut crate::mm::MemorySet,
        base: usize,
        tid: usize,
    ) -> Result<(), isize> {
        let bottom = ustack_bottom_from_tid(base, tid);
        let top = bottom + USER_STACK_SIZE;
        if top > USER_VA_END {
            return Err(-12);
        }
        memory.try_insert_framed_area(
            bottom.into(),
            top.into(),
            MapPermission::R | MapPermission::W | MapPermission::U,
        )?;
        let trap_bottom = trap_cx_bottom_from_tid(tid);
        if let Err(error) = memory.try_insert_framed_area(
            trap_bottom.into(),
            (trap_bottom + PAGE_SIZE).into(),
            MapPermission::R | MapPermission::W,
        ) {
            memory.remove_area_with_start_vpn(VirtAddr::from(bottom).into());
            return Err(error);
        }
        Ok(())
    }

    fn dealloc_user_res(&self) {
        let process = self.process.upgrade().unwrap();
        let mut process_inner = process.inner_exclusive_access();
        // dealloc ustack manually
        let ustack_bottom_va: VirtAddr = ustack_bottom_from_tid(self.ustack_base, self.tid).into();
        process_inner
            .memory_set
            .remove_area_with_start_vpn(ustack_bottom_va.into());
        // dealloc trap_cx manually
        let trap_cx_bottom_va: VirtAddr = trap_cx_bottom_from_tid(self.tid).into();
        process_inner
            .memory_set
            .remove_area_with_start_vpn(trap_cx_bottom_va.into());
    }

    pub fn trap_cx_user_va(&self) -> usize {
        trap_cx_bottom_from_tid(self.tid)
    }

    pub fn trap_cx_ppn(&self) -> PhysPageNum {
        let process = self.process.upgrade().unwrap();
        let process_inner = process.inner_exclusive_access();
        let trap_cx_bottom_va: VirtAddr = trap_cx_bottom_from_tid(self.tid).into();
        process_inner
            .memory_set
            .translate(trap_cx_bottom_va.into())
            .unwrap()
            .ppn()
    }

    pub fn ustack_base(&self) -> usize {
        self.ustack_base
    }
    pub fn ustack_top(&self) -> usize {
        ustack_bottom_from_tid(self.ustack_base, self.tid) + USER_STACK_SIZE
    }
}

impl Drop for TaskUserRes {
    fn drop(&mut self) {
        self.dealloc_user_res();
    }
}

#[cfg(feature = "agent-domain-test")]
pub fn live_kernel_stacks() -> usize {
    let allocator = KSTACK_ALLOCATOR.exclusive_access();
    allocator.current - allocator.recycled.len()
}
