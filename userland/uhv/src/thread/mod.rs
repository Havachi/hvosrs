use core::arch::asm;

use alloc::boxed::Box;

use crate::{MmapFlags, MmapProt, clone, exit, mmap, munmap, waitid};



pub type ThreadId = u32;

pub struct Thread {
	id: ThreadId
}

impl Thread {
	pub fn new() -> Self {


		Self {
			id: 0
		}
	}
}


pub struct JoinHandle {
	tid: u64,
	stack_base: u64,
	stack_len: u64,
	tls_base: u64,
	tls_len: u64,
}

impl JoinHandle {
	pub fn join(self) -> i64 {
		let ret = waitid(1, self.tid, 0, 0);
		munmap(self.stack_base, self.stack_len);
		munmap(self.tls_base, self.tls_len);
		ret
	}
}

pub fn spawn<F>(f: F) -> Result<JoinHandle, i64>
where 
	F: FnOnce() + Send + 'static,
{
	let stack_len = 16 * 4096u64;
	let stack_base = mmap(
		0,
		stack_len,
		(MmapProt::PROT_READ | MmapProt::PROT_WRITE).bits() as u64,
		(MmapFlags::MAP_PRIVATE | MmapFlags::MAP_ANONYMOUS).bits() as u64,
		-1,
		0
	);
	let stack_top = stack_base as u64  + stack_len - 8;

	let (tls_base, tls_len) = unsafe { crate::tls::make_tls() };

	let raw_entry =  Box::<F>::into_raw(Box::new(f));
	let entry = thread_start::<F> as * const () as u64;
	unsafe { (stack_top as *mut *mut F).write(raw_entry);}
	let tid = clone(entry, stack_top, tls_base );
	if tid < 0 {
		unsafe { drop(Box::from_raw(raw_entry)); }
	}

	Ok(JoinHandle {
		tid: tid as u64,
		stack_base: stack_base as u64,
		stack_len,
		tls_base,
		tls_len,
	})
}

unsafe extern "C" fn thread_start<F>() -> !
where
	F: FnOnce() + Send + 'static
{
	let raw_ptr: *mut F = unsafe {
		let rsp: usize;
		asm!("mov {}, rsp", out(reg) rsp, options(nostack, preserves_flags));
		*(rsp as *const *mut F)
	};
	let closure = unsafe { Box::from_raw(raw_ptr) };
	closure();
	exit(0)
} 