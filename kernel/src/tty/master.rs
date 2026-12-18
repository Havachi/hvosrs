use alloc::{collections::VecDeque, sync::Arc, vec::Vec};

use core::sync::atomic::Ordering;

use crate::{errno::KernelErrors, fs::devtmpfs::makedev, scheduler::{queue_fd_wake, wake_by_blockedby}, tty::pty::{LineDiscipline, Pty}, vfs::{InodeId, Stat, dentry::VfsDentry, file::S_IFCHR, inode::{Inode, NEXT_INO, ReadWait, VfsInodeType}}};
pub const TIOCGPTN:   u32 = 0x80045430;
pub const TIOCGWINSZ: u32 = 0x5413;
pub const TIOCSWINSZ: u32 = 0x5414;

#[derive(Debug)]
pub struct PtyMasterInode{
	id: InodeId,
	pty: Arc<Pty>
}

impl PtyMasterInode {
	pub fn new(pty: Arc<Pty>) -> Self {
		Self {
			id: NEXT_INO.fetch_add(1, core::sync::atomic::Ordering::Relaxed),
			pty,
		}
	}
	pub fn pty(&self) -> &Arc<Pty> { &self.pty }
}

impl Inode for PtyMasterInode {
	fn id(&self) -> InodeId { self.id }
	fn is_dir(&self) -> bool { false }
	fn is_file(&self) -> bool { true }
	fn itype(&self) -> VfsInodeType { VfsInodeType::CharDev }
	fn len(&self) -> usize { 0 }
	fn stat(&self) -> Result<Stat, KernelErrors> { 
		Ok(Stat {
			st_rdev: makedev(136, self.pty.index as u16),
			st_mode: S_IFCHR | 0o620,
			st_ino: self.id(),
			..Default::default()
		})
	}

	fn read_wait(&self) -> ReadWait {
		ReadWait::PtyMaster(self.pty.index)
	}

	fn read_at(self: Arc<Self>, _: u64, buf: &mut [u8]) -> Result<usize, KernelErrors> {
		let mut q = self.pty.slave_to_master.lock();
		if q.is_empty() {
			if self.pty.slave_opened.load(Ordering::Acquire) && self.pty.slave_fds.load(Ordering::Acquire) == 0 {
				return Ok(0);
			}
			return Err(KernelErrors::EAGAIN);
		}
		let mut n = 0;
		while n < buf.len() {
			if let Some(b) = q.pop_front() {
				buf[n] = b;
				n += 1;
			} else {
				break;
			}
		}
		Ok(n)
	}
	
	fn write_at(self: Arc<Self>, _: u64, buf: &[u8]) -> Result<usize, KernelErrors> {
		let mut ldisc = self.pty.ldisc.lock();
		let mut out = self.pty.slave_to_master.lock();
		for &b in buf {
			process_master_input(&mut ldisc, b, &mut out);
		}
		drop(ldisc);
		drop(out);
		wake_by_blockedby(crate::scheduler::process::BlockedBy::PtySlaveRead { pty_index: self.pty.index });
		Ok(buf.len())
	}

	fn ioctl(self: Arc<Self>, request: u32, _: u32, buf: &mut [u8]) -> Result<(), KernelErrors> {
		match request {
			TIOCGPTN => {
				if buf.len() < 4 { return Err(KernelErrors::EINVAL); }
				buf[0..4].copy_from_slice(&self.pty.index.to_le_bytes());
				Ok(())
			}
			TIOCGWINSZ => {
				if buf.len() < 8 { return Err(KernelErrors::EINVAL); }
				let ws = self.pty.winsize.lock();
				buf[0..2].copy_from_slice(&ws.rows.to_le_bytes());
				buf[2..4].copy_from_slice(&ws.cols.to_le_bytes());
				buf[4..6].copy_from_slice(&ws.xpixel.to_le_bytes());
				buf[6..8].copy_from_slice(&ws.ypixel.to_le_bytes());
				Ok(())
			}
			TIOCSWINSZ => {
				if buf.len() < 8 { return Err(KernelErrors::EINVAL); }
				let mut ws = self.pty.winsize.lock();
				ws.rows = u16::from_le_bytes([buf[0], buf[1]]);
				ws.cols = u16::from_le_bytes([buf[2], buf[3]]);
				ws.xpixel = u16::from_le_bytes([buf[4], buf[5]]);
				ws.ypixel = u16::from_le_bytes([buf[6], buf[7]]);

				Ok(())
			}
			_=> Err(KernelErrors::ENOTTY)
		}
	}

	fn lookup(self: Arc<Self>, _: &str, _: Option<Arc<VfsDentry>>)	-> Result<Arc<VfsDentry>, KernelErrors> { Err(KernelErrors::EINVAL) }
	fn create(self: Arc<Self>, _: &str, _: u16) -> Result<Arc<dyn Inode>, KernelErrors> { Err(KernelErrors::EINVAL) }
	fn mknod(self: Arc<Self>, _: &str, _: u16, _: crate::vfs::inode::DeviceId) -> Result<(), KernelErrors> { Err(KernelErrors::EINVAL) }
	fn mkdir(self: Arc<Self>, _: &str, _: u16) -> Result<Arc<dyn Inode>, KernelErrors> { Err(KernelErrors::EINVAL) }
	fn statfs(&self) -> Result<crate::vfs::superblock::Statfs, KernelErrors> { Err(KernelErrors::EINVAL) }
	fn getdents(&self, _: &mut u64, _: usize) -> Result<Vec<u8>, KernelErrors> { Err(KernelErrors::EINVAL) }
	fn set_len(&self, _: usize) -> Result<(), KernelErrors> { Err(KernelErrors::EINVAL) }

	fn on_fd_installed(self: Arc<Self>, _: u64) {
		self.pty.master_fds.fetch_add(1, Ordering::Release);
	}

	fn on_fd_removed(self: Arc<Self>, _: u64) {
		let prev = self.pty.master_fds.fetch_sub(1, Ordering::AcqRel);
		if prev == 1 {
			queue_fd_wake(crate::scheduler::process::BlockedBy::PtySlaveRead { pty_index: self.pty.index });
		}
	}
}


fn process_master_input(ldisc: &mut LineDiscipline, b: u8, out: &mut VecDeque<u8>) {
	if ldisc.raw {
		ldisc.completed.push_back(b);
		return;
	}
	match b {
		b'\n' | b'\r' => {
			ldisc.completed.push_back(b'\n');
			out.push_back(b'\r');
			out.push_back(b'\n');
		}
		0x7F | 0x08 => {
			if ldisc.input.pop_back().is_some() {
				out.push_back(0x08);
				out.push_back(b' ');
				out.push_back(0x08);
			}
		}

		0x03 => {
			ldisc.input.clear();
			ldisc.completed.push_back(0x03);
			out.push_back(b'^');
			out.push_back(b'C');
			out.push_back(b'\r');
			out.push_back(b'\n');
		}

		0x04 => {
			if ldisc.input.is_empty() {
				//EOF, should close master
			} else {
				while let Some(c) = ldisc.input.pop_front() {
					ldisc.completed.push_back(c);
				}
			}
		}

		0x20..=0x7e => {
			ldisc.input.push_back(b);
			out.push_back(b);
		}

		_ => {
			ldisc.input.push_back(b);
		}
	}
}