//! Kernel-owned ring of Context Nodes in the current Agent's address space.

use crate::agent::{AgentContextMeta, MAX_AGENT_CONTEXT_PAGES};
use crate::config::PAGE_SIZE;
use crate::context_path_abi::{
    CONTEXT_ABI_VERSION, CONTEXT_NO_SLOT, CONTEXT_SUMMARY_MAX, ContextNode, ContextPathInfo,
    ContextPushArgs,
};
use crate::mm::{MemorySet, try_copy_from_user};
use crate::timer::get_time_ms;
use core::mem::size_of;
use core::ptr;

const NODE_SIZE: usize = size_of::<ContextNode>();
const NODES_PER_PAGE: usize = PAGE_SIZE / NODE_SIZE;
const _: () = assert!(PAGE_SIZE.is_multiple_of(NODE_SIZE));

const ENOENT: isize = -2;
const EFAULT: isize = -14;
pub(crate) const EINVAL: isize = -22;
const ENOSPC: isize = -28;
const EOVERFLOW: isize = -75;

/// Mapped physical addresses, valid for the duration of the PCB borrow.
struct ContextRegion<'a> {
    pages: [*mut u8; MAX_AGENT_CONTEXT_PAGES],
    _memory: &'a MemorySet,
}

impl<'a> ContextRegion<'a> {
    fn new(memory: &'a MemorySet, meta: &AgentContextMeta) -> Result<Self, isize> {
        if meta.size < NODE_SIZE {
            return Err(ENOSPC);
        }
        if meta.pages > MAX_AGENT_CONTEXT_PAGES || meta.pages * PAGE_SIZE != meta.size {
            return Err(EFAULT);
        }
        meta.base.checked_add(meta.size).ok_or(EFAULT)?;
        let mut pages = [ptr::null_mut(); MAX_AGENT_CONTEXT_PAGES];
        for (index, page) in pages[..meta.pages].iter_mut().enumerate() {
            *page = memory.agent_context_page(meta.base + index * PAGE_SIZE)?;
        }
        Ok(Self {
            pages,
            _memory: memory,
        })
    }

    fn node(&self, slot: usize) -> *mut ContextNode {
        let page = self.pages[slot / NODES_PER_PAGE];
        page.wrapping_add((slot % NODES_PER_PAGE) * NODE_SIZE)
            .cast()
    }

    fn sequence(&self, slot: usize) -> u64 {
        // The PCB borrow keeps the verified mapping alive and serializes path operations.
        unsafe { ptr::addr_of!((*self.node(slot)).sequence).read() }
    }

    fn write(&self, slot: usize, node: ContextNode) {
        // A slot is aligned and entirely within a verified, user-read-only page.
        unsafe { self.node(slot).write(node) }
    }

    fn erase(&self, slot: usize) {
        // A slot consists entirely of integers and can be zero-filled.
        unsafe { self.node(slot).write_bytes(0, 1) }
    }
}

impl AgentContextMeta {
    fn slot(&self, index: usize) -> usize {
        (self.head + index) % (self.size / NODE_SIZE)
    }

    fn find(&self, region: &ContextRegion<'_>, sequence: u64) -> Result<usize, isize> {
        let mut first = 0;
        let mut end = self.count;
        while first < end {
            let mid = first + (end - first) / 2;
            match region.sequence(self.slot(mid)).cmp(&sequence) {
                core::cmp::Ordering::Less => first = mid + 1,
                core::cmp::Ordering::Equal => return Ok(mid),
                core::cmp::Ordering::Greater => end = mid,
            }
        }
        Err(ENOENT)
    }

    fn changed_version(&self) -> Result<u64, isize> {
        self.version.checked_add(1).ok_or(EOVERFLOW)
    }

    pub(crate) fn push_context(
        &mut self,
        memory: &MemorySet,
        args: ContextPushArgs,
    ) -> Result<isize, isize> {
        let request_len = args.request_len as usize;
        let result_len = args.result_len as usize;
        if request_len > CONTEXT_SUMMARY_MAX
            || result_len > CONTEXT_SUMMARY_MAX
            || args.reserved != 0
        {
            return Err(EINVAL);
        }
        let sequence = isize::try_from(self.next_sequence).map_err(|_| EOVERFLOW)?;
        let version = self.changed_version()?;
        let mut node = ContextNode {
            sequence: self.next_sequence,
            timestamp: 0,
            request_len: request_len as u16,
            result_len: result_len as u16,
            flags: args.flags,
            request: [0; CONTEXT_SUMMARY_MAX],
            result: [0; CONTEXT_SUMMARY_MAX],
            reserved: [0; 8],
        };
        let token = memory.token();
        try_copy_from_user(
            token,
            args.request_ptr as *const u8,
            &mut node.request[..request_len],
        )?;
        try_copy_from_user(
            token,
            args.result_ptr as *const u8,
            &mut node.result[..result_len],
        )?;

        let region = ContextRegion::new(memory, self)?;
        let capacity = self.size / NODE_SIZE;
        node.timestamp = get_time_ms() as u64;
        region.write(self.slot(self.count), node);
        if self.count == capacity {
            self.head = self.slot(1);
        } else {
            self.count += 1;
        }
        self.version = version;
        self.next_sequence += 1;
        Ok(sequence)
    }

    pub(crate) fn query_context(
        &self,
        memory: &MemorySet,
        sequence: u64,
    ) -> Result<ContextPathInfo, isize> {
        let region = ContextRegion::new(memory, self)?;
        let slot = if sequence == 0 {
            CONTEXT_NO_SLOT
        } else {
            self.slot(self.find(&region, sequence)?) as u32
        };
        Ok(ContextPathInfo {
            abi_version: CONTEXT_ABI_VERSION,
            node_size: NODE_SIZE as u32,
            base: self.base as u64,
            size: self.size as u64,
            version: self.version,
            next_sequence: self.next_sequence,
            head: self.head as u32,
            count: self.count as u32,
            capacity: (self.size / NODE_SIZE) as u32,
            slot,
        })
    }

    pub(crate) fn rollback_context(
        &mut self,
        memory: &MemorySet,
        sequence: u64,
    ) -> Result<isize, isize> {
        if sequence == 0 {
            return Err(EINVAL);
        }
        let region = ContextRegion::new(memory, self)?;
        let keep = self.find(&region, sequence)? + 1;
        self.truncate(&region, keep)
    }

    pub(crate) fn clear_context(&mut self, memory: &MemorySet) -> Result<isize, isize> {
        let region = ContextRegion::new(memory, self)?;
        self.truncate(&region, 0)
    }

    fn truncate(&mut self, region: &ContextRegion<'_>, keep: usize) -> Result<isize, isize> {
        if keep == self.count {
            return Ok(0);
        }
        let version = self.changed_version()?;
        for index in keep..self.count {
            region.erase(self.slot(index));
        }
        self.count = keep;
        if keep == 0 {
            self.head = 0;
        }
        self.version = version;
        Ok(0)
    }
}
