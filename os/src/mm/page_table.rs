use super::{FrameTracker, PhysAddr, PhysPageNum, StepByOne, VirtAddr, VirtPageNum, frame_alloc};
use alloc::string::String;

use crate::config::{PAGE_SIZE, USER_VA_END};
use alloc::vec::Vec;
use bitflags::*;
use core::ptr::copy_nonoverlapping;

bitflags! {
    pub struct PTEFlags: u8 {
        const V = 1 << 0;
        const R = 1 << 1;
        const W = 1 << 2;
        const X = 1 << 3;
        const U = 1 << 4;
        const G = 1 << 5;
        const A = 1 << 6;
        const D = 1 << 7;
    }
}

#[derive(Copy, Clone)]
#[repr(C)]
pub struct PageTableEntry {
    pub bits: usize,
}

impl PageTableEntry {
    pub fn new(ppn: PhysPageNum, flags: PTEFlags) -> Self {
        PageTableEntry {
            bits: ppn.0 << 10 | flags.bits as usize,
        }
    }
    pub fn empty() -> Self {
        PageTableEntry { bits: 0 }
    }
    pub fn ppn(&self) -> PhysPageNum {
        (self.bits >> 10 & ((1usize << 44) - 1)).into()
    }
    pub fn flags(&self) -> PTEFlags {
        PTEFlags::from_bits(self.bits as u8).unwrap()
    }
    pub fn is_valid(&self) -> bool {
        (self.flags() & PTEFlags::V) != PTEFlags::empty()
    }
    pub fn readable(&self) -> bool {
        (self.flags() & PTEFlags::R) != PTEFlags::empty()
    }
    pub fn writable(&self) -> bool {
        (self.flags() & PTEFlags::W) != PTEFlags::empty()
    }
    pub fn executable(&self) -> bool {
        (self.flags() & PTEFlags::X) != PTEFlags::empty()
    }
}

pub struct PageTable {
    root_ppn: PhysPageNum,
    frames: Vec<FrameTracker>,
}

/// Assume that it won't oom when creating/mapping.
impl PageTable {
    pub fn try_new() -> Result<Self, isize> {
        let mut frames = Vec::new();
        frames.try_reserve(1).map_err(|_| -12isize)?;
        let frame = frame_alloc().ok_or(-12isize)?;
        let root_ppn = frame.ppn;
        frames.push(frame);
        Ok(Self { root_ppn, frames })
    }
    /// Temporarily used to get arguments from user space.
    pub fn from_token(satp: usize) -> Self {
        Self {
            root_ppn: PhysPageNum::from(satp & ((1usize << 44) - 1)),
            frames: Vec::new(),
        }
    }
    fn find_pte(&self, vpn: VirtPageNum) -> Option<&mut PageTableEntry> {
        let idxs = vpn.indexes();
        let mut ppn = self.root_ppn;
        let mut result: Option<&mut PageTableEntry> = None;
        for (i, idx) in idxs.iter().enumerate() {
            let pte = &mut ppn.get_pte_array()[*idx];
            if i == 2 {
                result = Some(pte);
                break;
            }
            if !pte.is_valid() {
                return None;
            }
            ppn = pte.ppn();
        }
        result
    }
    pub fn try_map(
        &mut self,
        vpn: VirtPageNum,
        ppn: PhysPageNum,
        flags: PTEFlags,
    ) -> Result<(), isize> {
        let [upper, middle, leaf] = vpn.indexes();
        let upper_entry = &mut self.root_ppn.get_pte_array()[upper];
        // Prepare a complete branch before publishing either intermediate PTE.
        let upper_frame = if upper_entry.is_valid() {
            None
        } else {
            Some(frame_alloc().ok_or(-12isize)?)
        };
        let middle_ppn = upper_frame
            .as_ref()
            .map_or_else(|| upper_entry.ppn(), |frame| frame.ppn);
        let middle_entry = &mut middle_ppn.get_pte_array()[middle];
        let middle_frame = if middle_entry.is_valid() {
            None
        } else {
            Some(frame_alloc().ok_or(-12isize)?)
        };
        let leaf_ppn = middle_frame
            .as_ref()
            .map_or_else(|| middle_entry.ppn(), |frame| frame.ppn);
        let entry = &mut leaf_ppn.get_pte_array()[leaf];
        if entry.is_valid() {
            return Err(-22);
        }
        self.frames
            .try_reserve(usize::from(upper_frame.is_some()) + usize::from(middle_frame.is_some()))
            .map_err(|_| -12isize)?;
        if let Some(frame) = upper_frame {
            *upper_entry = PageTableEntry::new(frame.ppn, PTEFlags::V);
            self.frames.push(frame);
        }
        if let Some(frame) = middle_frame {
            *middle_entry = PageTableEntry::new(frame.ppn, PTEFlags::V);
            self.frames.push(frame);
        }
        *entry = PageTableEntry::new(ppn, flags | PTEFlags::V);
        Ok(())
    }

    pub fn unmap(&mut self, vpn: VirtPageNum) {
        let [upper, middle, leaf] = vpn.indexes();
        let upper_entry = &mut self.root_ppn.get_pte_array()[upper];
        let middle_ppn = upper_entry.ppn();
        let middle_entry = &mut middle_ppn.get_pte_array()[middle];
        let leaf_ppn = middle_entry.ppn();
        let leaves = leaf_ppn.get_pte_array();
        assert!(leaves[leaf].is_valid(), "unmapping absent vpn {:?}", vpn);
        leaves[leaf] = PageTableEntry::empty();
        if leaves.iter().all(|entry| !entry.is_valid()) {
            self.drop_table(middle_entry);
            if middle_ppn
                .get_pte_array()
                .iter()
                .all(|entry| !entry.is_valid())
            {
                self.drop_table(upper_entry);
            }
        }
    }

    fn drop_table(&mut self, entry: &mut PageTableEntry) {
        let ppn = entry.ppn();
        *entry = PageTableEntry::empty();
        let index = self
            .frames
            .iter()
            .position(|frame| frame.ppn == ppn)
            .unwrap();
        self.frames.swap_remove(index);
    }

    pub fn translate(&self, vpn: VirtPageNum) -> Option<PageTableEntry> {
        self.find_pte(vpn).map(|pte| *pte)
    }
    pub fn translate_va(&self, va: VirtAddr) -> Option<PhysAddr> {
        self.find_pte(va.clone().floor()).map(|pte| {
            let aligned_pa: PhysAddr = pte.ppn().into();
            let offset = va.page_offset();
            let aligned_pa_usize: usize = aligned_pa.into();
            (aligned_pa_usize + offset).into()
        })
    }
    /// Retire an address space after all of its threads have stopped using it.
    pub fn retire(&mut self) {
        self.root_ppn = PhysPageNum(0);
        self.frames = Vec::new();
    }

    pub fn token(&self) -> usize {
        debug_assert_ne!(self.root_ppn.0, 0, "retired page table");
        8usize << 60 | self.root_ppn.0
    }
}

pub fn translated_byte_buffer(token: usize, ptr: *const u8, len: usize) -> Vec<&'static mut [u8]> {
    let page_table = PageTable::from_token(token);
    let mut start = ptr as usize;
    let end = start + len;
    let mut v = Vec::new();
    while start < end {
        let start_va = VirtAddr::from(start);
        let mut vpn = start_va.floor();
        let ppn = page_table.translate(vpn).unwrap().ppn();
        vpn.step();
        let mut end_va: VirtAddr = vpn.into();
        end_va = end_va.min(VirtAddr::from(end));
        if end_va.page_offset() == 0 {
            v.push(&mut ppn.get_bytes_array()[start_va.page_offset()..]);
        } else {
            v.push(&mut ppn.get_bytes_array()[start_va.page_offset()..end_va.page_offset()]);
        }
        start = end_va.into();
    }
    v
}

/// Load a string from other address spaces into kernel space without an end `\0`.
pub fn translated_str(token: usize, ptr: *const u8) -> String {
    let page_table = PageTable::from_token(token);
    let mut string = String::new();
    let mut va = ptr as usize;
    loop {
        let ch: u8 = *(page_table
            .translate_va(VirtAddr::from(va))
            .unwrap()
            .get_mut());
        if ch == 0 {
            break;
        }
        string.push(ch as char);
        va += 1;
    }
    string
}

pub fn translated_ref<T>(token: usize, ptr: *const T) -> &'static T {
    let page_table = PageTable::from_token(token);
    page_table
        .translate_va(VirtAddr::from(ptr as usize))
        .unwrap()
        .get_ref()
}

pub fn translated_refmut<T>(token: usize, ptr: *mut T) -> &'static mut T {
    let page_table = PageTable::from_token(token);
    let va = ptr as usize;
    page_table
        .translate_va(VirtAddr::from(va))
        .unwrap()
        .get_mut()
}

fn user_range_end(start: usize, len: usize) -> Result<usize, isize> {
    start
        .checked_add(len)
        .filter(|&end| start != 0 && end <= USER_VA_END)
        .ok_or(-14)
}

fn user_page(table: &PageTable, address: usize, required: PTEFlags) -> Result<*mut u8, isize> {
    let va = VirtAddr::from(address);
    let pte = table.translate(va.floor()).ok_or(-14isize)?;
    if !pte.flags().contains(PTEFlags::V | PTEFlags::U | required) {
        return Err(-14);
    }
    let physical = usize::from(PhysAddr::from(pte.ppn())) + va.page_offset();
    Ok(physical as *mut u8)
}

fn page_chunk(address: usize, end: usize) -> usize {
    (PAGE_SIZE - address % PAGE_SIZE).min(end - address)
}

/// Copy bytes from readable user pages without creating references to whole frames.
pub fn try_copy_from_user(token: usize, src: *const u8, dst: &mut [u8]) -> Result<(), isize> {
    if dst.is_empty() {
        return Ok(());
    }
    let start = src as usize;
    let end = user_range_end(start, dst.len())?;
    let table = PageTable::from_token(token);
    let mut address = start;
    while address < end {
        let source = user_page(&table, address, PTEFlags::R)?;
        let len = page_chunk(address, end);
        // The checked leaf maps an owned user frame. dst is a separate kernel buffer.
        unsafe { copy_nonoverlapping(source, dst.as_mut_ptr().add(address - start), len) };
        address += len;
    }
    Ok(())
}

/// Validate the complete output range before writing any bytes.
pub fn try_copy_to_user(token: usize, dst: *mut u8, src: &[u8]) -> Result<(), isize> {
    if src.is_empty() {
        return Ok(());
    }
    let start = dst as usize;
    let end = user_range_end(start, src.len())?;
    let table = PageTable::from_token(token);
    let mut address = start;
    while address < end {
        user_page(&table, address, PTEFlags::R | PTEFlags::W)?;
        address += page_chunk(address, end);
    }
    // No scheduling or address-space mutation occurs between validation and copying.
    address = start;
    while address < end {
        let target = user_page(&table, address, PTEFlags::R | PTEFlags::W)?;
        let len = page_chunk(address, end);
        // The checked leaf maps an owned user frame. src is a separate kernel buffer.
        unsafe { copy_nonoverlapping(src.as_ptr().add(address - start), target, len) };
        address += len;
    }
    Ok(())
}

/// Read a NUL-terminated user string with an explicit maximum length.
pub fn translated_str_checked(
    token: usize,
    ptr: *const u8,
    max_len: usize,
) -> Result<String, isize> {
    if ptr.is_null() {
        return Err(-14);
    }
    let base = ptr as usize;
    let mut bytes = Vec::new();
    for offset in 0..max_len {
        let address = base.checked_add(offset).ok_or(-14isize)?;
        let mut byte = [0u8; 1];
        try_copy_from_user(token, address as *const u8, &mut byte)?;
        if byte[0] == 0 {
            return String::from_utf8(bytes).map_err(|_| -22);
        }
        bytes.try_reserve(1).map_err(|_| -12isize)?;
        bytes.push(byte[0]);
    }
    Err(-36)
}

pub struct UserBuffer {
    pub buffers: Vec<&'static mut [u8]>,
}

impl UserBuffer {
    pub fn new(buffers: Vec<&'static mut [u8]>) -> Self {
        Self { buffers }
    }
    pub fn len(&self) -> usize {
        let mut total: usize = 0;
        for b in self.buffers.iter() {
            total += b.len();
        }
        total
    }
}

impl IntoIterator for UserBuffer {
    type Item = *mut u8;
    type IntoIter = UserBufferIterator;
    fn into_iter(self) -> Self::IntoIter {
        UserBufferIterator {
            buffers: self.buffers,
            current_buffer: 0,
            current_idx: 0,
        }
    }
}

pub struct UserBufferIterator {
    buffers: Vec<&'static mut [u8]>,
    current_buffer: usize,
    current_idx: usize,
}

impl Iterator for UserBufferIterator {
    type Item = *mut u8;
    fn next(&mut self) -> Option<Self::Item> {
        if self.current_buffer >= self.buffers.len() {
            None
        } else {
            let r = &mut self.buffers[self.current_buffer][self.current_idx] as *mut _;
            if self.current_idx + 1 == self.buffers[self.current_buffer].len() {
                self.current_idx = 0;
                self.current_buffer += 1;
            } else {
                self.current_idx += 1;
            }
            Some(r)
        }
    }
}
