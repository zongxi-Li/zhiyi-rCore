use super::frame_allocator::frames_available;
use super::{FrameTracker, frame_alloc};
use super::{PTEFlags, PageTable, PageTableEntry};
use super::{PhysAddr, PhysPageNum, VirtAddr, VirtPageNum};
use super::{StepByOne, VPNRange};
use crate::p11_stats as stats;
use crate::agent::{AgentRegions, MAX_AGENT_CONTEXT_PAGES, WORKING_CONTEXT_PAGES};
use crate::config::{KERNEL_STACK_SIZE, MEMORY_END, MMIO, PAGE_SIZE, TRAMPOLINE, USER_STACK_SIZE, USER_VA_END};
use crate::sync::UPIntrFreeCell;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::arch::asm;
use lazy_static::*;
use riscv::register::satp;

unsafe extern "C" {
    safe fn stext();
    safe fn etext();
    safe fn srodata();
    safe fn erodata();
    safe fn sdata();
    safe fn edata();
    safe fn sbss_with_stack();
    safe fn ebss();
    safe fn ekernel();
    safe fn strampoline();
}

lazy_static! {
    pub static ref KERNEL_SPACE: Arc<UPIntrFreeCell<MemorySet>> =
        Arc::new(unsafe { UPIntrFreeCell::new(MemorySet::new_kernel()) });
}

pub fn kernel_token() -> usize {
    KERNEL_SPACE.exclusive_access().token()
}

pub struct MemorySet {
    page_table: PageTable,
    areas: Vec<MapArea>,
    pub(crate) view: Option<crate::agent_snapshot::View>,
    #[cfg(feature="collab-metrics")]
    pub(crate) fail_cow_at:usize,
}

impl MemorySet {
    pub fn new_bare() -> Self {
        Self {
            page_table: PageTable::new(),
            areas: Vec::new(),
            view: None,
            #[cfg(feature="collab-metrics")]
            fail_cow_at:0,
        }
    }
    pub fn token(&self) -> usize {
        self.page_table.token()
    }

    pub fn user_range_unmapped(&self, start: usize, end: usize) -> bool {
        if start >= end || end > USER_VA_END { return false; }
        let from = VirtAddr::from(start).floor();
        let to = VirtAddr::from(end).ceil();
        VPNRange::new(from, to).into_iter().all(|vpn| {
            self.page_table.translate(vpn).is_none_or(|pte| !pte.is_valid())
        })
    }
    /// Assume that no conflicts.
    pub fn insert_framed_area(
        &mut self,
        start_va: VirtAddr,
        end_va: VirtAddr,
        permission: MapPermission,
    ) {
        self.push(
            MapArea::new(start_va, end_va, MapType::Framed, permission),
            None,
        );
    }
    pub fn remove_area_with_start_vpn(&mut self, start_vpn: VirtPageNum) {
        if let Some((idx, area)) = self
            .areas
            .iter_mut()
            .enumerate()
            .find(|(_, area)| area.vpn_range.get_start() == start_vpn)
        {
            area.unmap(&mut self.page_table);
            self.areas.remove(idx);
        }
    }
    /// Add a new MapArea into this MemorySet.
    /// Assuming that there are no conflicts in the virtual address
    /// space.
    pub fn push(&mut self, mut map_area: MapArea, data: Option<&[u8]>) {
        map_area.map(&mut self.page_table);
        if let Some(data) = data {
            map_area.copy_data(&self.page_table, data);
        }
        self.areas.push(map_area);
    }
    /// Mention that trampoline is not collected by areas.
    fn map_trampoline(&mut self) {
        self.page_table.map(
            VirtAddr::from(TRAMPOLINE).into(),
            PhysAddr::from(linker_symbol_addr!(strampoline)).into(),
            PTEFlags::R | PTEFlags::X,
        );
    }
    /// Without kernel stacks.
    pub fn new_kernel() -> Self {
        let mut memory_set = Self::new_bare();
        // map trampoline
        memory_set.map_trampoline();
        // map kernel sections
        // println!(".text [{:#x}, {:#x})", stext as usize, etext as usize);
        // println!(".rodata [{:#x}, {:#x})", srodata as usize, erodata as usize);
        // println!(".data [{:#x}, {:#x})", sdata as usize, edata as usize);
        // println!(
        //     ".bss [{:#x}, {:#x})",
        //     sbss_with_stack as usize, ebss as usize
        // );
        // println!("mapping .text section");
        memory_set.push(
            MapArea::new(
                linker_symbol_addr!(stext).into(),
                linker_symbol_addr!(etext).into(),
                MapType::Identical,
                MapPermission::R | MapPermission::X,
            ),
            None,
        );
        // println!("mapping .rodata section");
        memory_set.push(
            MapArea::new(
                linker_symbol_addr!(srodata).into(),
                linker_symbol_addr!(erodata).into(),
                MapType::Identical,
                MapPermission::R,
            ),
            None,
        );
        // println!("mapping .data section");
        memory_set.push(
            MapArea::new(
                linker_symbol_addr!(sdata).into(),
                linker_symbol_addr!(edata).into(),
                MapType::Identical,
                MapPermission::R | MapPermission::W,
            ),
            None,
        );
        // println!("mapping .bss section");
        memory_set.push(
            MapArea::new(
                linker_symbol_addr!(sbss_with_stack).into(),
                linker_symbol_addr!(ebss).into(),
                MapType::Identical,
                MapPermission::R | MapPermission::W,
            ),
            None,
        );
        // println!("mapping physical memory");
        memory_set.push(
            MapArea::new(
                linker_symbol_addr!(ekernel).into(),
                MEMORY_END.into(),
                MapType::Identical,
                MapPermission::R | MapPermission::W,
            ),
            None,
        );
        //println!("mapping memory-mapped registers");
        for pair in MMIO {
            memory_set.push(
                MapArea::new(
                    (*pair).0.into(),
                    ((*pair).0 + (*pair).1).into(),
                    MapType::Identical,
                    MapPermission::R | MapPermission::W,
                ),
                None,
            );
        }
        memory_set
    }
    /// Include sections in elf and trampoline,
    /// also returns user_sp_base and entry point.
    pub fn from_elf(elf_data: &[u8]) -> (Self, usize, usize) {
        let mut memory_set = Self::new_bare();
        // map trampoline
        memory_set.map_trampoline();
        // map program headers of elf, with U flag
        let elf = xmas_elf::ElfFile::new(elf_data).unwrap();
        let elf_header = elf.header;
        let magic = elf_header.pt1.magic;
        assert_eq!(magic, [0x7f, 0x45, 0x4c, 0x46], "invalid elf!");
        let ph_count = elf_header.pt2.ph_count();
        let mut max_end_vpn = VirtPageNum(0);
        for i in 0..ph_count {
            let ph = elf.program_header(i).unwrap();
            if matches!(ph.get_type(), Ok(xmas_elf::program::Type::Load)) {
                let start_va: VirtAddr = (ph.virtual_addr() as usize).into();
                let end_va: VirtAddr = ((ph.virtual_addr() + ph.mem_size()) as usize).into();
                let mut map_perm = MapPermission::U;
                let ph_flags = ph.flags();
                if ph_flags.is_read() {
                    map_perm |= MapPermission::R;
                }
                if ph_flags.is_write() {
                    map_perm |= MapPermission::W;
                }
                if ph_flags.is_execute() {
                    map_perm |= MapPermission::X;
                }
                let map_area = MapArea::new(start_va, end_va, MapType::Framed, map_perm);
                max_end_vpn = max_end_vpn.max(map_area.vpn_range.get_end());
                memory_set.push(
                    map_area,
                    Some(&elf.input[ph.offset() as usize..(ph.offset() + ph.file_size()) as usize]),
                );
            }
        }
        let max_end_va: VirtAddr = max_end_vpn.into();
        let mut user_stack_base: usize = max_end_va.into();
        user_stack_base += PAGE_SIZE;
        (
            memory_set,
            user_stack_base,
            elf.header.pt2.entry_point() as usize,
        )
    }
    /// Map ELF, guard, protected path, guard, working context, guard, then stack.
    pub fn from_elf_with_agent_context(
        elf_data: &[u8],
        context_pages: usize,
    ) -> Result<(Self, usize, usize, AgentRegions), isize> {
        if !(1..=MAX_AGENT_CONTEXT_PAGES).contains(&context_pages) {
            return Err(-22);
        }
        let (image_end, image_frames) = Self::checked_agent_elf(elf_data).ok_or(-8isize)?;
        let context_base = image_end + PAGE_SIZE;
        let context_size = context_pages * PAGE_SIZE;
        let context_end = context_base + context_size;
        let working_base = context_end + PAGE_SIZE;
        let working_size = WORKING_CONTEXT_PAGES * PAGE_SIZE;
        let working_end = working_base + working_size;
        let stack_base = working_end + PAGE_SIZE;
        // All values above are bounded by the lower Sv39 half plus the small quota.
        if stack_base + USER_STACK_SIZE > USER_VA_END {
            return Err(-8);
        }

        // Reserve capacity for the root, trampoline, trap context and both stacks.
        // The single-core kernel does not schedule another task during these mappings.
        let context_frames = Self::mapping_frames(context_base, context_end)
            + Self::mapping_frames(working_base, working_end);
        if frames_available() < image_frames + context_frames + Self::initial_task_frames() {
            return Err(-12);
        }
        let (mut memory_set, _, entry_point) = Self::from_elf(elf_data);
        let mut path = MapArea::new(
            context_base.into(),
            context_end.into(),
            MapType::Framed,
            MapPermission::R | MapPermission::U,
        );
        let mut frames = Vec::new();
        frames
            .try_reserve_exact(context_pages)
            .map_err(|_| -12isize)?;
        path.path = Some(frames);
        memory_set.push(path, None);
        memory_set.insert_framed_area(
            working_base.into(),
            working_end.into(),
            MapPermission::R | MapPermission::W | MapPermission::U,
        );
        Ok((memory_set, stack_base, entry_point, AgentRegions {
            path_base: context_base,
            path_size: context_size,
            working_base,
            working_size,
        }))
    }

    pub fn from_user_elf(elf_data: &[u8]) -> Result<(Self, usize, usize), isize> {
        let (image_end, frames) = Self::checked_agent_elf(elf_data).ok_or(-8isize)?;
        if image_end + PAGE_SIZE + USER_STACK_SIZE > USER_VA_END {
            return Err(-8);
        }
        if frames_available() < frames + Self::initial_task_frames() {
            return Err(-12);
        }
        Ok(Self::from_elf(elf_data))
    }

    fn checked_agent_elf(data: &[u8]) -> Option<(usize, usize)> {
        use xmas_elf::program::{ProgramHeader64, Type};

        // xmas-elf 0.7 reads headers through aligned references and trusts their sizes.
        if data.len() < 64
            || data[..7] != *b"\x7fELF\x02\x01\x01"
            || u16::from_le_bytes(data[16..18].try_into().ok()?) != 2
            || u16::from_le_bytes(data[18..20].try_into().ok()?) != 243
            || u32::from_le_bytes(data[20..24].try_into().ok()?) != 1
            || u16::from_le_bytes(data[52..54].try_into().ok()?) != 64
            || !data.as_ptr().cast::<ProgramHeader64>().is_aligned()
        {
            return None;
        }
        let elf = xmas_elf::ElfFile::new(data).ok()?;
        let header = elf.header.pt2;
        let ph_offset = usize::try_from(header.ph_offset()).ok()?;
        let ph_size = header.ph_entry_size() as usize;
        let ph_count = header.ph_count();
        if ph_offset < 64
            || ph_offset % core::mem::align_of::<ProgramHeader64>() != 0
            || ph_size != core::mem::size_of::<ProgramHeader64>()
            || ph_offset.checked_add(ph_size * usize::from(ph_count))? > data.len()
        {
            return None;
        }

        let entry = usize::try_from(header.entry_point()).ok()?;
        let mut has_executable_entry = false;
        let mut load_ranges = Vec::new();
        let mut frames = 0;
        for index in 0..ph_count {
            let ph = elf.program_header(index).ok()?;
            match ph.get_type() {
                Ok(Type::Load) => {}
                Ok(Type::Dynamic | Type::Interp) => return None,
                _ => continue,
            }
            let start = usize::try_from(ph.virtual_addr()).ok()?;
            let size = usize::try_from(ph.mem_size()).ok()?;
            let end = start.checked_add(size)?;
            let file_end = ph.offset().checked_add(ph.file_size())?;
            let flags = ph.flags();
            if start == 0
                || start % PAGE_SIZE != 0
                || size == 0
                || end > USER_VA_END
                || ph.file_size() > ph.mem_size()
                || file_end > data.len() as u64
                || flags.is_write() && !flags.is_read()
                || !(flags.is_read() || flags.is_execute())
            {
                return None;
            }
            has_executable_entry |= flags.is_execute()
                && entry >= start
                && entry - start < ph.file_size() as usize
                && entry % 2 == 0;
            let page_end = end.next_multiple_of(PAGE_SIZE);
            load_ranges.push((start, page_end));
            frames += Self::mapping_frames(start, page_end);
        }
        if !has_executable_entry {
            return None;
        }
        load_ranges.sort_unstable();
        if load_ranges.windows(2).any(|pair| pair[0].1 > pair[1].0) {
            return None;
        }
        Some((load_ranges.last()?.1, frames))
    }

    // Upper bound when separate areas share intermediate page tables.
    fn mapping_frames(start: usize, end: usize) -> usize {
        let last = end - 1;
        (end - start) / PAGE_SIZE
            + ((last >> 21) - (start >> 21) + 1)
            + ((last >> 30) - (start >> 30) + 1)
    }

    fn initial_task_frames() -> usize {
        let root_trampoline_and_trap = 1 + 2 + 3;
        root_trampoline_and_trap + 3 * (USER_STACK_SIZE + KERNEL_STACK_SIZE) / PAGE_SIZE
    }

    pub fn can_clone_agent(&self) -> bool {
        let area_frames: usize = self
            .areas
            .iter()
            .map(|area| {
                // Work in page indices so the upper-half trap context does not overflow.
                let start = area.vpn_range.get_start().0 * PAGE_SIZE;
                let end = area.vpn_range.get_end().0 * PAGE_SIZE;
                Self::mapping_frames(start, end) - area.shared_count()
            })
            .sum();
        frames_available() >= area_frames + Self::initial_task_frames()
    }

    pub fn from_existed_user(user_space: &MemorySet, snapshot: Option<&crate::agent_snapshot::Snapshot>) -> MemorySet {
        let mut memory_set = Self::new_bare();
        // map trampoline
        memory_set.map_trampoline();
        // copy data sections/trap_context/user_stack
        for area in user_space.areas.iter() {
            let mut new_area = MapArea::from_another(area);
            if let Some(frames) = &area.path {
                if cfg!(feature = "path-cow") {
                    let frames = snapshot.map_or(frames, |s| &s.frames);
                    for (vpn, frame) in area.vpn_range.into_iter().zip(frames) {
                        memory_set
                            .page_table
                            .map(vpn, frame.ppn, PTEFlags::U | PTEFlags::R);
                    }
                    new_area.path = Some(frames.clone());
                    memory_set.areas.push(new_area);
                    stats::add(stats::FORK_SHARED_PAGES, frames.len() as u64);
                    continue;
                }
                new_area.path = Some(Vec::with_capacity(frames.len()));
            }
            // Only private framed pages qualify. Context paths keep the
            // snapshot/COW rules above and their original ownership model.
            #[cfg(feature = "fork-direct-copy")]
            if area.map_type == MapType::Framed && area.path.is_none() {
                let flags = PTEFlags::from_bits(area.map_perm.bits).unwrap();
                for vpn in area.vpn_range {
                    let src = user_space.translate(vpn).unwrap().ppn();
                    let frame = super::frame_allocator::frame_copy(src).unwrap();
                    memory_set.page_table.map(vpn, frame.ppn, flags);
                    new_area.data_frames.insert(vpn, frame);
                    stats::add(stats::FORK_COPY_BYTES, PAGE_SIZE as u64);
                }
                memory_set.areas.push(new_area);
                continue;
            }
            memory_set.push(new_area, None);
            // copy data from another space
            for vpn in area.vpn_range {
                let src_ppn = user_space.translate(vpn).unwrap().ppn();
                let dst_ppn = memory_set.translate(vpn).unwrap().ppn();
                dst_ppn
                    .get_bytes_array()
                    .copy_from_slice(src_ppn.get_bytes_array());
                stats::add(stats::FORK_COPY_BYTES, PAGE_SIZE as u64);
            }
        }
        memory_set
    }
    pub fn activate(&self) {
        let satp = self.page_table.token();
        unsafe {
            satp::write(satp::Satp::from_bits(satp));
            asm!("sfence.vma");
        }
    }
    pub fn translate(&self, vpn: VirtPageNum) -> Option<PageTableEntry> {
        self.page_table.translate(vpn)
    }
    /// Resolve one page of the current process's kernel-managed, user-read-only Context.
    pub(crate) fn agent_context_page(&self, address: usize) -> Result<*mut u8, isize> {
        self.page_table.agent_context_page(address)
    }

    /// Validate and stage every replacement before changing a single leaf.
    /// Context writes originate from the kernel, never a user store fault.
    pub(crate) fn private_path(&mut self, base: usize, mask: u16) -> Result<(), isize> {
        if !cfg!(feature = "path-cow") || mask == 0 {
            return Ok(());
        }
        let first = base / PAGE_SIZE;
        let frames = self
            .areas
            .iter_mut()
            .find(|a| a.vpn_range.get_start().0 == first)
            .and_then(|a| a.path.as_mut())
            .ok_or(-14isize)?;
        let mut staged: [Option<Arc<FrameTracker>>; MAX_AGENT_CONTEXT_PAGES] =
            [const { None }; MAX_AGENT_CONTEXT_PAGES];
        for (i, slot) in staged.iter_mut().enumerate() {
            if mask & (1 << i) == 0 {
                continue;
            }
            let old = frames.get(i).ok_or(-14isize)?;
            if Arc::strong_count(old) == 1 {
                continue;
            }
            let src = self.page_table.agent_context_page(base + i * PAGE_SIZE)?;
            if src as usize != old.ppn.0 * PAGE_SIZE {
                return Err(-14);
            }
            #[cfg(feature = "collab-metrics")]
            if self.fail_cow_at > 0 {
                self.fail_cow_at -= 1;
                if self.fail_cow_at == 0 {
                    return Err(-12);
                }
            }
            let frame = frame_alloc().ok_or(-12isize)?;
            // The source frame is pinned by this mapping. The new frame has no aliases.
            unsafe {
                core::ptr::copy_nonoverlapping(
                    src,
                    frame.ppn.get_bytes_array().as_mut_ptr(),
                    PAGE_SIZE,
                );
            }
            *slot = Some(Arc::new(frame));
        }
        for (i, slot) in staged.into_iter().enumerate() {
            if let Some(frame) = slot {
                let vpn = VirtPageNum(first + i);
                self.page_table.unmap(vpn);
                self.page_table
                    .map(vpn, frame.ppn, PTEFlags::R | PTEFlags::U);
                unsafe {
                    asm!("sfence.vma {}, zero",in(reg) base+i*PAGE_SIZE);
                }
                frames[i] = frame;
                stats::inc(stats::COW_SPLITS);
                stats::add(stats::COW_BYTES, PAGE_SIZE as u64);
            }
        }
        Ok(())
    }

    pub(crate) fn collect_path_frames(&self, out: &mut Vec<usize>) {
        for frame in self.areas.iter().filter_map(|a| a.path.as_ref()).flatten() {
            out.push(frame.ppn.0);
        }
    }

    pub(crate) fn shared_path_pages(&self) -> usize {
        self.areas
            .iter()
            .filter_map(|a| a.path.as_ref())
            .flatten()
            .filter(|f| Arc::strong_count(f) > 1)
            .count()
    }

    pub(crate) fn snapshot_frames(&self) -> Result<Vec<Arc<FrameTracker>>, isize> {
        let source = self
            .areas
            .iter()
            .find_map(|a| a.path.as_ref())
            .ok_or(-13isize)?;
        let mut frames = Vec::new();
        frames
            .try_reserve_exact(source.len())
            .map_err(|_| -12isize)?;
        frames.extend(source.iter().cloned());
        Ok(frames)
    }
    // A foreign view is deliberately outside areas: ordinary fork must not
    // duplicate grants, even when the child has the same Domain.
    pub(crate) fn attach_view(&mut self, view: crate::agent_snapshot::View) -> Result<(), isize> {
        use crate::agent_snapshot::BASE;
        if self.view.is_some() {
            return Err(-16);
        }
        let end = BASE + view.source.frames.len() * PAGE_SIZE;
        if !self.user_range_unmapped(BASE - PAGE_SIZE, end + PAGE_SIZE) {
            return Err(-17);
        }
        // At most two intermediate tables for this single aligned 2 MiB range.
        if frames_available() < 2 {
            return Err(-12);
        }
        for (i, frame) in view.source.frames.iter().enumerate() {
            self.page_table.map(
                VirtPageNum(BASE / PAGE_SIZE + i),
                frame.ppn,
                PTEFlags::R | PTEFlags::U,
            );
        }
        self.view = Some(view);
        unsafe {
            asm!("sfence.vma");
        }
        Ok(())
    }
    pub(crate) fn detach_view(&mut self) -> bool {
        let Some(view) = self.view.take() else {
            return false;
        };
        for i in 0..view.source.frames.len() {
            self.page_table
                .unmap(VirtPageNum(crate::agent_snapshot::BASE / PAGE_SIZE + i));
        }
        unsafe {
            asm!("sfence.vma");
        }
        true
    }

    pub fn recycle_data_pages(&mut self) {
        self.detach_view();
        for area in &mut self.areas {
            area.unmap(&mut self.page_table);
        }
        self.areas.clear();
    }
}

pub struct MapArea {
    vpn_range: VPNRange,
    path: Option<Vec<Arc<FrameTracker>>>,
    data_frames: BTreeMap<VirtPageNum, FrameTracker>,
    map_type: MapType,
    map_perm: MapPermission,
}

impl MapArea {
    fn shared_count(&self) -> usize {
        if cfg!(feature = "path-cow") {
            self.path.as_ref().map_or(0, Vec::len)
        } else {
            0
        }
    }

    pub fn new(
        start_va: VirtAddr,
        end_va: VirtAddr,
        map_type: MapType,
        map_perm: MapPermission,
    ) -> Self {
        let start_vpn: VirtPageNum = start_va.floor();
        let end_vpn: VirtPageNum = end_va.ceil();
        Self {
            vpn_range: VPNRange::new(start_vpn, end_vpn),
            path: None,
            data_frames: BTreeMap::new(),
            map_type,
            map_perm,
        }
    }
    pub fn from_another(another: &MapArea) -> Self {
        Self {
            vpn_range: VPNRange::new(another.vpn_range.get_start(), another.vpn_range.get_end()),
            path: None,
            data_frames: BTreeMap::new(),
            map_type: another.map_type,
            map_perm: another.map_perm,
        }
    }
    pub fn map_one(&mut self, page_table: &mut PageTable, vpn: VirtPageNum) {
        let ppn: PhysPageNum;
        match self.map_type {
            MapType::Identical => {
                ppn = PhysPageNum(vpn.0);
            }
            MapType::Framed => {
                let frame = frame_alloc().unwrap();
                ppn = frame.ppn;
                if let Some(path) = self.path.as_mut() {
                    path.push(Arc::new(frame));
                } else {
                    self.data_frames.insert(vpn, frame);
                }
            }
            MapType::Linear(pn_offset) => {
                // check for sv39
                assert!(vpn.0 < (1usize << 27));
                ppn = PhysPageNum((vpn.0 as isize + pn_offset) as usize);
            }
        }
        let pte_flags = PTEFlags::from_bits(self.map_perm.bits).unwrap();
        page_table.map(vpn, ppn, pte_flags);
    }
    pub fn unmap_one(&mut self, page_table: &mut PageTable, vpn: VirtPageNum) {
        if self.map_type == MapType::Framed {
            self.data_frames.remove(&vpn);
        }
        page_table.unmap(vpn);
    }
    pub fn map(&mut self, page_table: &mut PageTable) {
        for vpn in self.vpn_range {
            self.map_one(page_table, vpn);
        }
    }
    pub fn unmap(&mut self, page_table: &mut PageTable) {
        for vpn in self.vpn_range {
            self.unmap_one(page_table, vpn);
        }
    }
    /// data: start-aligned but maybe with shorter length
    /// assume that all frames were cleared before
    pub fn copy_data(&mut self, page_table: &PageTable, data: &[u8]) {
        assert_eq!(self.map_type, MapType::Framed);
        let mut start: usize = 0;
        let mut current_vpn = self.vpn_range.get_start();
        let len = data.len();
        loop {
            let src = &data[start..len.min(start + PAGE_SIZE)];
            let dst = &mut page_table
                .translate(current_vpn)
                .unwrap()
                .ppn()
                .get_bytes_array()[..src.len()];
            dst.copy_from_slice(src);
            start += PAGE_SIZE;
            if start >= len {
                break;
            }
            current_vpn.step();
        }
    }
}

#[derive(Copy, Clone, PartialEq, Debug)]
pub enum MapType {
    Identical,
    Framed,
    /// offset of page num
    Linear(isize),
}

bitflags! {
    pub struct MapPermission: u8 {
        const R = 1 << 1;
        const W = 1 << 2;
        const X = 1 << 3;
        const U = 1 << 4;
    }
}

#[allow(unused)]
pub fn remap_test() {
    let mut kernel_space = KERNEL_SPACE.exclusive_access();
    let mid_text: VirtAddr = ((linker_symbol_addr!(stext) + linker_symbol_addr!(etext)) / 2).into();
    let mid_rodata: VirtAddr =
        ((linker_symbol_addr!(srodata) + linker_symbol_addr!(erodata)) / 2).into();
    let mid_data: VirtAddr = ((linker_symbol_addr!(sdata) + linker_symbol_addr!(edata)) / 2).into();
    assert!(
        !kernel_space
            .page_table
            .translate(mid_text.floor())
            .unwrap()
            .writable(),
    );
    assert!(
        !kernel_space
            .page_table
            .translate(mid_rodata.floor())
            .unwrap()
            .writable(),
    );
    assert!(
        !kernel_space
            .page_table
            .translate(mid_data.floor())
            .unwrap()
            .executable(),
    );
    println!("remap_test passed!");
}
