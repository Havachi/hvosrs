#![no_std]
#![no_main]

use core::arch::naked_asm;

pub mod heap;
mod syscalls;
mod files;
pub mod args;
pub mod display;
pub mod input;
pub mod time;
pub mod graphics;
pub mod ioctl;
pub mod wm;
pub mod tls;
pub mod thread;
use core::time::Duration;

pub use files::*;
pub use input::*;
pub use syscalls::*;
pub use wm::*;
use bitflags::bitflags;
use crate::{args::init_args, time::{DateTime, UnixTime}};

extern crate alloc;
pub const SEEK_SET: i32 = 0;
pub const SEEK_END: i32 = 2;


pub fn print(str: &str) {
	write_str(1, str);
}

pub fn getchar() -> u8 {
	let mut b = [0u8];
	read(0, &mut b);
	b[0]
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
	eprintln!("userland panic\n");
	exit(1);
}

pub struct Stdout;

impl core::fmt::Write for Stdout {
	fn write_str(&mut self, s: &str) -> core::fmt::Result {
		let ret = write(1, s.as_bytes());
		if ret < 0 {
			eprintln!("write: {}", errno_to_str(ret));
			return Err(core::fmt::Error)
		}
		Ok(())
	}
}

pub struct Stderr;

impl core::fmt::Write for Stderr {
	fn write_str(&mut self, s: &str) -> core::fmt::Result {
		write(2, s.as_bytes());
		Ok(())
	}
}

pub fn _print(args: core::fmt::Arguments) {
	use core::fmt::Write;
	let _ = Stdout.write_fmt(args);
}

pub fn _eprint(args: core::fmt::Arguments) {
	use core::fmt::Write;
	let _ = Stderr.write_fmt(args);
}

#[macro_export]
macro_rules! print {
	($($arg:tt)*) => { $crate::_print(format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! println {
	() => { $crate::print!("\n") };
	($($arg:tt)*) => { $crate::print!("{}\n", format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! eprint {
	($($arg:tt)*) => { $crate::_eprint(format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! eprintln {
	() => { $crate::eprint!("\n") };
	($($arg:tt)*) => { $crate::eprint!("{}\n", format_args!($($arg)*)) };
}

pub fn errno_to_str(err: i64) -> &'static str {
	match err {
		-1 => "Permission Denied",
		-2 => "No such file or directory",
		-3 => "No such process",
		-4 => "Interrupted system call",
		-5 => "Input/Output error",
		-9 => "Bad file descriptor",
		-10 => "No child processes",
		-11 => "Resource temporarily unavailable",
		-12 => "Cannot allocate memory",
		-13 => "Permission Denied",
		-14 => "Bad address",
		-15 => "Block device required",
		-16 => "Ressource or device busy",
		-17 => "File Exist",
		-19 => "No such device",
		-20 => "Not a directory",
		-21 => "Is a directory",
		-22 => "Invalid argument",
		-23 => "File table overflow ",
		-24 => "Too many open files",
		-25 => "Inappropriate ioctl for device",
		-27 => "File too large",
		-28 => "No space left on device",
		-32 => "Broken pipe",
		-38 => "Function not implemented",
		-62 => "Timer expired",
		-110 => "Connection timed out",
		_ => "unknown error"
	}
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SysTime {
	pub millis: u64
}

pub fn now() -> Result<(), i64> {
	let mut time = SysTime { ..Default::default() }; 
	sys_clock_gettime(0, &mut time);
	let unix = UnixTime::from(time) + Duration::from_secs_f32(2.0);
	let dt = DateTime::from_unixtime(unix);
	println!("{}",dt);
	return Ok(());
}

impl From<SysTime> for UnixTime {
	fn from(value: SysTime) -> Self {
		Self { ms: value.millis }
	}
}




unsafe extern "Rust" {
	fn 
	main(argc: isize, argv: *const *const u8, envp: *const *const u8) -> i32;
}

/// Process entry. Must be naked: a Rust prologue would push a register and
/// make `[rsp]` the pushed value instead of the `argc` the kernel wrote.
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start() -> ! {
	naked_asm!(
		"mov rdi, [rsp]",
		"lea rsi, [rsp + 8]",
		"call {rust_start}",
		"ud2",
		rust_start = sym rust_start,
	);
}

unsafe extern "C" fn rust_start(argc: isize, argv: *const *const u8) -> ! {
	unsafe {
		// The kernel lays out [argc][argv...][NULL][envp...][NULL].
		let envp = argv.add(argc.max(0) as usize + 1);
		init_args(argc, argv, envp);
		let (tp, _) = crate::tls::make_tls();
		if tp != 0 {
			arch_prctl(0x1002, tp);
		}
		let code = main(argc, argv, envp);
		exit(code as u32);
	}
}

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

pub const FBIOGET_VSCREENINFO: u64 = 0x4600;
pub const FBIOGET_FSCREENINFO: u64 = 0x4602;