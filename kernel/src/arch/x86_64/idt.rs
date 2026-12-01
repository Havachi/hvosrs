use core::{arch::asm, sync::atomic::Ordering};

use lazy_static::lazy_static;
use x86_64::{VirtAddr, registers::control::Cr3, structures::{idt::{InterruptDescriptorTable, InterruptStackFrame, PageFaultErrorCode}, paging::{FrameAllocator, Page, PhysFrame, Size4KiB, Translate, mapper::MappedFrame}}};

use crate::{arch::x86_64::paging::{KERNEL_MAPPER, map_in_pml4, prot_to_page_flags, set_page_flags_in_pml4, translate_in_pml4, zero_phys_frame}, drivers::{acpi::LAPIC, display::FBDEV}, interrupts::PIT_HZ, klog, kpanic, ksprint, memory::{KERNEL_DYNAMIC_MEM_RANGE, MMAP_RANGE_END, MMAP_RANGE_START, mmap::{MmapProt, VirtualMemoryArea, allocate_and_fill_from_file}, pmm::PhysAllocator, tbl_flush_page, vmm::virt_to_phys}, scheduler::{process::{get_proc_pml4_addr, get_proc_vmas}, reschedule}, time::tick_from_pit_hz};

pub const TIMER_INT_VECTOR: u8 = 0x32;
pub const KEYBOARD_INT_VECTOR: u8 = 0x33;
pub const MOUSE_INT_VECTOR: u8 = 0x34;
pub const NVME_INT_VECTOR: u8 = 0x40;

lazy_static! {
	static ref IDT: InterruptDescriptorTable = {
		let mut idt = InterruptDescriptorTable::new();
		// Vector 1 (#DB). If missing, delivery of #DB becomes #NP with IDT idx 1 (common with TF/debug regs).
		idt.debug.set_handler_fn(debug_handler).set_privilege_level(x86_64::PrivilegeLevel::Ring3);
		idt.breakpoint.set_handler_fn(breakpoint_handler).set_privilege_level(x86_64::PrivilegeLevel::Ring3);
		idt.double_fault.set_handler_fn(double_fault_handler);
		idt.page_fault.set_handler_fn(page_fault_handler);
		idt.segment_not_present.set_handler_fn(segment_not_present_handler);
		idt.invalid_opcode.set_handler_fn(invalid_opcode_handler);
		idt.general_protection_fault.set_handler_fn(gpf_handler);
		idt[TIMER_INT_VECTOR].set_handler_fn(idt_timer_interrupt_handler);
		idt[KEYBOARD_INT_VECTOR].set_handler_fn(idt_kbd_interrupt_handler);
		idt[MOUSE_INT_VECTOR].set_handler_fn(idt_mouse_interrupt_handler);
		idt[NVME_INT_VECTOR].set_handler_fn(idt_nvme_interrupt_handler);
		idt
	};
}

extern "x86-interrupt" fn segment_not_present_handler(_sf: InterruptStackFrame, code: u64) {
	if let Some(sel) = x86_64::structures::idt::SelectorErrorCode::new(code) {
		let is_external = sel.external();
		let tbl = sel.descriptor_table();
		let idx = sel.index();
		kpanic!("-------- SEGMENT NOT PRESENT --------\next: {is_external}\ntbl:{:?}\nidx:{:#x}\n----------------------------\n", tbl, idx);
	} else {
		kpanic!("-------- SEGMENT NOT PRESENT --------\nno error code\n----------------------------\n");
	}

}

extern "x86-interrupt" fn page_fault_handler(sf:InterruptStackFrame, error_code: PageFaultErrorCode) {
	use x86_64::registers::control::Cr2;
	let cr2 = Cr2::read_raw();

	match try_handle_page_fault(cr2, error_code) {
		Ok(_) => {}
		Err(e) => {
			ksprint!("-------- PAGE FAULT --------\n");
			ksprint!("err: {}\n", e);
			ksprint!("cr2: {:#x}\n", cr2);
			ksprint!("code: {}\n", error_code.bits());
			ksprint!("rip: {:#x}\n", sf.instruction_pointer.as_u64());
			ksprint!("cs: {:#x}\n", sf.code_segment.0);
			ksprint!("----------------------------\n");
			loop {
				unsafe { core::arch::asm!("hlt") }
			}
		}
	}
}


fn access_allowed_by_vma(vma: &VirtualMemoryArea, error_code: PageFaultErrorCode) -> bool {
	if vma.prot.is_empty() {
		return false;
	}
	if error_code.contains(PageFaultErrorCode::CAUSED_BY_WRITE)
		&& !vma.prot.contains(MmapProt::PROT_WRITE)
	{
		return false;
	}
	if error_code.contains(PageFaultErrorCode::INSTRUCTION_FETCH)
		&& !vma.prot.contains(MmapProt::PROT_EXEC)
	{
		return false;
	}
	if !error_code.contains(PageFaultErrorCode::CAUSED_BY_WRITE)
		&& !error_code.contains(PageFaultErrorCode::INSTRUCTION_FETCH)
		&& !vma.prot.contains(MmapProt::PROT_READ)
	{
		return false;
	}
	true
}

//If page is mapped, check the flags
//if page is not mapped, try map
//if page invalid, return error and panic
//If any remediation failed, return error and panic
fn try_handle_page_fault(cr2: u64, error_code: PageFaultErrorCode) -> Result<(), &'static str> {
	use x86_64::structures::paging::{PageTableFlags, mapper::TranslateResult};

	let virt = VirtAddr::new(cr2);
	let page: Page<Size4KiB> = Page::containing_address(virt);

	let is_user_fault = error_code.contains(PageFaultErrorCode::USER_MODE);
	let is_user_va = is_user_fault
		|| (cr2 >= MMAP_RANGE_START && cr2 < MMAP_RANGE_END);

	if is_user_va {
		let vmas = get_proc_vmas().ok_or("no active process VMAMap")?;
		let pml4_virt = get_proc_pml4_addr().ok_or("no active process PML4")?;
		let pml4_phys = virt_to_phys(pml4_virt);

		if let Some(vma) = vmas.find_containing(cr2) {
			if !access_allowed_by_vma(vma, error_code) {
				ksprint!("vma range={:#x}..{:#x} prot={:?} err_code={:#x}\n",
					vma.start, vma.end, vma.prot, error_code.bits());
				return Err("page fault violates VirtualMemoryArea permissions");
			}

			let (frame, already_mapped) = match translate_in_pml4(pml4_phys, page)
				.map_err(|_| "walk error")?
			{
				TranslateResult::Mapped { frame: MappedFrame::Size4KiB(frame), .. } => (frame, true),
				TranslateResult::Mapped { frame: _, .. } => {
					return Err("unsupported huge page in process pml4");
				}
				TranslateResult::NotMapped => {
					let frame = if let Some(file) = &vma.file {
						let file_off = vma.offset + (cr2 - vma.start);
						allocate_and_fill_from_file(file, file_off)
							.map_err(|_| "failed to populate file-backed page")?
					} else {
						let phys_addr = PhysAllocator::allocate_n_frame(1)
							.ok_or("out of physical memory")?;
						let frame = PhysFrame::<Size4KiB>::from_start_address(phys_addr)
							.map_err(|_| "invalid physical frame address")?;
						zero_phys_frame(frame);
						frame
					};
					(frame, false)
				}
				TranslateResult::InvalidFrameAddress(_) => {
					return Err("invalid frame address in process page table");
				}
			};

			let flags = prot_to_page_flags(vma.prot);
			if already_mapped {
				unsafe {
					set_page_flags_in_pml4(pml4_phys, page, flags)
						.map_err(|_| "failed to update page flags")?;
				}
			} else {
				unsafe {
					map_in_pml4(pml4_phys, page, frame, flags, &mut || {
						PhysAllocator::allocate_frame(&mut PhysAllocator)
					}).map_err(|_| "failed to map page in process PML4")?;
				}
			}
			tbl_flush_page(page.start_address());
			return Ok(());
		}
		if is_user_fault {
			return Err("usermode access to unmapped address");
		}
		return Err("kernel access to unmapped user address");
	}

	let mapper = KERNEL_MAPPER.lock();
	match mapper.translate(virt) {
		TranslateResult::Mapped { frame: _, offset: _, flags } => {
			if !flags.contains(PageTableFlags::PRESENT) { return Err("Page not present"); }
			if !flags.contains(PageTableFlags::WRITABLE)
				&& error_code.contains(PageFaultErrorCode::CAUSED_BY_WRITE) {
				return Err("Tried to write on a page not marked writable");
			}
			if !flags.contains(PageTableFlags::USER_ACCESSIBLE) && is_user_fault {
				return Err("Usermode access to kernel page");
			}
			if flags.contains(PageTableFlags::NO_EXECUTE)
				&& error_code.contains(PageFaultErrorCode::INSTRUCTION_FETCH) {
				return Err("Tried to execute code on NXE page");
			}
			return Err("unknown page fault");
		}
		TranslateResult::NotMapped => {
			if KERNEL_DYNAMIC_MEM_RANGE.contains(virt.as_u64()) {
				return Err("access to unmapped page in kernel dynamic range");
			}
			return Err("access to unmapped page");
		}
		TranslateResult::InvalidFrameAddress(_) => return Err("invalid frame address"),
	}
}


extern "x86-interrupt" fn double_fault_handler(
	_sf: InterruptStackFrame, _e: u64) -> !
{

	kpanic!("DOUBLE FAULT !");
}

extern "x86-interrupt" fn invalid_opcode_handler(
	sf: InterruptStackFrame)
{
	kpanic!("INVALID OPCODE !\n {:#?}", sf);
}

extern "x86-interrupt" fn gpf_handler(
	sf: InterruptStackFrame, err: u64)
{
	ksprint!("-------- # GPF # --------\n");
	ksprint!("code: {:#x}\n", err);
	ksprint!("rip: {:#x}\n", sf.instruction_pointer.as_u64());
	ksprint!("rsp: {:#x}\n", sf.stack_pointer.as_u64());
	ksprint!("cs: {:#x}\n", sf.code_segment.0);
	ksprint!("----------------------------\n");
	loop {
		unsafe { core::arch::asm!("hlt") }
	}

	kpanic!("GENERAL PROTECTION FAULT ! {err}\n");
}

extern "x86-interrupt" fn debug_handler(sf: InterruptStackFrame) {
	use x86_64::registers::debug::Dr6;
	ksprint!("-------- #DB (debug) --------\n");
	ksprint!("rip: {:#x}\n", sf.instruction_pointer.as_u64());
	ksprint!("cs: {:#x}\n", sf.code_segment.0);
	ksprint!("rflags: {:#x}\n", sf.cpu_flags.bits());
	ksprint!("dr6: {:#x}\n", Dr6::read().bits());
	ksprint!("----------------------------\n");
	loop {
		unsafe { core::arch::asm!("hlt") }
	}
}

extern "x86-interrupt" fn breakpoint_handler(
	_sf: InterruptStackFrame)
{
	let mut regs = [0u64; 16];
	unsafe {
		asm!(
			"mov [{0} + 0], rax",
			"mov [{0} + 8], rbx",
			"mov [{0} + 16], rcx",
			"mov [{0} + 24], rdx",
			"mov [{0} + 32], rsi",
			"mov [{0} + 40], rdi",
			"mov [{0} + 48], rbp",
			"mov [{0} + 56], rsp",
			"mov [{0} + 64], r8",
			"mov [{0} + 72], r9",
			"mov [{0} + 80], r10",
			"mov [{0} + 88], r11",
			"mov [{0} + 96], r12",
			"mov [{0} + 104], r13",
			"mov [{0} + 112], r14",
			"mov [{0} + 120], r15",
			in(reg) regs.as_mut_ptr(),
			options(nostack, preserves_flags)
    	);
	}
		ksprint!("=== REGISTER DUMP ===\n");
		ksprint!("RAX: {:#x}  RBX: {:#x}\n", regs[0], regs[1]);
		ksprint!("RCX: {:#x}  RDX: {:#x}\n", regs[2], regs[3]);
		ksprint!("RSI: {:#x}  RDI: {:#x}\n", regs[4], regs[5]);
		ksprint!("RBP: {:#x}  RSP: {:#x}\n", regs[6], regs[7]);
		ksprint!("R8 : {:#x}  R9 : {:#x}\n", regs[8], regs[9]);
		ksprint!("R10: {:#x}  R11: {:#x}\n", regs[10], regs[11]);
		ksprint!("R12: {:#x}  R13: {:#x}\n", regs[12], regs[13]);
		ksprint!("R14: {:#x}  R15: {:#x}\n", regs[14], regs[15]);
		ksprint!("=====================\n");
	loop {}
}

#[unsafe(no_mangle)]
extern "x86-interrupt" fn idt_timer_interrupt_handler(_stack_frame: InterruptStackFrame) {
	crate::scheduler::tick();
	crate::interrupts::timer_interrupt_handler();
	tick_from_pit_hz(PIT_HZ as u64);
	if let Some(lapic) = LAPIC.lock().as_mut() {
		unsafe { 
			lapic.eoi();
		}
	}
	reschedule()
}

#[unsafe(no_mangle)]
extern "x86-interrupt" fn idt_kbd_interrupt_handler(_stack_frame: InterruptStackFrame) {
	crate::interrupts::keyboard_interrupt_handler();
	if let Some(lapic) = LAPIC.lock().as_mut() {
		unsafe { 
			lapic.eoi();
		}
	}
}
#[unsafe(no_mangle)]
extern "x86-interrupt" fn idt_mouse_interrupt_handler(_stack_frame: InterruptStackFrame) {
	crate::interrupts::mouse_interrupt_handler();
	if let Some(lapic) = LAPIC.lock().as_mut() {
		unsafe { 
			lapic.eoi();
		}
	}
}


extern "x86-interrupt" fn idt_nvme_interrupt_handler (_stack_frame: InterruptStackFrame) {
	crate::drivers::block::nvme::interrupt_service();
	if let Some(lapic) = LAPIC.lock().as_mut() {
		unsafe { 
			lapic.eoi();
		}
	}
}

pub fn init() {
	IDT.load();
	klog!("IDT init done")
}


fn dump_ring3_fault(kind: &str, stack_frame: &InterruptStackFrame, cr2: Option<u64>, err_code: Option<u64>) {
	let pid = crate::scheduler::CURRENT_PID.load(Ordering::Relaxed);
	let (pml4_frame, _) = Cr3::read();
	let cr3 = pml4_frame.start_address().as_u64();

	let rsp = stack_frame.stack_pointer.as_u64();
	let rip = stack_frame.instruction_pointer.as_u64();

	crate::klog!(
		"[R3 {}] pid={} cr3={:#x} rip={:#x} rsp={:#x} cr2={:?} err={:?}",
		kind,
		pid,
		cr3,
		rip,
		rsp,
		cr2,
		err_code,
	);
}

#[repr(C)]
pub struct SavedGprs {
	pub r15: u64,
	pub r14: u64,
	pub r13: u64,
	pub r12: u64,
	pub r11: u64,
	pub r10: u64,
	pub r9: u64,
	pub r8: u64,
	pub rbp: u64,
	pub rdi: u64,
	pub rsi: u64,
	pub rdx: u64,
	pub rcx: u64,
	pub rbx: u64,
	pub rax: u64,
}

pub fn log_fault_regs(
	kind: &str,
	stack_frame: &InterruptStackFrame,
	gprs: Option<&SavedGprs>,
	cr2: Option<u64>,
	err_code: Option<u64>,
) {
	let pid = crate::scheduler::CURRENT_PID.load(Ordering::Relaxed);
	let (pml4_frame, _) = Cr3::read();
	let cr3 = pml4_frame.start_address().as_u64();
	let rip = stack_frame.instruction_pointer.as_u64();
	let rsp = stack_frame.stack_pointer.as_u64();

	if let Some(g) = gprs {
		crate::klog!(
			"[R3 {}] pid={} cr3={:#x} rip={:#x} rsp={:#x} cr2={:?} err={:?} rdi={:#x} rsi={:#x} rdx={:#x}",
			kind,
			pid,
			cr3,
			rip,
			rsp,
			cr2,
			err_code,
			g.rdi,
			g.rsi,
			g.rdx,
		);
	} else {
		dump_ring3_fault(kind, stack_frame, cr2, err_code);
	}
}