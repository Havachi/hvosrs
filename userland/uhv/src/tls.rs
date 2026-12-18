use core::ffi::c_void;


unsafe extern "C" {
	static __ehdr_start: c_void;
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Elf64Header {
	pub e_ident: [u8; 16],
	pub e_type: u16,
	pub e_machine: u16,
	pub e_version: u32,
	pub e_entry: u64,
	pub e_phoff: u64,
	pub e_shoff: u64,
	pub e_flags: u32,
	pub e_ehsize: u16,
	pub e_phentsize: u16,
	pub e_phnum: u16,
	pub e_shentsize: u16,
	pub e_shnum: u16,
	pub e_shstrndx: u16,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Elf64Phdr {
	pub p_type: u32,
	pub p_flags: u32,
	pub p_offset: u64,
	pub p_vaddr: u64,
	pub p_paddr: u64,
	pub p_filesz: u64,
	pub p_memsz: u64,
	pub p_align: u64,
}


fn get_ehdr_start_ptr() -> *const u8 {
	(&raw const __ehdr_start).cast::<u8>()
}

pub unsafe fn make_tls() -> (u64, u64) {
	let ehdr = get_ehdr_start_ptr() as *const Elf64Header;
	let phdrs = unsafe { get_ehdr_start_ptr().add((*ehdr).e_phoff as usize) } as *const Elf64Phdr;
	let mut tls = None;
	for i in 0..(unsafe { *ehdr }).e_phnum as usize {
		let ph = unsafe { &*phdrs.add(i) };
		if ph.p_type == 7 {
			tls = Some(ph);
			break;
		}
	}
	let Some(ph) = tls else { return (0, 0);};
	let align = (*ph).p_align.max(1) as usize;
	let memsz = (*ph).p_memsz as usize;
	let filesz = (*ph).p_filesz as usize;
	let aligned = memsz.div_ceil(align) * align;
	let raw = crate::mmap(
		0, 
		(aligned + align + 8) as u64, 
		(crate::MmapProt::PROT_READ | crate::MmapProt::PROT_WRITE).bits() as u64, 
		(crate::MmapFlags::MAP_PRIVATE | crate::MmapFlags::MAP_ANONYMOUS).bits() as u64,
		-1,
		0
	);
	if raw < 0 { return (0, 0);}
	let image = (raw as usize).div_ceil(align) * align;
	unsafe { core::ptr::copy_nonoverlapping((*ph).p_vaddr as *const u8, image as *mut u8, filesz) };
	if memsz > filesz {
		unsafe { core::ptr::write_bytes((image + filesz) as *mut u8, 0, memsz - filesz) };
	}
	let tp = image + aligned;
	unsafe { (tp as *mut u64).write(tp as u64) };
	(tp as u64, (aligned + align + 8) as u64)
}
