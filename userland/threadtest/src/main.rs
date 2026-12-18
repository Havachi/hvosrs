#![no_std]
#![no_main]
#![feature(thread_local)]
extern crate alloc;
use core::sync::atomic::{AtomicU64, Ordering};
use uhv::*;

static HEAP: AtomicU64 = AtomicU64::new(0);
static MMAP_AT: AtomicU64 = AtomicU64::new(0);
static TLS_VALUE: AtomicU64 = AtomicU64::new(0);

#[thread_local]
static VALUE: AtomicU64 = AtomicU64::new(0);

#[unsafe(no_mangle)]
extern "Rust" fn main(_: isize, _: *const *const u8) -> i32 {

	VALUE.store(1, Ordering::Release);

	let handle = match thread::spawn(|| {
		let mut v = alloc::vec![0xABu8];
		HEAP.store(v.as_mut_ptr() as u64, Ordering::Release);
		core::mem::forget(v);

		let page = mmap(
			0,
			4096, 
			(MmapProt::PROT_READ | MmapProt::PROT_WRITE).bits() as u64,
			(MmapFlags::MAP_PRIVATE | MmapFlags::MAP_ANONYMOUS).bits() as u64,
			-1, 
			0
		);
		if page >= 0 {
			unsafe { (page as *mut u8).write(0xCD); }
			MMAP_AT.store(page as u64, Ordering::Release);
		}
		VALUE.store(2, Ordering::Release);
		TLS_VALUE.store(VALUE.load(Ordering::Acquire), Ordering::Release);
	}) {
		Ok(h) => h,
		Err(err) => {
			eprintln!("spawn failed {}", errno_to_str(err));
			return err as i32;
		}
	};

	let got = handle.join();
	if got < 0 {
		println!("wait {}", got);
		return got as i32;
	}

	let _bump = alloc::vec![0u8; 1];
	let mine_page = mmap(
		0,
		4096,
		(MmapProt::PROT_READ | MmapProt::PROT_WRITE).bits() as u64,
		(MmapFlags::MAP_PRIVATE | MmapFlags::MAP_ANONYMOUS).bits() as u64,
		-1,
		0,
	);
	let heap_b = unsafe { (HEAP.load(Ordering::Acquire) as *const u8).read() };
	let map_b = unsafe { (MMAP_AT.load(Ordering::Acquire) as *const u8).read() };
	println!(
		"heap {} map {} mine {:#x} worker {:#x} parent {} worker {}",
		heap_b,
		map_b,
		mine_page,
		MMAP_AT.load(Ordering::Acquire),
		VALUE.load(Ordering::Acquire),
		TLS_VALUE.load(Ordering::Acquire),
	);
	0
}
