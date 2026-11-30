use core::sync::atomic::AtomicU64;

use lazyinit::LazyInit;
use spin::Mutex;
use x86_64::{PhysAddr, VirtAddr, registers::control::Cr3, structures::paging::{FrameAllocator, FrameDeallocator, Mapper, OffsetPageTable, Page, PageSize, PageTable, PageTableFlags, PhysFrame, Size4KiB, mapper::{MapToError, MappedFrame, TranslateResult, UnmapError}}};

use crate::{errno::KernelErrors, memory::{HHDM_OFFSET, PAGE_SIZE, mmap::MmapProt, mmio::map_mmio_region, pmm::{self, PhysAllocator}, vmm::phys_to_virt}, vfs::file::VfsFile};

pub static KERNEL_MAPPER: Mutex<LazyInit<OffsetPageTable<'static>>> = Mutex::new(LazyInit::new());
/// Physical address of the kernel's active PML4 (restore during syscalls from user CR3).
pub static KERNEL_PML4: AtomicU64 = AtomicU64::new(0);

pub fn init() {
	let mut allocator = pmm::KERNEL_FRAME_ALLOCATOR.lock();
	let (mapper, pml4_frame) = new_page_table(&mut *allocator);
	KERNEL_MAPPER.lock().call_once(|| {
		mapper
	});
	unsafe { switch_pml4(pml4_frame) };
	KERNEL_PML4.store(pml4_frame.start_address().as_u64(), core::sync::atomic::Ordering::Release);
}

pub fn new_page_table(frame_allocator: &mut impl FrameAllocator<Size4KiB>) -> (OffsetPageTable<'static>, PhysFrame<Size4KiB>) {
	let hhdm_offset = HHDM_OFFSET.lock().expect("HHDM_OFFSET not set");
	let hhdm_virt = VirtAddr::new(hhdm_offset);

	let new_pml4_frame: PhysFrame<Size4KiB> = frame_allocator
		.allocate_frame()
		.expect("failed allocating new frame\n");

	let new_pml4_virt = hhdm_virt + new_pml4_frame.start_address().as_u64();
	let new_pml4 = unsafe { &mut *new_pml4_virt.as_mut_ptr::<PageTable>() };
	new_pml4.zero();

	let (current_pml4_frame, _) = Cr3::read();
	let current_pml4_virt = hhdm_virt + current_pml4_frame.start_address().as_u64();
	let current_pml4 = unsafe { &*current_pml4_virt.as_mut_ptr::<PageTable>() };

	for i in 256..512 {
		if !current_pml4[i].is_unused() {
			new_pml4[i] = current_pml4[i].clone()
		}
	}

	let mapper = unsafe { OffsetPageTable::new(new_pml4, hhdm_virt) };
	(mapper, new_pml4_frame)
}

pub fn free_page_table(
	cr3: u64,
	frame_allocator: &mut (impl FrameAllocator<Size4KiB> + FrameDeallocator<Size4KiB>),
) {
	let pml4_phys = PhysFrame::containing_address(PhysAddr::new(cr3));
	let pml4_virt = phys_to_virt(pml4_phys.start_address());
	let pml4: &PageTable = unsafe { &*pml4_virt.as_ptr() };
	for pml4_idx in 0..256 {
		let pte = &pml4[pml4_idx];
		if pte.is_unused() || pte.flags().contains(PageTableFlags::HUGE_PAGE) {
			continue;
		}
		let Ok(pdpt_frame) = pte.frame() else {
			continue;
		};
		let pdpt_virt = phys_to_virt(pdpt_frame.start_address());
		let pdpt: &PageTable = unsafe { &*pdpt_virt.as_ptr() };
		free_user_subtree(pdpt, 3, frame_allocator);
		unsafe {
			frame_allocator.deallocate_frame(pdpt_frame);
		}
	}
	unsafe {
		frame_allocator.deallocate_frame(pml4_phys);
	}
}

fn free_user_subtree(
	table: &PageTable,
	level: u32,
	frame_allocator: &mut (impl FrameAllocator<Size4KiB> + FrameDeallocator<Size4KiB>),
) {
	for i in 0..512 {
		let pte = &table[i];

		if pte.is_unused() 
			|| !pte.flags().contains(PageTableFlags::PRESENT)
			|| pte.flags().contains(PageTableFlags::HUGE_PAGE)
		{
			continue;
		}
		if level > 1 {
			let Ok(sub_frame) = pte.frame() else {
				continue;
			};
			let sub_virt = phys_to_virt(sub_frame.start_address());
			let sub: &PageTable = unsafe { &*sub_virt.as_ptr() };
			free_user_subtree(sub, level - 1, frame_allocator);
			unsafe {
				frame_allocator.deallocate_frame(sub_frame);
			}
		} else if pte.flags().contains(PageTableFlags::USER_ACCESSIBLE) {
			if let Ok(leaf) = pte.frame() {
				unsafe {
					frame_allocator.deallocate_frame(leaf);
				}
			}
		}
	}
}

pub unsafe fn get_active_pml4() -> &'static mut PageTable {
	let (pml4_phys, _) = Cr3::read();
	let pml4_virt = phys_to_virt(pml4_phys.start_address());
	unsafe { &mut *pml4_virt.as_mut_ptr() }
}

pub fn get_active_pml4_addr() -> VirtAddr {
	let (pml4_phys, _) = Cr3::read();
	let pml4_virt = phys_to_virt(pml4_phys.start_address());
	pml4_virt
}

pub fn is_active_pml4(pml4_virt: VirtAddr) -> bool {
	let (current_pml4_phys, _) = Cr3::read();
	let current_pml4_virt = phys_to_virt(current_pml4_phys.start_address());
	current_pml4_virt == pml4_virt
}

pub unsafe fn switch_pml4(pml4_phys: PhysFrame<Size4KiB>) {
	let (_, flags) = Cr3::read();
	unsafe { Cr3::write(pml4_phys, flags) };
}

pub unsafe fn map_phys_page(
	page: Page<Size4KiB>,
	frame: PhysFrame<Size4KiB>,
	flags: PageTableFlags,
	frame_allocator: &mut impl FrameAllocator<Size4KiB>
) -> Result<(), MapToError<Size4KiB>>{
	let pml4 = unsafe { get_active_pml4() };
	let hhdm_offset = HHDM_OFFSET.lock().expect("HHDM_OFFSET not set\n");
	let mut mapper = unsafe { OffsetPageTable::new(pml4, VirtAddr::new(hhdm_offset)) };
	let result = unsafe { mapper.map_to(page, frame, flags, frame_allocator) };
	result?.flush();
	Ok(())
}

pub unsafe fn unmap_phys_page(page: Page<Size4KiB>) -> Result<Option<u64>, UnmapError> {
	let page_start=  page.start_address();
	let pml4 =  unsafe { get_active_pml4() };
	let hhdm_offset = HHDM_OFFSET.lock().expect("HHDM_OFFSET not set\n");
	let mut mapper = unsafe { OffsetPageTable::new(pml4, VirtAddr::new(hhdm_offset)) };
	let page = Page::<Size4KiB>::containing_address(page_start);
	match mapper.unmap(page) {
		Ok((frame, flush)) => {
			flush.flush();
			Ok(Some(frame.start_address().as_u64()))
		}
		Err(UnmapError::PageNotMapped) => Ok(None),
		Err(err) => Err(err),
	}
}


pub unsafe fn unmap_phys_page_in_pml4(pml4_virt: VirtAddr, page: Page<Size4KiB>) -> Result<Option<PhysAddr>, UnmapError> {
	let hhdm_offset = HHDM_OFFSET.lock().expect("HHDM_OFFSET not set\n");
	let pml4: &mut PageTable = unsafe { &mut *pml4_virt.as_mut_ptr() };
	let mut mapper = unsafe { OffsetPageTable::new(pml4, VirtAddr::new(hhdm_offset)) };
	let is_active= is_active_pml4(pml4_virt);

	match mapper.unmap(page) {
		Ok((frame, flush)) => {
			if is_active {
				flush.flush();
			} else {
				core::mem::forget(flush);
			}
			Ok(Some(frame.start_address()))
		},
		Err(UnmapError::PageNotMapped) => Ok(None),
		Err(err) => Err(err),
	}
}

/// Replace the flags of an already-mapped page.
pub unsafe fn set_page_flags(page: Page<Size4KiB>, flags: PageTableFlags) -> Result<(), ()> {
	let pml4 = unsafe { get_active_pml4() };
	let hhdm_offset = HHDM_OFFSET.lock().expect("HHDM_OFFSET not set\n");
	let mut mapper = unsafe { OffsetPageTable::new(pml4, VirtAddr::new(hhdm_offset)) };
	unsafe {
		mapper
			.update_flags(page, flags)
			.map_err(|_| ())?
			.flush();
	}
	Ok(())
}

/// OR permission bits into an already-mapped user page (ELF segment overlap).
pub unsafe fn or_page_flags(page: Page<Size4KiB>, add: PageTableFlags) -> Result<(), ()> {
	use x86_64::structures::paging::{Translate, mapper::TranslateResult};

	let pml4 = unsafe { get_active_pml4() };
	let hhdm_offset = HHDM_OFFSET.lock().expect("HHDM_OFFSET not set\n");
	let mut mapper = unsafe { OffsetPageTable::new(pml4, VirtAddr::new(hhdm_offset)) };
	let TranslateResult::Mapped { flags: old_flags, .. } =
		mapper.translate(page.start_address())
	else {
		return Err(());
	};
	// Keep present; allow WRITABLE if either mapping needs it; drop NX if either needs exec.
	let mut new_flags = old_flags | (add & PageTableFlags::WRITABLE);
	if !add.contains(PageTableFlags::NO_EXECUTE) {
		new_flags.remove(PageTableFlags::NO_EXECUTE);
	}
	if add.contains(PageTableFlags::USER_ACCESSIBLE) {
		new_flags.insert(PageTableFlags::USER_ACCESSIBLE);
	}
	unsafe {
		mapper
			.update_flags(page, new_flags)
			.map_err(|_| ())?
			.flush();
	}
	Ok(())
}

pub unsafe fn map_mmio(
	frame: PhysFrame<Size4KiB>,
) -> VirtAddr {
	map_mmio_region(frame.start_address().as_u64(), 1).unwrap_or_else(|| {
		panic!("Failed to map mmio region")
	})
}

pub fn duplicate_user_address_space(parent_cr3: u64) -> Result<u64, KernelErrors> {

	let mut allocator = pmm::KERNEL_FRAME_ALLOCATOR.lock();

	let (_, child_pml4_frame) = new_page_table(&mut *allocator);

	let parent_pml4 = unsafe { &*phys_to_virt(PhysAddr::new(parent_cr3)).as_ptr::<PageTable>() };
	let child_pml4 = unsafe { &mut *phys_to_virt(child_pml4_frame.start_address()).as_mut_ptr::<PageTable>()};

	for pml4_idx in 0..256 {
		let parent_pte = &parent_pml4[pml4_idx];
		if parent_pte.is_unused() { continue; }
		if parent_pte.flags().contains(PageTableFlags::HUGE_PAGE) {
			return Err(KernelErrors::EINVAL);
		}
		
		let child_pdpt_frame = allocator.allocate_frame().ok_or(KernelErrors::ENOMEM)?;
		let child_pdpt_virt = phys_to_virt(child_pdpt_frame.start_address());
		let child_pdpt: &mut PageTable = unsafe { &mut *child_pdpt_virt.as_mut_ptr()};

		child_pdpt.zero();
		child_pml4[pml4_idx].set_flags(parent_pte.flags());
		child_pml4[pml4_idx]
			.set_frame(child_pdpt_frame, parent_pte.flags());
		
		let parent_pdpt_frame = parent_pte.frame().map_err(|_| KernelErrors::ENOMEM)?;
		let parent_pdpt_virt = phys_to_virt(parent_pdpt_frame.start_address());
		let parent_pdpt: &PageTable = unsafe { &*parent_pdpt_virt.as_ptr() };

		copy_subtree(parent_pdpt, child_pdpt, 3, &mut *allocator)?;
	}

	return Ok(child_pml4_frame.start_address().as_u64());
}

fn copy_subtree(parent_table: &PageTable, child_table: &mut PageTable, level:u32, frame_allocator: &mut PhysAllocator) -> Result<(), KernelErrors>{
	for i in 0..512 {
		let parent_pte = &parent_table[i];
		if parent_pte.is_unused() { continue; }
		if parent_pte.flags().contains(PageTableFlags::HUGE_PAGE) { return Err(KernelErrors::EINVAL);}
		if level > 1 {
			let parent_subtable_frame = parent_pte.frame().map_err(|_| KernelErrors::ENOMEM)?;
			let parent_subtable_virt = phys_to_virt(parent_subtable_frame.start_address());
			let parent_subtable: &PageTable =
				unsafe { &*parent_subtable_virt.as_ptr() };
			let child_subtable_frame = frame_allocator.allocate_frame().ok_or(KernelErrors::ENOMEM)?;
			let child_subtable_virt = phys_to_virt(child_subtable_frame.start_address());
			let child_subtable: &mut PageTable = 
				unsafe { &mut *child_subtable_virt.as_mut_ptr() };

			child_subtable.zero();

			child_table[i].set_frame(child_subtable_frame, parent_pte.flags());
			copy_subtree(parent_subtable, child_subtable, level-1, frame_allocator)?;
		} else {
			let leaf_flags = parent_pte.flags();
			if !leaf_flags.contains(PageTableFlags::USER_ACCESSIBLE) {
				continue;
			}
			let parent_leaf_frame = parent_pte.frame().map_err(|_| KernelErrors::ENOMEM)?;
			let child_leaf_frame = frame_allocator.allocate_frame().ok_or(KernelErrors::ENOMEM)?;

			let src = phys_to_virt(parent_leaf_frame.start_address()).as_mut_ptr::<u8>();
			let dst = phys_to_virt(child_leaf_frame.start_address()).as_mut_ptr::<u8>();
			unsafe {
				core::ptr::copy_nonoverlapping(src, dst, PAGE_SIZE);
			}
			child_table[i].set_frame(child_leaf_frame, leaf_flags);
		}
	}

	Ok(())
}

pub fn zero_phys_frame<S>(frame: PhysFrame<S>)
where 
	S: PageSize
{

	let virt: VirtAddr = phys_to_virt(frame.start_address());
	unsafe {
		core::ptr::write_bytes(virt.as_mut_ptr::<u8>(), 0, S::SIZE as usize);
	}
}


#[inline]
unsafe fn page_table_ref<'a> (table_phys: PhysAddr) -> &'a PageTable {
	let virt = phys_to_virt(table_phys);
	unsafe { &*virt.as_ptr::<PageTable>() }
}

#[inline]
unsafe fn page_table_mut<'a> (table_phys: PhysAddr) -> &'a mut PageTable {
	let virt = phys_to_virt(table_phys);
	unsafe { &mut *virt.as_mut_ptr::<PageTable>() }
}

pub fn translate_in_pml4(pml4_phys: PhysAddr, page: Page<Size4KiB>) -> Result<TranslateResult, PageWalkError> {
	let addr = page.start_address();

	unsafe {
		let pml4 = page_table_mut(pml4_phys);
		let p4e = &mut pml4[addr.p4_index()];
		if !p4e.flags().contains(PageTableFlags::PRESENT) {
			return Ok(TranslateResult::NotMapped);
		}
		let pdpt = page_table_ref(p4e.addr());
		let p3e = &pdpt[addr.p3_index()];
		if !p3e.flags().contains(PageTableFlags::PRESENT) {
			return Ok(TranslateResult::NotMapped);
		}
		if p3e.flags().contains(PageTableFlags::HUGE_PAGE) {
			return Err(PageWalkError::HugePageUnsupported);
		}

		let pd = page_table_ref(p3e.addr());
		let p2e = &pd[addr.p2_index()];
		if !p2e.flags().contains(PageTableFlags::PRESENT) {
			return Ok(TranslateResult::NotMapped);
		}
		if p2e.flags().contains(PageTableFlags::HUGE_PAGE) {
			return Err(PageWalkError::HugePageUnsupported);
		}

		let pt = page_table_ref(p2e.addr());
		let p1e = &pt[addr.p1_index()];
		if !p1e.flags().contains(PageTableFlags::PRESENT) {
			return Ok(TranslateResult::NotMapped);
		}

		let frame = PhysFrame::<Size4KiB>::from_start_address(p1e.addr())
			.map_err(|_| PageWalkError::FrameAddressError)?;
		Ok(TranslateResult::Mapped {
			frame:MappedFrame::Size4KiB(frame),
			offset: 0,
			flags: p1e.flags()
		})
	}
}

pub unsafe fn map_in_pml4<F> (
	pml4_phys: PhysAddr,
	page: Page<Size4KiB>,
	frame: PhysFrame<Size4KiB>,
	flags: PageTableFlags,
	alloc_zeroed_frame: &mut F,
) -> Result<(), PageWalkError>
where
	F: FnMut() -> Option<PhysFrame<Size4KiB>>,
{
	let addr = page.start_address();
	let is_user = flags.contains(PageTableFlags::USER_ACCESSIBLE);

	let mut parent_flags = PageTableFlags::PRESENT | PageTableFlags::WRITABLE;
    if is_user {
        parent_flags |= PageTableFlags::USER_ACCESSIBLE;
    }

    let pml4 = unsafe { page_table_mut(pml4_phys) };
    let p4e = &mut pml4[addr.p4_index()];
    let pdpt_phys = unsafe { ensure_next_table(p4e, parent_flags, is_user, alloc_zeroed_frame) }?;

    let pdpt = unsafe { page_table_mut(pdpt_phys) };
    let p3e = &mut pdpt[addr.p3_index()];
    if p3e.flags().contains(PageTableFlags::HUGE_PAGE) {
        return Err(PageWalkError::HugePageUnsupported);
    }
    let pd_phys = unsafe { ensure_next_table(p3e, parent_flags, is_user, alloc_zeroed_frame) }?;

    let pd = unsafe { page_table_mut(pd_phys) };
    let p2e = &mut pd[addr.p2_index()];
    if p2e.flags().contains(PageTableFlags::HUGE_PAGE) {
        return Err(PageWalkError::HugePageUnsupported);
    }
    let pt_phys = unsafe { ensure_next_table(p2e, parent_flags, is_user, alloc_zeroed_frame) }?;

    let pt = unsafe { page_table_mut(pt_phys) };
    pt[addr.p1_index()].set_addr(frame.start_address(), flags | PageTableFlags::PRESENT);

	Ok(())
}

unsafe fn ensure_next_table<F>(
	entry: &mut x86_64::structures::paging::page_table::PageTableEntry,
	new_table_flags: PageTableFlags,
	is_user: bool,
	alloc_zeroed_frame: &mut F,
) -> Result<PhysAddr, PageWalkError>
where
	F: FnMut() -> Option<PhysFrame<Size4KiB>>,
{
	if entry.flags().contains(PageTableFlags::PRESENT) {
		if entry.flags().contains(PageTableFlags::HUGE_PAGE) {
			return Err(PageWalkError::HugePageUnsupported);
		}
		let mut updated_flags = entry.flags();
		if is_user {
			updated_flags |= PageTableFlags::USER_ACCESSIBLE;
		}
		entry.set_addr(entry.addr(), updated_flags);
		Ok(entry.addr())
	} else {
		let next_frame = alloc_zeroed_frame().ok_or(PageWalkError::FrameAddressError)?;
		zero_phys_frame(next_frame);
		entry.set_addr(next_frame.start_address(), new_table_flags);
		Ok(next_frame.start_address())
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageWalkError {
    HhdmNotSet,
    HugePageUnsupported,
    FrameAddressError,
}


pub fn prot_to_page_flags(prot: MmapProt) -> PageTableFlags {
	let mut f = PageTableFlags::PRESENT | PageTableFlags::USER_ACCESSIBLE;
	if prot.contains(MmapProt::PROT_WRITE) {
		f |= PageTableFlags::WRITABLE;
	}
	if !prot.contains(MmapProt::PROT_EXEC) {
		f |= PageTableFlags::NO_EXECUTE;
	}
	f
}

pub unsafe fn set_page_flags_in_pml4(
	pml4_phys: PhysAddr,
	page: Page<Size4KiB>,
	flags: PageTableFlags,
) -> Result<(), ()> {
	let hhdm_offset = HHDM_OFFSET.lock().expect("HHDM_OFFSET not set\n");

	let (active_pml4_frame, _) = Cr3::read();
	if active_pml4_frame.start_address() == pml4_phys {
		let pml4 = unsafe { get_active_pml4() };
		let mut mapper = unsafe { OffsetPageTable::new(pml4, VirtAddr::new(hhdm_offset)) };
		unsafe {
			mapper.update_flags(page, flags).map_err(|_| ())?.flush();
		}
		return Ok(());
	}

unsafe {
		let pml4 = page_table_mut(pml4_phys);
		let p4e = &mut pml4[page.start_address().p4_index()];
		if !p4e.flags().contains(PageTableFlags::PRESENT) {
			return Err(());
		}
		let pdpt_phys = p4e.addr();

		let pdpt = page_table_ref(pdpt_phys);
		let p3e = &pdpt[page.start_address().p3_index()];
		if !p3e.flags().contains(PageTableFlags::PRESENT) { return Err(()); }
		if p3e.flags().contains(PageTableFlags::HUGE_PAGE) { return Err(()); }
		let pd_phys = p3e.addr();

		let pd = page_table_ref(pd_phys);
		let p2e = &pd[page.start_address().p2_index()];
		if !p2e.flags().contains(PageTableFlags::PRESENT) { return Err(()); }
		if p2e.flags().contains(PageTableFlags::HUGE_PAGE) { return Err(()); }
		let pt_phys = p2e.addr();

		let pt = page_table_mut(pt_phys);
		let p1e = &pt[page.start_address().p1_index()];
		if !p1e.flags().contains(PageTableFlags::PRESENT) { return Err(()); }
		let frame_phys = p1e.addr();

		pt[page.start_address().p1_index()]
			.set_addr(frame_phys, flags | PageTableFlags::PRESENT);
	}
	Ok(())
}