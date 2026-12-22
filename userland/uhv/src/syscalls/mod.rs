mod macros;
use alloc::vec::Vec;
use macros::*;

mod rax;
use rax::*;

use crate::{SEEK_END, SEEK_SET, SysTime, VfsFileOpenflags, time::Timespec};

pub fn read(fd: i64, buf: &mut [u8]) -> i64 {
	unsafe { syscall3(SYS_READ, fd as u64, buf.as_mut_ptr() as u64, buf.len() as u64) }
}

pub fn read_file(path: &str) -> Result<Vec<u8>, i64> {
	let fd = open(path.as_bytes(), VfsFileOpenflags::O_RDONLY.bits() as u64);
	if fd < 0 { return Err(fd); }
	let result = read_opened_file(fd);
	close(fd);
	result
}

fn read_opened_file(fd: i64) -> Result<Vec<u8>, i64> {
	let len = lseek(fd, 0, SEEK_END);
	if len < 0 { return Err(len); }
	let ret = lseek(fd, 0, SEEK_SET);
	if ret < 0 { return Err(len); }
	let mut buf = alloc::vec![0u8; len as usize];
	let mut readd = 0;

	while readd < len {
		let ret = read(fd, &mut buf[readd as usize..len as usize]);
		if ret < 0 { return Err(ret); }
		if ret == 0 { break; }
		readd += ret;
	}
	Ok(buf)
}

pub fn write(fd: i64, buf: &[u8]) -> i64 {
	unsafe { syscall3(SYS_WRITE, fd as u64, buf.as_ptr() as u64, buf.len() as u64) }
}

pub fn write_str(fd: i64, s: &str) -> i64 {
	unsafe { syscall3(SYS_WRITE, fd as u64, s.as_ptr() as u64, s.len() as u64) }
}

pub fn open(path: &[u8], flags: u64) -> i64 {
	let buf = path_bytes_cstr(path);
	unsafe { syscall2(SYS_OPEN, buf.as_ptr() as u64, flags) }
}

pub fn close(fd: i64) {
	let _ = unsafe { syscall1(SYS_CLOSE, fd as u64) };
}

pub fn lseek(fd: i64, off: i64, whence: i32) -> i64 {
	unsafe { syscall3(SYS_LSEEK, fd as u64, off as u64, whence as u64) }
}

pub fn ioctl(fd: i64, request: u32, args: u32, buf: &mut [u8]) -> i64 {
	let ptr = if buf.is_empty() {
		0u64
	} else {
		buf.as_mut_ptr() as u64
	};
	unsafe { syscall5(SYS_IOCTL, fd as u64, request as u64, args as u64, ptr, buf.len() as u64) }
}

pub fn brk(addr: u64) -> i64 {
	unsafe { syscall1(SYS_BRK, addr as u64) }
}

pub fn sbrk(increment: u64) -> i64 {
	let old = brk(0 );
	let ret: i64 = brk((old + increment as i64) as u64);
	if ret < 0 {
		return ret;
	}
	return old;
}

pub fn getpid() -> u32 {
	unsafe { syscall0(SYS_GETPID) as u32 } 
}

pub fn clone(entry: u64, stack: u64, tls: u64) -> i64 {
	unsafe { syscall3(SYS_CLONE, entry, stack, tls)}
}

pub fn clone_with_tls(entry: u64, stack: u64) -> i64 {
	let (tp, _) = unsafe { crate::tls::make_tls() };
	clone(entry, stack, tp)
}

pub fn fork() -> i64 {
	unsafe { syscall0(SYS_FORK )}
}

pub fn execve(path: &[u8], argv: *const *const u8, envp: *const *const u8) -> i64 {
	let buf = path_bytes_cstr(path);
	unsafe { syscall3(SYS_EXECVE, buf.as_ptr() as u64, argv as u64, envp as u64) }
}

pub fn exit(code:u32) -> ! {
	unsafe { syscall1(SYS_EXIT, code as u64) };
	loop {}
}

pub fn truncate(path: &str, length: u64) -> i64 {
	let buf = path_cstr(path);
	unsafe { syscall2(SYS_TRUNCATE, buf.as_ptr() as u64, length) }
}

pub fn ftruncate(fd: i64, length: u64) -> i64 {
	unsafe { syscall2(SYS_FTRUNCATE, fd as u64, length) }
}

pub fn getdents(fd: i64, buf: &mut [u8]) -> i64 {
	unsafe { syscall3(SYS_GETDENTS, fd as u64, buf.as_mut_ptr() as u64, buf.len() as u64)}
}

pub fn chdir(path: &str) -> i64 {
	let buf = path_cstr(path);
	unsafe { syscall1(SYS_CHDIR, buf.as_ptr() as u64) }
}

pub fn mkdir(path: &str) -> i64 {
	let buf = path_cstr(path);
	let e = unsafe { syscall1(SYS_MKDIR, buf.as_ptr() as u64) };
	if e != 0 {
		return e;
	}
	return 0;
}

pub fn waitid(idtype: u64, id:u64, infop: u64, option: u64) -> i64 {
	
	unsafe {syscall4(SYS_WAITID,idtype, id, infop, option)}
}

pub fn stat(path: &str, statbuf: &mut [u8]) -> i64 {
	let buf = path_cstr(path);
	unsafe { syscall2(SYS_STAT, buf.as_ptr() as u64, statbuf.as_mut_ptr() as u64) }
}

pub fn fstat(fd: i64, statbuf: &mut [u8]) -> i64 {
	unsafe { syscall2(SYS_FSTAT, fd as u64, statbuf.as_mut_ptr() as u64) }
}

pub fn arch_prctl(op: u64, addr: u64) -> i64 {
	unsafe { syscall2(SYS_ARCH_PRCTL, op, addr) }
}

pub fn mount(device_path: &str, mount_path: &str) -> i64 {
	unsafe {syscall5(SYS_MOUNT, device_path.as_ptr() as u64, mount_path.as_ptr() as u64, 0, 0, 0)}
}

fn path_bytes_cstr(path: &[u8]) -> alloc::vec::Vec<u8> {
	let end = path.iter().position(|&b| b == 0).unwrap_or(path.len());
	let mut buf = alloc::vec::Vec::with_capacity(end + 1);
	buf.extend_from_slice(&path[..end]);
	buf.push(0);
	buf
}

fn path_cstr(path: &str) -> alloc::vec::Vec<u8> {
	let mut buf = alloc::vec::Vec::with_capacity(path.len() + 1);
	buf.extend_from_slice(path.as_bytes());
	buf.push(0);
	buf
}

pub fn sys_clock_gettime(which: u64, dt: &mut SysTime) {
	let dt_ptr = dt as *mut SysTime as u64;
	unsafe { syscall2(SYS_CLOCK_GETTIME, which, dt_ptr) };
}

pub fn pipe(fds: &mut [i32; 2]) -> i64 {
	unsafe { syscall1(SYS_PIPE, fds.as_mut_ptr() as u64) }
}

pub fn dup(oldfd: i64) -> i64 {
	unsafe { syscall1(SYS_DUP, oldfd as u64) }
}

pub fn dup2(oldfd: i64, newfd: i64) -> i64 {
	unsafe { syscall2(SYS_DUP2, oldfd as u64, newfd as u64) }
}

pub fn mmap(addr: u64, length: u64, prot: u64, flags: u64, fd: i64, offset: u64) -> i64 {
	unsafe {syscall6(SYS_MMAP, addr, length, prot, flags, fd as u64, offset)}
}

pub fn munmap(addr: u64, length: u64) -> i64 {
	unsafe { syscall2(SYS_MUNMAP, addr, length) }
}

pub fn nanosleep(sec: i64, nsec: i64) {
	let ts = Timespec {sec, nsec};
	unsafe { syscall1(SYS_NANOSLEEP, &ts as *const Timespec as u64) };
}

pub fn sleep(sec: i64) {
	nanosleep(sec, 0);
}