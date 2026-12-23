
use core::sync::atomic::AtomicU32;

use alloc::{sync::Arc, vec::Vec};
use x86_64::{PhysAddr, VirtAddr, registers::model_specific::FsBase, structures::paging::{Page, PageTableFlags, PhysFrame, Size4KiB}};

use crate::{arch::x86_64::{
	asm::current_cr3,
	gdt::set_tss_rsp0,
	paging::{
		duplicate_user_address_space,
		free_page_table,
		map_phys_page,
		new_page_table,
		switch_pml4
	},
	syscall::{SyscallFrame, fork_child_return}}, elf::load_elf, errno::KernelErrors, fs::tty, ksprint, memory::{PAGE_SIZE, USER_HEAP_START, USER_RANGE_END, allocate_n_pages, mmap::VmaMap, pmm::{KERNEL_FRAME_ALLOCATOR, PhysAllocator}, virt_to_phys_dyn, vmm::phys_to_virt}, scheduler::{CURRENT_KSTACK_TOP, CURRENT_PID, MAX_PROCESS, PROCESS_TABLE, Priority, exit_to_user, flush_fd_wakes, wake_by_blockedby}, syscalls::push_args_to_user_stack, vfs::{dentry::VfsDentry, file::{VfsFile, VfsFileOpenflags}, inode::VfsInodeType}
};

pub type ProcessId = u32;
pub static NEXT_PID: AtomicU32 = AtomicU32::new(10);
pub const MAX_FD_PER_PROCESS: usize = 32;
pub const PROCESS_BASE_NB_PAGE: usize = 4;
pub const KERNEL_STACK_DEFAULT_NB_PAGES: usize = 8;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessState {
	Ready,
	Running,
	Blocked,
	Sleeping,
	Dead,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockedBy {
	Stdin,
	Child,
	Pipe,
	PtySlaveRead { pty_index: u32 },
	PtyMasterRead { pty_index: u32 },
}

#[repr(C, packed)]
#[derive(Default, Debug, Clone, Copy)]
pub struct CpuContext {
	pub r15: u64,
	pub r14: u64,
	pub r13: u64,
	pub r12: u64,
	pub rbx: u64,
	pub rbp: u64,
	pub rip: u64,
}

impl CpuContext {
	pub fn new() -> Self {
		Self {
			r15: 0,
			r14: 0,
			r13: 0,
			r12: 0,
			rbx: 0,
			rbp: 0,
			rip: 0,
		}
	}
}

#[derive(Clone)]
pub struct Process {
	pub pid: ProcessId,
	pub ppid: ProcessId,
	pub state: ProcessState,
	pub ctx: CpuContext,
	pub cr3: u64,
	pub rsp: u64,
	pub krsp: u64,
	pub kstack_top: u64,
	pub ticks: u32,
	pub wake_tick: u32,
	pub next_pid: Option<ProcessId>,
	pub priority: Priority,
	pub fork_resume_frame: Option<SyscallFrame>,
	pub exit_code: u32,
	pub blocked_by: Option<BlockedBy>,
	pub syscall_user_cr3: u64,
	pub mm: Arc<spin::Mutex<MmState>>,
	pub fs_base: u64,
}

pub struct MmState {
	pub fd_table: [Option<VfsFile>; MAX_FD_PER_PROCESS],
	pub heap_start: u64,
	pub brk: u64,
	pub cwd: Option<Arc<VfsDentry>>,
	pub vmas: VmaMap,
}

impl Process {

	pub fn new(
		pid: ProcessId, ppid: ProcessId, entry_point: usize, process_cr3: u64,
	) -> Process {

		let user_stack_nb_pages = PROCESS_BASE_NB_PAGE;
		let stack_top = map_user_stack_in_current_cr3(user_stack_nb_pages)
			.expect("Failed to map user stack while creating process");
		// `stack_top` is the first unmapped address above the stack. `_start` reads
		// `[rsp]`, so the entry rsp has to sit inside the mapped page.
		let user_rsp = write_empty_argv_frame(stack_top);

		let (krsp, kstack_top) = kernel_stack_bootstrap(
			user_rsp,
			entry_point as u64,
			exit_to_user as *const () as u64
		);
		
		let mut fd_table = [const {None}; MAX_FD_PER_PROCESS];
		let stdout = VfsFile::new(tty::stdout(), 0, VfsFileOpenflags::O_RDWR);
		let stdin = VfsFile::new(stdout.inode.clone(), 0, VfsFileOpenflags::O_RDWR);
		let stderr = VfsFile::new(tty::stderr(), 0, VfsFileOpenflags::O_RDWR);

		fd_table[0] = Some(stdout);
		fd_table[1] = Some(stdin);
		fd_table[2] = Some(stderr);
		let root_ino = crate::vfs::lookup("/", None).ok();


		Self {
			pid,
			ppid,
			state: ProcessState::Ready,
			ticks: 0,
			wake_tick: 0,
			priority: Priority::Critial,
			cr3: process_cr3,
			rsp: user_rsp as u64,
			krsp,
			next_pid: None,
			kstack_top,
			ctx: CpuContext::new(),
			fork_resume_frame: None,
			exit_code: 0,
			blocked_by: None,
			syscall_user_cr3: 0,
			mm: Arc::new(spin::Mutex::new(MmState {
				fd_table,
				heap_start: USER_HEAP_START,
				brk: USER_HEAP_START,
				cwd: root_ino,
				vmas: VmaMap::new() 
			})),
			fs_base: 0,
		}
	}

	/// Kernel thread. `context_switch` `ret`s straight to `entry_point` with CS still ring 0.
	pub fn new_kernel(
		pid: ProcessId, ppid: ProcessId, entry_point: usize, process_cr3: u64,
	) -> Process {
		let kernel_stack_nb_pages = KERNEL_STACK_DEFAULT_NB_PAGES;
		let kernel_stack_buffer_addr = allocate_n_pages(kernel_stack_nb_pages);
		let kernel_stack_top = kernel_stack_buffer_addr.as_u64() + (PAGE_SIZE * kernel_stack_nb_pages) as u64;
		// 16 zeroed regs, then the entry point. The return slot is 16 bytes below the
		// top so `ret` enters the function with RSP ≡ 8 (mod 16).
		let mut ksp = kernel_stack_top as *mut u64;
		unsafe {
			ksp = ksp.offset(-2);
			*ksp = entry_point as u64;
			for _ in 0..16 {
				ksp = ksp.offset(-1);
				*ksp = 0;
			}
		}
		let fd_table = [const {None}; MAX_FD_PER_PROCESS];

		Self {
			pid,
			ppid,
			state: ProcessState::Ready,
			ticks: 0,
			wake_tick: 0,
			priority: Priority::Critial,
			cr3: process_cr3,
			rsp: 0,
			krsp: ksp as u64,
			next_pid: None,
			kstack_top: kernel_stack_top,
			ctx: CpuContext::new(),
			fork_resume_frame: None,
			exit_code: 0,
			blocked_by: None,
			syscall_user_cr3: 0,
			mm: Arc::new(spin::Mutex::new(MmState {
				fd_table,
				heap_start: 0,
				brk: 0,
				cwd: None,
				vmas: VmaMap::new()
			})),
			fs_base: 0,
		}
	}


	pub fn sleep(&mut self, wake_tick: u32) {
		self.wake_tick = wake_tick;
		self.state = ProcessState::Sleeping;
	}

	pub fn block(&mut self, reason: BlockedBy) {
		self.blocked_by = Some(reason);
		self.state = ProcessState::Blocked;
	}

	pub fn wake(&mut self) {
		self.wake_tick = 0;
		self.state = ProcessState::Ready;
	}

	pub fn unblock(&mut self) {
		self.blocked_by = None;
		self.state = ProcessState::Ready;
	}


}

pub fn fork_child_from(parent: &Process, frame: &SyscallFrame) -> Result<Process, KernelErrors> {
	let child_cr3 = duplicate_user_address_space(parent.cr3)?;
	let child_pid = get_next_pid();
	if child_pid as usize >= MAX_PROCESS {
		return Err(KernelErrors::EAGAIN);
	}
	
	let kernel_stack_nb_pages = KERNEL_STACK_DEFAULT_NB_PAGES;
	let kernel_stack_buffer_addr = allocate_n_pages(kernel_stack_nb_pages);
	let kernel_stack_top = kernel_stack_buffer_addr.as_u64() + (PAGE_SIZE * kernel_stack_nb_pages) as u64;
	let mut ksp = (kernel_stack_top) as *mut u64;

	unsafe {
		ksp = ksp.offset(-1);
		*ksp = frame.user_rsp;
		ksp = ksp.offset(-1);
		*ksp = frame.rip_saved;
		ksp = ksp.offset(-1);
		*ksp = fork_child_return as *const () as u64;
	
		for _ in 0..16 {
			ksp = ksp.offset(-1);
			*ksp = 0;
		}
	}

	let parent_mm = parent.mm.lock();
	let child_mm = MmState {
		fd_table: clone_fd_table(&parent_mm.fd_table),
		heap_start: parent_mm.heap_start,
		brk: parent_mm.brk,
		cwd: parent_mm.cwd.clone(),
		vmas: parent_mm.vmas.clone(),
	};
	drop(parent_mm);

	Ok(
		Process {
			pid: child_pid,
			ppid: parent.pid,
			state: ProcessState::Ready,
			ctx: CpuContext::new(),
			cr3: child_cr3,
			rsp: frame.user_rsp,
			krsp: ksp as u64,
			kstack_top: kernel_stack_top,
			ticks: 0, wake_tick: 0, next_pid: None, priority: Priority::Critial,
			fork_resume_frame: Some(*frame),
			exit_code: 0,
			blocked_by: None,
			syscall_user_cr3: 0,
			mm: Arc::new(spin::Mutex::new(child_mm)),
			fs_base: parent.fs_base,
		}
	)
}

pub fn clone_thread_from(parent: &Process, entry: u64, user_rsp: u64, tls: u64) -> Result<Process, KernelErrors> {
	if entry == 0 || user_rsp == 0 {
		return Err(KernelErrors::EINVAL);
	}

	let child_pid = get_next_pid();
	if child_pid as usize >= MAX_PROCESS {
		return Err(KernelErrors::EAGAIN);
	}

	let (krsp, kstack_top) = 
		kernel_stack_bootstrap(user_rsp, entry, exit_to_user as *const () as u64);
	Ok(
		Process {
			pid: child_pid,
			ppid: parent.pid,
			state: ProcessState::Ready,
			ctx: CpuContext::new(),
			cr3: parent.cr3,
			rsp: user_rsp,
			krsp,
			kstack_top,
			ticks: 0, wake_tick: 0, next_pid: None, priority: Priority::Critial,
			fork_resume_frame: None,
			exit_code: 0,
			blocked_by: None,
			syscall_user_cr3: 0,
			mm: parent.mm.clone(),
			fs_base: tls,
		}
	)
}

fn _thread_exit_stub() -> ! {
	ksprint!("A process has exited\n");
	loop {
		unsafe { core::arch::asm!("hlt"); }
	}
}


pub fn create_process_from_elf(data: &[u8], ppid: ProcessId) -> Result<(ProcessId, Process), &'static str> {
	let (_, cr3) = new_page_table(&mut PhysAllocator);
	let current_pml4 = PhysFrame::containing_address(PhysAddr::new(current_cr3()));

	unsafe { switch_pml4(cr3) };
	let res = match load_elf(data) {
		Ok(entry_point) => {
			let pid = NEXT_PID.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
			let process = Process::new(pid, ppid, entry_point as usize, cr3.start_address().as_u64());
			Ok((pid, process))
		},
		Err(e) => Err(e),
	};
	unsafe {switch_pml4(current_pml4);}
	res
}

pub fn get_next_pid() -> ProcessId {
	NEXT_PID.fetch_add(1, core::sync::atomic::Ordering::Relaxed)
}

pub fn exec_replace_image(process: &mut Process, elf_bytes: &[u8], argv: &[Vec<u8>], envp: &[Vec<u8>]) -> Result<(u64, u64), KernelErrors> {
	let old_cr3 = process.cr3;
	let old_kstack_top = process.kstack_top;

	let (_, new_cr3_frame) = new_page_table(&mut PhysAllocator);
	let kernel_cr3 = PhysFrame::containing_address(PhysAddr::new(current_cr3()));

	unsafe { switch_pml4(new_cr3_frame) };

	let res = (|| -> Result<(u64,u64), KernelErrors> {
		let entry = load_elf(elf_bytes).map_err(|_| KernelErrors::EINVAL)?;
		let stack_top = map_user_stack_in_current_cr3(PROCESS_BASE_NB_PAGE)?;
		let user_rsp = push_args_to_user_stack(stack_top, argv, envp)?;
		Ok((entry, user_rsp))
	})();
	unsafe { switch_pml4(kernel_cr3) };
	let (entry, user_rsp) = res?;

	process.cr3 = new_cr3_frame.start_address().as_u64();
	process.rsp = user_rsp;
	process.fork_resume_frame = None;
	{
		let mut mm = process.mm.lock();
		mm.brk = USER_HEAP_START;
		mm.heap_start = USER_HEAP_START;
		mm.vmas = VmaMap::new();
	}
	process.fs_base = 0;
	FsBase::write(VirtAddr::new(0));
	(process.krsp, process.kstack_top) =
		kernel_stack_bootstrap(user_rsp, entry, exit_to_user as *const () as u64);
	set_tss_rsp0(VirtAddr::new(process.kstack_top));
	CURRENT_KSTACK_TOP.store(process.kstack_top, core::sync::atomic::Ordering::Release);

	// Drop the pre-exec address space and kernel stack now that the new image is live.
	{
		let mut allocator = KERNEL_FRAME_ALLOCATOR.lock();
		free_page_table(old_cr3, &mut *allocator);
	}
	free_kernel_stack(old_kstack_top);

	Ok((entry, user_rsp))
}

pub fn map_user_stack_in_current_cr3(nb_pages: usize) -> Result<u64, KernelErrors> {
	if nb_pages == 0 {
		return Err(KernelErrors::EINVAL);
	}

	let phys_start = PhysAllocator::allocate_n_frame(nb_pages)
		.ok_or(KernelErrors::ENOMEM)?;

	let stack_top = USER_RANGE_END & !(PAGE_SIZE as u64 - 1);
	let flags = PageTableFlags::PRESENT
		| PageTableFlags::WRITABLE
		| PageTableFlags::USER_ACCESSIBLE
		| PageTableFlags::NO_EXECUTE;
	

	for i in 0..nb_pages {
		let offset = (i * PAGE_SIZE) as u64;
		let virt = VirtAddr::new(stack_top - (nb_pages as u64 * PAGE_SIZE as u64) + offset);
		let page = Page::<Size4KiB>::containing_address(virt);
		let frame = PhysFrame::<Size4KiB>::containing_address(phys_start + offset);
		unsafe {
			map_phys_page(page, frame, flags, &mut PhysAllocator)
				.map_err(|_| KernelErrors::EINVAL)?;
		}
	}
	Ok(stack_top)

}

/// `argc = 0`, an empty `argv`, and an empty `envp`. Three words is an odd count,
/// so one padding slot keeps `rsp` 16-byte aligned for the naked `_start` `call`.
fn write_empty_argv_frame(stack_top: u64) -> u64 {
	let rsp = stack_top - 32;
	unsafe {
		*(rsp as *mut u64) = 0;
		*((rsp + 8) as *mut u64) = 0;
		*((rsp + 16) as *mut u64) = 0;
	}
	rsp
}

fn kernel_stack_bootstrap(user_rsp: u64, entry_point: u64, return_fn: u64) -> (u64, u64) {

	let kernel_stack_nb_pages = KERNEL_STACK_DEFAULT_NB_PAGES;
	let kernel_stack_buffer_addr = allocate_n_pages(kernel_stack_nb_pages);
	let kernel_stack_top = (kernel_stack_buffer_addr.as_u64() + (PAGE_SIZE * kernel_stack_nb_pages) as u64) & !0xF;
	let mut ksp = kernel_stack_top as *mut u64;

	unsafe {
		ksp = ksp.sub(1);
		*ksp = user_rsp;
		ksp = ksp.sub(1);
		*ksp = entry_point;
		ksp = ksp.sub(1);
		*ksp = return_fn;
	
		for _ in 0..16 {
			ksp = ksp.sub(1);
			*ksp = 0;
		}
	}
	(ksp as u64, kernel_stack_top)
}

pub fn find_zombie(parent_pid: ProcessId, id: u64) -> Option<(ProcessId, u32)> {
	let mut pt = PROCESS_TABLE.lock();

	for p in pt.iter_mut() {
		if let Some(proc) = p {
			let proc_pid = proc.pid;
			let proc_exit_code = proc.exit_code;
			if proc.state == ProcessState::Dead && proc.ppid == parent_pid {
				if id == 0 {
					drop(pt);
					return Some((proc_pid, proc_exit_code));
				} else {
					if proc.pid == id as ProcessId {
						drop(pt);
						return Some((proc_pid, proc_exit_code));
					}
				}
			}
		}
	}
	drop(pt);
	None
}

pub fn has_waitable_child(parent_pid: ProcessId) -> bool {
	let mut pt = PROCESS_TABLE.lock();
	for p in pt.iter_mut() {
		if let Some(proc) = p {
			if proc.ppid == parent_pid {
				drop(pt);
				return true;
			}
		}
	}
	drop(pt);
	false
}

fn clone_fd_table(src: &[Option<VfsFile>; MAX_FD_PER_PROCESS]) -> [Option<VfsFile>; MAX_FD_PER_PROCESS] {
	let mut out = (*src).clone();
	for slot in &mut out {
		if let Some(file) = slot.take() {
			*slot = Some(file.into_slot());
		}
	}
	out
}

pub fn reap(pid: ProcessId) {
	let mut closed: Vec<VfsFile> = Vec::new();
	{
		let mut pt = PROCESS_TABLE.lock();
		let Some(proc) = pt[pid as usize].take() else {
			return;
		};
		if proc.pid == 0 {
			return;
		}
		let cr3 = proc.cr3;
		let shared = pt.iter().flatten().any(|other| other.cr3 == cr3);
		if !shared {
			let mut allocator = KERNEL_FRAME_ALLOCATOR.lock();
			free_page_table(proc.cr3, &mut *allocator);
		}
		free_kernel_stack(proc.kstack_top);

		let last = Arc::strong_count(&proc.mm) == 1;
		if last {
			let mut mm = proc.mm.lock();
			for fd in mm.fd_table.iter_mut() {
				if let Some(file) = fd.take() {
					closed.push(file);
				}
			}
		}
	}
	let wakepipes = closed.iter().any(|f| f.inode.itype() == VfsInodeType::FIFO);
	drop(closed);
	flush_fd_wakes();
	if wakepipes {
		wake_by_blockedby(BlockedBy::Pipe);
	}
}

pub fn close_process_fds(pid: ProcessId) {
	let mut closed: Vec<VfsFile> = Vec::new();
	{
		let pt = PROCESS_TABLE.lock();
		let Some(proc) = pt[pid as usize].as_ref() else { return; };
		if Arc::strong_count(&proc.mm) != 1 {
			return;
		}
		let mut mm = proc.mm.lock();
		for fd in mm.fd_table.iter_mut() {
			if let Some(file) = fd.take() {
				closed.push(file);
			}
		}
	}
	drop(closed);
	flush_fd_wakes();
}

pub fn kill_tree(pid: ProcessId) {
	let children: Vec<ProcessId> = {
		let pt = PROCESS_TABLE.lock();
		pt.iter().flatten()
			.filter(|p| p.ppid == pid && p.pid != pid)
			.map(|p| p.pid)
			.collect()
	};
	{
		let mut pt = PROCESS_TABLE.lock();
		if let Some(proc) = pt[pid as usize].as_mut() {
			if proc.state != ProcessState::Dead {
				proc.state = ProcessState::Dead;
				proc.exit_code = 0;
			}
		}
	}
	close_process_fds(pid);
	for child in children {
		kill_tree(child);
	}
}

/// Kernel stacks live in `KERNEL_DYNAMIC_MEM` at bump-allocated virtual addresses backed by
/// arbitrary PMM frames. Always translate VA→PA; never assume `phys == virt - DYNAMIC_START`.
fn free_kernel_stack(kstack_top: u64) {
	if kstack_top == 0 {
		return;
	}
	let stack_bytes = (KERNEL_STACK_DEFAULT_NB_PAGES * PAGE_SIZE) as u64;
	if kstack_top < stack_bytes {
		return;
	}
	let base = kstack_top - stack_bytes;
	for i in 0..KERNEL_STACK_DEFAULT_NB_PAGES {
		let virt = VirtAddr::new(base + (i * PAGE_SIZE) as u64);
		let Some(phys) = virt_to_phys_dyn(virt) else {
			continue;
		};
		PhysAllocator::free_frame(PhysFrame::<Size4KiB>::containing_address(phys).start_address());
	}
}

pub fn get_cwd() -> Option<Arc<VfsDentry>>{
	let mm = current_mm()?;
	let guard = mm.lock();
	guard.cwd.clone()
}

pub fn set_cwd(cwd: Arc<VfsDentry>){
	if let Some(mm) = current_mm() {
		let mut guard = mm.lock();
		guard.cwd = Some(cwd);
	}
}

pub fn get_file(fd: u64) -> Option<VfsFile>{
	let mm = current_mm()?;
	let guard = mm.lock();
	let fdt = &guard.fd_table;
	fdt.get(fd as usize)?.clone()
}

pub fn get_proc_vmas() -> Option<VmaMap>  {
	let mm = current_mm()?;
	let guard = mm.lock();
	Some(guard.vmas.clone())
}

pub fn set_proc_vmas(vmas: VmaMap) -> Result<(), KernelErrors> {
	let mm = current_mm().ok_or(KernelErrors::EINVAL)?;
	mm.lock().vmas = vmas;
	Ok(())
}

pub fn get_proc_pml4_addr() -> Option<VirtAddr> {
	let current_pid = CURRENT_PID.load(core::sync::atomic::Ordering::Relaxed);
	let pt = PROCESS_TABLE.lock();
	let idx = current_pid as usize;
	if idx >= pt.len() {
		return None;
	}
	if let Some(proc) = pt[idx].as_ref() {
		let cr3 = proc.cr3;
		Some(phys_to_virt(PhysAddr::new(cr3)))
	} else {
		None
	}
}

pub fn current_pid() -> ProcessId {
	CURRENT_PID.load(core::sync::atomic::Ordering::Relaxed)
}

fn current_mm() -> Option<Arc<spin::Mutex<MmState>>> {
	let pid = CURRENT_PID.load(core::sync::atomic::Ordering::Relaxed) as usize;
	let pt = PROCESS_TABLE.lock();
	Some(pt.get(pid)?.as_ref()?.mm.clone())
}