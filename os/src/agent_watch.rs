//! One registration per Agent. Sorted ranges keep unrelated PCBs off the write path.
use crate::{sync::UPIntrFreeCell, task::ProcessControlBlock};
use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};

struct Watch {
    key: (u64, u64),
    process: Weak<ProcessControlBlock>,
}

static TABLE: UPIntrFreeCell<Vec<Watch>> = unsafe { UPIntrFreeCell::new(Vec::new()) };

pub fn remove(p: &ProcessControlBlock) {
    TABLE
        .exclusive_access()
        .retain(|w| !core::ptr::eq(w.process.as_ptr(), p));
}

pub fn set(p: &Arc<ProcessControlBlock>, domain: u64, file: u64) -> Result<(), isize> {
    if !cfg!(feature = "watch-index") {
        return Ok(());
    }
    let mut table = TABLE.exclusive_access();
    if let Some(i) = table
        .iter()
        .position(|w| core::ptr::eq(w.process.as_ptr(), p.as_ref()))
    {
        table.remove(i);
    } else {
        table.try_reserve(1).map_err(|_| -12isize)?;
    }
    let key = (domain, file);
    let index = table.partition_point(|w| w.key <= key);
    table.insert(
        index,
        Watch {
            key,
            process: Arc::downgrade(p),
        },
    );
    Ok(())
}

pub fn entry_count() -> usize {
    TABLE.exclusive_access().len()
}

pub fn visit(domain: u64, file: u64, mut deliver: impl FnMut(Arc<ProcessControlBlock>)) {
    let table = TABLE.exclusive_access();
    for key in [(domain, 0), (domain, file)] {
        let start = table.partition_point(|w| w.key < key);
        for watch in table[start..].iter().take_while(|w| w.key == key) {
            if let Some(p) = watch.process.upgrade() {
                crate::p11_stats::inc(crate::p11_stats::WATCH_CANDIDATES);
                deliver(p);
            }
        }
    }
}
