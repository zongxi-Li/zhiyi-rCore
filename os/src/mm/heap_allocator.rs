use crate::config::KERNEL_HEAP_SIZE;
use crate::sync::UPIntrFreeCell;
use alloc::sync::Arc;
use buddy_system_allocator::LockedHeap;
use core::{alloc::Layout, ptr::addr_of_mut};

#[global_allocator]
static HEAP_ALLOCATOR: LockedHeap = LockedHeap::empty();

/// heap space ([u8; KERNEL_HEAP_SIZE])
static mut HEAP_SPACE: [u8; KERNEL_HEAP_SIZE] = [0; KERNEL_HEAP_SIZE];

pub fn init_heap() {
    unsafe {
        HEAP_ALLOCATOR
            .lock()
            .init(addr_of_mut!(HEAP_SPACE) as usize, KERNEL_HEAP_SIZE);
    }
}

/// On stable Rust, probe the buddy-heap block used by Arc's two counters and
/// value. Keep interrupts masked across the probe and the only allocation.
pub fn try_arc<T>(value: T) -> Result<Arc<T>, isize> {
    static ALLOCATION: UPIntrFreeCell<()> = unsafe { UPIntrFreeCell::new(()) };
    let _interrupt_guard = ALLOCATION.exclusive_access();
    let (layout, _) = Layout::new::<[usize; 2]>()
        .extend(Layout::new::<T>())
        .map_err(|_| -12isize)?;
    let layout = layout.pad_to_align();
    {
        let mut heap = HEAP_ALLOCATOR.lock();
        let block = heap.alloc(layout).map_err(|_| -12isize)?;
        heap.dealloc(block, layout);
    }
    Ok(Arc::new(value))
}

#[allow(unused)]
pub fn heap_test() {
    use alloc::boxed::Box;
    use alloc::vec::Vec;
    unsafe extern "C" {
        safe fn sbss();
        safe fn ebss();
    }
    let bss_range = linker_symbol_addr!(sbss)..linker_symbol_addr!(ebss);
    let a = Box::new(5);
    assert_eq!(*a, 5);
    assert!(bss_range.contains(&(a.as_ref() as *const _ as usize)));
    drop(a);
    let mut v: Vec<usize> = Vec::new();
    for i in 0..500 {
        v.push(i);
    }
    for (i, val) in v.iter().take(500).enumerate() {
        assert_eq!(*val, i);
    }
    assert!(bss_range.contains(&(v.as_ptr() as usize)));
    drop(v);
    println!("heap_test passed!");
}

#[cfg(feature = "agent-domain-test")]
pub fn heap_bytes_in_use() -> usize {
    HEAP_ALLOCATOR.lock().stats_alloc_actual()
}
