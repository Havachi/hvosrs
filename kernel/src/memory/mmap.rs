use alloc::{boxed::Box, sync::Arc, vec::Vec};
use spin::Mutex;
use x86_64::{PhysAddr, VirtAddr, structures::paging::{FrameAllocator, Page, PageTableFlags, PhysFrame, Size4KiB}};
use bitflags::bitflags;

use crate::{arch::x86_64::paging::{map_in_pml4, unmap_phys_page_in_pml4}, errno::KernelErrors, kstrace, memory::{HHDM_OFFSET, MMAP_RANGE_END, MMAP_RANGE_START, PAGE_SIZE, align_up_u64, is_page_align, pmm::PhysAllocator, tbl_flush_page, vmm::phys_to_virt, }, scheduler::{CURRENT_PID, process::{ProcessId, current_pid, get_file, get_proc_pml4_addr, get_proc_vmas, set_proc_vmas}}, vfs::file::VfsFile};

bitflags! {
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
	pub struct MmapProt: i32 {
		const PROT_NONE  = 0b0000;
		const PROT_READ  = 0b0001;
		const PROT_WRITE = 0b0010;
		const PROT_EXEC  = 0b0100;
	}
}

bitflags! {
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
	pub struct MmapFlags: i32 {
		const MAP_SHARED  = 0x01;
		const MAP_PRIVATE  = 0x02;
		const MAP_FIXED = 0x10;
		const MAP_ANONYMOUS  = 0x20;
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FrameOwner {
	Kernel,
	UserProcess {
		pid: ProcessId,
		virtual_addr: VirtAddr,
	},
	Framebuffer,
	Shared
}

static MMAP_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone)]
pub struct VirtualMemoryArea {
	pub start: u64,
	pub end: u64,
	pub prot: MmapProt,
	pub flags: MmapFlags,
	pub fd: i32,
	pub offset: u64,
	pub file: Option<VfsFile>,
	pub owner: FrameOwner, 
	next: Option<Box<VirtualMemoryArea>>,
}

impl VirtualMemoryArea {
	pub fn new(start: u64, end: u64, prot: MmapProt, flags: MmapFlags, fd: i32, offset: u64, file: Option<VfsFile>, owner: FrameOwner) -> Self {
		Self {
			start, end, prot,
			flags, fd, offset,
			file,
			next: None,
			owner: owner
		}
	}
	#[inline]
	pub fn is_anonymous(&self) -> bool {
		self.flags.contains(MmapFlags::MAP_ANONYMOUS)
	}
	#[inline]
	fn can_merge_with(&self, other: &VirtualMemoryArea) -> bool {
		if self.end != other.start || self.prot != other.prot || self.flags != other.flags {
			return false;
		}
		if self.is_anonymous() && other.is_anonymous() {
			return true;
		}
		if !self.is_anonymous() && !other.is_anonymous() {
			let span = self.end.saturating_sub(self.start);
			return match (&self.file, &other.file) {
				(Some(a), Some(b)) => {
					Arc::ptr_eq(&a.inode, &b.inode)
						&& other.offset == self.offset.saturating_add(span)
					}
					_ => false,
				};
			}
		false
	}
}

#[derive(Debug, Clone)]
pub struct VmaMap {
	pub head: Option<Box<VirtualMemoryArea>>
}

impl VmaMap {
	pub const fn new() -> Self {
		Self { head: None }
	}

	pub fn find_free_gap(&self, size: u64) -> Option<u64> {
		let mut candidate = MMAP_RANGE_START;
		let mut cur = self.head.as_deref();
		while let Some(vma) = cur {
			if vma.end <= MMAP_RANGE_START {
				cur = vma.next.as_deref();
				continue;
			}
			if vma.start >= MMAP_RANGE_END {
				break;
			}

			let gap_start = candidate.max(MMAP_RANGE_START);
			let gap_end = vma.start.min(MMAP_RANGE_END);
			if gap_end > gap_start && (gap_end - gap_start) >= size {
				return Some(gap_start);
			}

			candidate = super::align_up_u64(vma.end, PAGE_SIZE as u64)?;
			cur = vma.next.as_deref();
		}
		let tail_start = candidate.max(MMAP_RANGE_START);
		if MMAP_RANGE_END > tail_start && (MMAP_RANGE_END - tail_start) >= size {
			Some(tail_start)
		} else {
			None
		}
	}

	pub fn coalesce(&mut self) {
		let mut cur_opt = self.head.as_mut();
		while let Some(cur) = cur_opt {
			while let Some(mut next_box) = cur.next.take() {
				if cur.can_merge_with(&next_box) {
					cur.end = next_box.end;
					cur.next = next_box.next.take();
				} else {
					cur.next = Some(next_box);
					break;
				}
			}
			cur_opt = cur.next.as_mut();
		}
	}

	pub fn insert(&mut self, mut node: Box<VirtualMemoryArea>) -> Result<(), KernelErrors> {
		let mut cursor: &mut Option<Box<VirtualMemoryArea>> = &mut self.head;
		loop {
			match cursor {
				Some(existing) if existing.start >= node.start => {
					if node.end > existing.start { return Err(KernelErrors::EINVAL); }
					
					node.next = cursor.take();
					*cursor = Some(node);
					break;
				},
				Some(existing) => {
					if existing.end > node.start { return Err(KernelErrors::EINVAL); }
					cursor = &mut existing.next;
				}
				None => { *cursor = Some(node); break; }
			}
		}
		self.coalesce();
		Ok(())
	}

	pub fn punch_hole(&mut self, pml4_virt: VirtAddr, hole_start: u64, hole_end: u64) -> Result<(), KernelErrors> {
		let mut cursor: *mut Option<Box<VirtualMemoryArea>> = &mut self.head;
		unsafe {
			while let Some(mut cur_box) = (*cursor).take() {
				let next_chain = cur_box.next.take();
				if cur_box.end <= hole_start || cur_box.start >= hole_end {
					cur_box.next = next_chain;
					*cursor = Some(cur_box);
					cursor = &mut (*cursor).as_mut().unwrap().next;
					continue;
				}

				if hole_start <= cur_box.start && hole_end >= cur_box.end {
					unmap_range(pml4_virt, cur_box.start, cur_box.end, cur_box.owner);
					*cursor = next_chain;
					continue;
				}

				if hole_start > cur_box.start && hole_end < cur_box.end {
					let orig_end = cur_box.end;
					let right_offset = if cur_box.is_anonymous() { 0 }
					else {
						cur_box.offset + (hole_end - cur_box.start)
					};

					let mut right_box = Box::new(VirtualMemoryArea::new(
						hole_end, orig_end, cur_box.prot, cur_box.flags, cur_box.fd,
						right_offset,
						cur_box.file.clone(),
						cur_box.owner
					));
					unmap_range(pml4_virt, hole_start, hole_end, cur_box.owner);
					cur_box.end = hole_start;
					right_box.next = next_chain;
					cur_box.next = Some(right_box);
					*cursor = Some(cur_box);
					let left_mut = (*cursor).as_mut().unwrap();
					let right_mut = left_mut.next.as_mut().unwrap();
					cursor = &mut right_mut.next;
					continue;
				}
				if hole_start <= cur_box.start && hole_end < cur_box.end {
					let delta = hole_end - cur_box.start;
					unmap_range(pml4_virt, cur_box.start, hole_end, cur_box.owner);
					cur_box.start = hole_end;
					if !cur_box.is_anonymous() {
						cur_box.offset += delta;
					}
					cur_box.next = next_chain;
					*cursor = Some(cur_box);
					cursor = &mut (*cursor).as_mut().unwrap().next;
					continue;
				}

				if hole_start > cur_box.start && hole_end >= cur_box.end {
					unmap_range(pml4_virt, hole_start, cur_box.end, cur_box.owner);
					cur_box.end = hole_start;
					cur_box.next = next_chain;
					*cursor = Some(cur_box);
					cursor = &mut (*cursor).as_mut().unwrap().next;
					continue;
				}
			}
		}
		Ok(())
	}

	pub fn find_containing(&self, addr: u64) -> Option<&VirtualMemoryArea> {
		let mut cur = self.head.as_deref();
		while let Some(vma) = cur {
			if addr >= vma.start && addr < vma.end {
				return Some(vma);
			}
			if vma.start > addr {
				break;
			}
			cur = vma.next.as_deref();
		}
		None
	}
}

unsafe impl Send for VmaMap{}
unsafe impl Sync for VmaMap{}

fn prot_to_page_flags(prot: MmapProt) -> PageTableFlags {
	let mut f = PageTableFlags::PRESENT | PageTableFlags::USER_ACCESSIBLE;
	if prot.contains(MmapProt::PROT_WRITE) { f |= PageTableFlags::WRITABLE; }
	if !prot.contains(MmapProt::PROT_EXEC) { f |= PageTableFlags::NO_EXECUTE; }
	f
}


fn unmap_range(pml4_virt: VirtAddr, start: u64, end: u64, owner: FrameOwner) {
	let Ok(start_va) = VirtAddr::try_new(start) else { return; };
	let Ok(end_va) = VirtAddr::try_new(end) else { return; };
	let start_page = Page::<Size4KiB>::containing_address(start_va);
	let end_page = Page::<Size4KiB>::containing_address(end_va);

	let should_free = matches!(owner, FrameOwner::UserProcess { .. });

	for page in Page::range(start_page, end_page) {
		unsafe {
			match unmap_phys_page_in_pml4(pml4_virt, page) {
				Ok(Some(phys)) => {
					tbl_flush_page(page.start_address());

					if should_free && phys.as_u64() != 0 { PhysAllocator::free_frame(phys); }
				}
				_ => {}
			}
		}
	}

}

fn alloc_zeroed_frame() -> Option<PhysFrame<Size4KiB>> {
	let mut alloc = PhysAllocator;
	let frame = alloc.allocate_frame()?;
	let virt = phys_to_virt(frame.start_address());
	unsafe { core::ptr::write_bytes(virt.as_mut_ptr::<u8>(), 0, PAGE_SIZE); }
	Some(frame)
}

fn map_range(
	pml4_phys: PhysAddr,
	start: u64, end: u64,
	prot: MmapProt,
	file: Option<&VfsFile>,
	mut file_offset: u64,
) -> Result<(), KernelErrors> {
	let pte_flags = prot_to_page_flags(prot);
	let start_va = VirtAddr::try_new(start).map_err(|_| KernelErrors::EINVAL)?;
	let end_va = VirtAddr::try_new(end).map_err(|_| KernelErrors::EINVAL)?;
	let start_page = Page::<Size4KiB>::containing_address(start_va);
	let end_page = Page::<Size4KiB>::containing_address(end_va);
	let mut mapped: Vec<(Page<Size4KiB>, PhysAddr)> = Vec::new();
	for page in Page::range(start_page, end_page) {
		let frame = match alloc_zeroed_frame() {
			Some(f) => f,
			None => { rollback_mapped(pml4_phys, &mapped); return Err(KernelErrors::ENOMEM); }
		};

		if let Some(f) = file {
			let inode = f.inode.clone();
			let dst = phys_to_virt(frame.start_address());
			let buf = unsafe { core::slice::from_raw_parts_mut(dst.as_mut_ptr::<u8>(), PAGE_SIZE) };
			let mut done = 0usize;
			while done < PAGE_SIZE {
				match inode.clone().read_at(file_offset + done as u64, &mut buf[done..]) {
					Ok(0) => break,
					Ok(n) => done += n,
					Err(_) => {
						PhysAllocator::free_frame(frame.start_address());
						rollback_mapped(pml4_phys, &mapped);
						return Err(KernelErrors::EIO);
					}
				}
			}
		}

		let mut alloc = PhysAllocator;
		let res = unsafe {
			map_in_pml4(
				pml4_phys, page, frame, pte_flags,
				&mut || {
					let fr = alloc.allocate_frame()?;
					let v = phys_to_virt(fr.start_address());
					core::ptr::write_bytes(v.as_mut_ptr::<u8>(), 0, PAGE_SIZE);
					Some(fr)
				},
			)
		};
		if res.is_err() {
			PhysAllocator::free_frame(frame.start_address());
			rollback_mapped(pml4_phys, &mapped);
			return Err(KernelErrors::ENOMEM);
		}
		mapped.push((page, frame.start_address()));
		file_offset = file_offset.wrapping_add(PAGE_SIZE as u64);
	}
	Ok(())
	
}

fn rollback_mapped(pml4_phys: PhysAddr, mapped: &[(Page<Size4KiB>, PhysAddr)]) {
	let hhdm = HHDM_OFFSET.lock().expect("HHDM_OFFSET not set");
	let pml4_virt = VirtAddr::new(hhdm.wrapping_add(pml4_phys.as_u64()));
	for (page, phys) in mapped.iter() {
		unsafe { let _ = unmap_phys_page_in_pml4(pml4_virt, *page); }
		tbl_flush_page(page.start_address());
		if phys.as_u64() != 0 { PhysAllocator::free_frame(*phys); }
	}
}

pub fn mmap_inner(
	addr: u64, length: usize, prot_bits: i32, flags_bits: i32, fd: u64, offset: u64,
) -> Result<u64, KernelErrors> {
	if length == 0 { return Err(KernelErrors::EINVAL); }
	let Some(prot) = MmapProt::from_bits(prot_bits) else { return Err(KernelErrors::EINVAL); };
	let Some(flags) = MmapFlags::from_bits(flags_bits) else { return Err(KernelErrors::EINVAL); };

	let has_shared = flags.contains(MmapFlags::MAP_SHARED); 
	let has_private = flags.contains(MmapFlags::MAP_PRIVATE);
	if has_shared == has_private { return Err(KernelErrors::EINVAL); }

	if !is_page_align(offset) { return Err(KernelErrors::EINVAL); }

	let map_len = align_up_u64(length as u64, PAGE_SIZE as u64).ok_or(KernelErrors::ENOMEM)?;
	offset.checked_add(map_len).ok_or(KernelErrors::ENOMEM)?;

	let _guard = MMAP_LOCK.lock();

	let mut mm = get_proc_vmas().ok_or(KernelErrors::EINVAL)?;
	let pml4_virt = get_proc_pml4_addr().ok_or(KernelErrors::EINVAL)?;
	let hhdm = HHDM_OFFSET.lock().expect("HHDM_OFFSET not set");
	let pml4_phys = PhysAddr::new(pml4_virt.as_u64().wrapping_sub(hhdm));

	let file: Option<VfsFile> = if flags.contains(MmapFlags::MAP_ANONYMOUS) {
		None
	} else {
		Some(get_file(fd).ok_or(KernelErrors::EBADF)?.clone())
	};

	let fb_pages = file.as_ref().and_then(|f| f.inode.clone().fb_pages());
	let is_fb = fb_pages.is_some();

	if is_fb && offset != 0 {
		return Err(KernelErrors::EINVAL);
	}


	let start = if flags.contains(MmapFlags::MAP_FIXED) {
		if addr == 0 || !is_page_align(addr) { return Err(KernelErrors::EINVAL); }
		let end = addr.checked_add(map_len).ok_or(KernelErrors::ENOMEM)?;
		if end > MMAP_RANGE_END { return Err(KernelErrors::ENOMEM); }
		mm.punch_hole(pml4_virt, addr, end)?;
		addr
	} else {
		mm.find_free_gap(map_len).ok_or(KernelErrors::ENOMEM)?
	};
	let end = start.checked_add(map_len).ok_or(KernelErrors::ENOMEM)?;
	if end > MMAP_RANGE_END { return Err(KernelErrors::ENOMEM); }

	let effective_offset = if file.is_some() { offset } else { 0 };
	let effective_fd = if file.is_some() { fd as i32 } else { i32::MAX };

	let owner = if is_fb { FrameOwner::Framebuffer } else {
		FrameOwner::UserProcess {
			pid: current_pid(),
			virtual_addr: VirtAddr::new(start), 
		} 
	};
	if let Some((fb_phys, fb_frames)) = fb_pages {
		let fb_len = (fb_frames * PAGE_SIZE) as u64;
		if map_len > fb_len {
			return Err(KernelErrors::EINVAL);
		}
		map_existing_frames(pml4_phys, start, end, fb_phys, prot)?;
	} else {
		map_range(pml4_phys, start, end, prot, file.as_ref(), effective_offset)?;
	}

	let node = Box::new(VirtualMemoryArea::new(
		start, end, prot, flags,
		effective_fd, effective_offset,
		file, owner,
	));

	if let Err(e) = mm.insert(node) {
		unmap_range(pml4_virt, start, end, owner);
		return Err(e);
	}
	set_proc_vmas(mm)?;
	Ok(start)
}

pub fn munmap_inner(addr: u64, length: usize) -> Result<(), KernelErrors> {
	if length == 0 { return Err(KernelErrors::EINVAL); }
	if !is_page_align(addr) { return Err(KernelErrors::EINVAL); }
	let map_len = align_up_u64(length as u64, PAGE_SIZE as u64).ok_or(KernelErrors::ENOMEM)?;
	let end = addr.checked_add(map_len).ok_or(KernelErrors::ENOMEM)?;

	let _guard = MMAP_LOCK.lock();

	let mut mm = get_proc_vmas().ok_or(KernelErrors::EINVAL)?;
	let pml4_virt = get_proc_pml4_addr().ok_or(KernelErrors::EINVAL)?;
	mm.punch_hole(pml4_virt, addr, end)?;
	set_proc_vmas(mm)?;
	Ok(())
}


pub fn allocate_and_fill_from_file(
	file: &VfsFile,
	offset: u64,
) -> Result<PhysFrame<Size4KiB>, KernelErrors> {
	let mut alloc = PhysAllocator;
	let frame = alloc.allocate_frame().ok_or(KernelErrors::ENOMEM)?;

	let dst = phys_to_virt(frame.start_address());
	unsafe {
		core::ptr::write_bytes(dst.as_mut_ptr::<u8>(), 0, PAGE_SIZE);
	}

	let buf = unsafe {
		core::slice::from_raw_parts_mut(dst.as_mut_ptr::<u8>(), PAGE_SIZE)
	};

	let inode = file.inode.clone();
	let mut done = 0usize;
	while done < PAGE_SIZE {
		match inode.clone().read_at(offset + done as u64, &mut buf[done..]) {
			Ok(0) => break,
			Ok(n) => done += n,
			Err(_) => {
				PhysAllocator::free_frame(frame.start_address());
				return Err(KernelErrors::EIO);
			}
		}
	}
	Ok(frame)
}

fn map_existing_frames(
	pml4_phys: PhysAddr,
	start: u64,
	end: u64,
	base_phys: PhysAddr,
	prot: MmapProt,
) -> Result<(), KernelErrors> {
	let pte_flags = prot_to_page_flags(prot);
	let start_va = VirtAddr::try_new(start).map_err(|_| KernelErrors::EINVAL)?;
	let end_va = VirtAddr::try_new(end).map_err(|_| KernelErrors::EINVAL)?;
	let start_page = Page::<Size4KiB>::containing_address(start_va);
	let end_page = Page::<Size4KiB>::containing_address(end_va);


	for (i, page) in Page::range(start_page, end_page).enumerate() {
		let frame_phys = PhysAddr::new(base_phys.as_u64() + (i as u64) * PAGE_SIZE as u64);
		let frame = PhysFrame::<Size4KiB>::from_start_address(frame_phys)
			.map_err(|_| KernelErrors::EINVAL)?;
		let mut alloc = PhysAllocator;
		unsafe {
			map_in_pml4(pml4_phys, page, frame, pte_flags, &mut || {
				let fr = alloc.allocate_frame()?;
				let v = phys_to_virt(fr.start_address());
				core::ptr::write_bytes(v.as_mut_ptr::<u8>(), 0, PAGE_SIZE);
				Some(fr)
			}).map_err(|_| KernelErrors::ENOMEM)?;
		}
	}
	Ok(())
}