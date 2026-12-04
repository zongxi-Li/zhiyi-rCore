use super::{FrameTracker, frame_alloc};
use super::{PTEFlags, PageTable, PageTableEntry};
use super::{PhysAddr, PhysPageNum, VirtAddr, VirtPageNum};
use super::{StepByOne, VPNRange};
use crate::agent::MAX_AGENT_CONTEXT_PAGES;
use crate::config::{MEMORY_END, MMIO, PAGE_SIZE, TRAMPOLINE, USER_STACK_SIZE, USER_VA_END};
use crate::sync::UPIntrFreeCell;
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
}

impl MemorySet {
    fn try_new_bare() -> Result<Self, isize> {
        Ok(Self {
            page_table: PageTable::try_new()?,
            areas: Vec::new(),
        })
    }
    pub fn token(&self) -> usize {
        self.page_table.token()
    }
    pub fn try_insert_framed_area(
        &mut self,
        start_va: VirtAddr,
        end_va: VirtAddr,
        permission: MapPermission,
    ) -> Result<(), isize> {
        self.try_push(
            MapArea::new(start_va, end_va, MapType::Framed, permission),
            None,
        )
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
    pub fn push(&mut self, map_area: MapArea, data: Option<&[u8]>) {
        self.try_push(map_area, data).expect("kernel mapping");
    }

    fn try_push(&mut self, mut map_area: MapArea, data: Option<&[u8]>) -> Result<(), isize> {
        self.areas.try_reserve(1).map_err(|_| -12isize)?;
        map_area.try_map(&mut self.page_table)?;
        if let Some(data) = data {
            map_area.copy_data(&self.page_table, data);
        }
        self.areas.push(map_area);
        Ok(())
    }

    /// The trampoline is shared and is not recorded as an owned area.
    fn try_map_trampoline(&mut self) -> Result<(), isize> {
        self.page_table.try_map(
            VirtAddr::from(TRAMPOLINE).into(),
            PhysAddr::from(linker_symbol_addr!(strampoline)).into(),
            PTEFlags::R | PTEFlags::X,
        )
    }
    /// Without kernel stacks.
    pub fn new_kernel() -> Self {
        let mut memory_set = Self::try_new_bare().expect("kernel page table");
        // map trampoline
        memory_set.try_map_trampoline().expect("kernel trampoline");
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
    pub fn try_from_elf(elf_data: &[u8]) -> Result<(Self, usize, usize), isize> {
        let mut memory_set = Self::try_new_bare()?;
        // map trampoline
        memory_set.try_map_trampoline()?;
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
                memory_set.try_push(
                    map_area,
                    Some(&elf.input[ph.offset() as usize..(ph.offset() + ph.file_size()) as usize]),
                )?;
            }
        }
        let max_end_va: VirtAddr = max_end_vpn.into();
        let mut user_stack_base: usize = max_end_va.into();
        user_stack_base += PAGE_SIZE;
        Ok((
            memory_set,
            user_stack_base,
            elf.header.pt2.entry_point() as usize,
        ))
    }
    /// Map the Agent image, an ELF guard page, the R/W/U context, and a stack guard.
    pub fn from_elf_with_agent_context(
        elf_data: &[u8],
        context_pages: usize,
    ) -> Result<(Self, usize, usize, usize, usize), isize> {
        if !(1..=MAX_AGENT_CONTEXT_PAGES).contains(&context_pages) {
            return Err(-22);
        }
        let image_end = Self::checked_agent_elf(elf_data)?;
        let context_base = image_end + PAGE_SIZE;
        let context_size = context_pages * PAGE_SIZE;
        let context_end = context_base + context_size;
        let stack_base = context_end + PAGE_SIZE;
        // All values above are bounded by the lower Sv39 half plus the small quota.
        if stack_base + USER_STACK_SIZE > USER_VA_END {
            return Err(-8);
        }

        let (mut memory_set, _, entry_point) = Self::try_from_elf(elf_data)?;
        #[cfg(feature = "agent-domain-test")]
        let _fault = crate::agent_domain_test::context_allocation();
        memory_set.try_insert_framed_area(
            context_base.into(),
            context_end.into(),
            MapPermission::R | MapPermission::W | MapPermission::U,
        )?;
        Ok((
            memory_set,
            stack_base,
            entry_point,
            context_base,
            context_size,
        ))
    }

    fn checked_agent_elf(data: &[u8]) -> Result<usize, isize> {
        use xmas_elf::program::{ProgramHeader64, Type};

        // xmas-elf 0.7 reads headers through aligned references and trusts their sizes.
        if data.len() < 64
            || data[..7] != *b"\x7fELF\x02\x01\x01"
            || u16::from_le_bytes(data[16..18].try_into().unwrap()) != 2
            || u16::from_le_bytes(data[18..20].try_into().unwrap()) != 243
            || u32::from_le_bytes(data[20..24].try_into().unwrap()) != 1
            || u16::from_le_bytes(data[52..54].try_into().unwrap()) != 64
            || !data.as_ptr().cast::<ProgramHeader64>().is_aligned()
        {
            return Err(-8);
        }
        let elf = xmas_elf::ElfFile::new(data).map_err(|_| -8isize)?;
        let header = elf.header.pt2;
        let ph_offset = usize::try_from(header.ph_offset()).map_err(|_| -8isize)?;
        let ph_size = header.ph_entry_size() as usize;
        let ph_count = header.ph_count();
        if ph_offset < 64
            || ph_offset % core::mem::align_of::<ProgramHeader64>() != 0
            || ph_size != core::mem::size_of::<ProgramHeader64>()
            || ph_offset
                .checked_add(ph_size * usize::from(ph_count))
                .ok_or(-8isize)?
                > data.len()
        {
            return Err(-8);
        }

        let entry = usize::try_from(header.entry_point()).map_err(|_| -8isize)?;
        let mut has_executable_entry = false;
        let mut load_ranges = Vec::new();
        load_ranges
            .try_reserve(usize::from(ph_count))
            .map_err(|_| -12isize)?;
        for index in 0..ph_count {
            let ph = elf.program_header(index).map_err(|_| -8isize)?;
            match ph.get_type() {
                Ok(Type::Load) => {}
                Ok(Type::Dynamic | Type::Interp) => return Err(-8),
                _ => continue,
            }
            let start = usize::try_from(ph.virtual_addr()).map_err(|_| -8isize)?;
            let size = usize::try_from(ph.mem_size()).map_err(|_| -8isize)?;
            let end = start.checked_add(size).ok_or(-8isize)?;
            let file_end = ph.offset().checked_add(ph.file_size()).ok_or(-8isize)?;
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
                return Err(-8);
            }
            has_executable_entry |= flags.is_execute()
                && entry >= start
                && entry - start < ph.file_size() as usize
                && entry % 2 == 0;
            let page_end = end.next_multiple_of(PAGE_SIZE);
            load_ranges.push((start, page_end));
        }
        if !has_executable_entry {
            return Err(-8);
        }
        load_ranges.sort_unstable();
        if load_ranges.windows(2).any(|pair| pair[0].1 > pair[1].0) {
            return Err(-8);
        }
        load_ranges.last().map(|range| range.1).ok_or(-8)
    }

    pub fn try_clone_user(user_space: &MemorySet) -> Result<MemorySet, isize> {
        let mut memory_set = Self::try_new_bare()?;
        // map trampoline
        memory_set.try_map_trampoline()?;
        // copy data sections/trap_context/user_stack
        for area in user_space.areas.iter() {
            let new_area = MapArea::from_another(area);
            memory_set.try_push(new_area, None)?;
            // copy data from another space
            for vpn in area.vpn_range {
                let src_ppn = user_space.translate(vpn).unwrap().ppn();
                let dst_ppn = memory_set.translate(vpn).unwrap().ppn();
                dst_ppn
                    .get_bytes_array()
                    .copy_from_slice(src_ppn.get_bytes_array());
            }
        }
        Ok(memory_set)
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
    pub fn retire_user_space(&mut self) {
        self.page_table.retire();
        self.areas = Vec::new();
    }
}

pub struct MapArea {
    vpn_range: VPNRange,
    data_frames: Vec<FrameTracker>,
    map_type: MapType,
    map_perm: MapPermission,
}

impl MapArea {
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
            data_frames: Vec::new(),
            map_type,
            map_perm,
        }
    }
    pub fn from_another(another: &MapArea) -> Self {
        Self {
            vpn_range: VPNRange::new(another.vpn_range.get_start(), another.vpn_range.get_end()),
            data_frames: Vec::new(),
            map_type: another.map_type,
            map_perm: another.map_perm,
        }
    }
    fn try_map(&mut self, page_table: &mut PageTable) -> Result<(), isize> {
        if self.map_type == MapType::Framed {
            self.data_frames
                .try_reserve_exact(self.vpn_range.get_end().0 - self.vpn_range.get_start().0)
                .map_err(|_| -12isize)?;
        }
        let flags = PTEFlags::from_bits(self.map_perm.bits).unwrap();
        for vpn in self.vpn_range {
            let result = self.try_map_one(page_table, vpn, flags);
            if let Err(error) = result {
                for mapped in self
                    .vpn_range
                    .into_iter()
                    .take(vpn.0 - self.vpn_range.get_start().0)
                {
                    page_table.unmap(mapped);
                }
                return Err(error);
            }
        }
        Ok(())
    }

    fn try_map_one(
        &mut self,
        page_table: &mut PageTable,
        vpn: VirtPageNum,
        flags: PTEFlags,
    ) -> Result<(), isize> {
        match self.map_type {
            MapType::Identical => page_table.try_map(vpn, PhysPageNum(vpn.0), flags),
            MapType::Framed => {
                let frame = frame_alloc().ok_or(-12isize)?;
                page_table.try_map(vpn, frame.ppn, flags)?;
                self.data_frames.push(frame);
                Ok(())
            }
            MapType::Linear(offset) => {
                let ppn = PhysPageNum((vpn.0 as isize + offset) as usize);
                page_table.try_map(vpn, ppn, flags)
            }
        }
    }

    pub fn unmap(&mut self, page_table: &mut PageTable) {
        for vpn in self.vpn_range {
            page_table.unmap(vpn);
        }
        self.data_frames.clear();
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
