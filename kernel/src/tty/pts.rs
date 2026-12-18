use alloc::{collections::BTreeMap, sync::Arc, vec::Vec};
use spin::Mutex;

use core::sync::atomic::Ordering;

use crate::{errno::KernelErrors, fs::devtmpfs::makedev, scheduler::{queue_fd_wake, wake_by_blockedby}, tty::pty::Pty, vfs::{InodeId, Stat, dentry::VfsDentry, file::S_IFCHR, inode::{Inode, NEXT_INO, ReadWait, VfsInodeType}}};

#[derive(Debug)]
pub struct PtsDirInode {
	id: InodeId,
	children: Mutex<BTreeMap<u32, Arc<PtySlaveInode>>>
}

impl PtsDirInode {
	pub fn new() -> Self {
		Self {
			id: NEXT_INO.fetch_add(1, core::sync::atomic::Ordering::Relaxed),
			children: Mutex::new(BTreeMap::new())
		}
	}

	pub fn add_slave(&self, index: u32, pty: Arc<Pty>) {
		let slave = Arc::new(PtySlaveInode::new(pty));
		self.children.lock().insert(index, slave);
	}

	pub fn remove_slave(&self, index: u32) {
		self.children.lock().remove(&index);
	}
}

pub static PTS_DIR: spin::Once<Arc<PtsDirInode>> = spin::Once::new();

pub fn pts_dir() -> &'static Arc<PtsDirInode> {
	PTS_DIR.call_once(|| Arc::new(PtsDirInode::new()))
}

impl Inode for PtsDirInode {
	fn id(&self) -> InodeId { self.id }
	fn is_dir(&self) -> bool { true }
	fn is_file(&self) -> bool { false }
	fn itype(&self) -> VfsInodeType { VfsInodeType::Directory }
	fn len(&self) -> usize {0}
	fn stat(&self) -> Result<Stat, KernelErrors> {
		Ok(Stat {
			st_rdev: makedev(0, 0),
			st_mode: 0o040755,
			st_ino: self.id(),
			..Default::default()
		})
	}
	fn lookup(self: Arc<Self>, name: &str, parent: Option<Arc<VfsDentry>>)	-> Result<Arc<VfsDentry>, KernelErrors> {
		let index: u32 = name.parse().map_err(|_| KernelErrors::ENOENT)?;
		let children = self.children.lock();
		let inode = children.get(&index).ok_or(KernelErrors::ENOENT)?.clone();
		Ok(Arc::new(VfsDentry::from_name(name, inode as Arc<dyn Inode>, parent)?))
	}
	fn getdents(&self, offset: &mut u64, max_bytes: usize) -> Result<alloc::vec::Vec<u8>, KernelErrors> {
		let children = self.children.lock();
		let mut out = Vec::new();
		let mut idx = *offset as u32;

		for (&key, inode) in children.iter().skip(idx as usize) {
			let name = alloc::format!("{}", key);
			let name_bytes = name.as_bytes();
			let name_len = name_bytes.len();
			let reclen = (19+name_len+8) & !7;
			if out.len() + reclen > max_bytes {
				break ;
			}
			out.extend_from_slice(&inode.id().to_le_bytes());
			out.extend_from_slice(&(idx as i64 + 1).to_le_bytes());
			out.extend_from_slice(&(reclen as u16).to_le_bytes());
			out.push(4);
			out.extend_from_slice(name_bytes);
			out.push(0);
			while out.len() % 8 != 0 { out.push(0);}
			idx += 1;
		}

		*offset = idx as u64;
		Ok(out)
	}
	
	fn create(self: Arc<Self>, _: &str, _: u16) -> Result<Arc<dyn Inode>, KernelErrors> {Err(KernelErrors::EINVAL)}
	fn mknod(self: Arc<Self>, _: &str, _: u16, _: crate::vfs::inode::DeviceId) -> Result<(), KernelErrors> {Err(KernelErrors::EINVAL)}
	fn mkdir(self: Arc<Self>, _: &str, _: u16) -> Result<Arc<dyn Inode>, KernelErrors> {Err(KernelErrors::EINVAL)}
	fn read_at(self: Arc<Self>, _: u64, _: &mut[u8]) -> Result<usize, KernelErrors> {Err(KernelErrors::EINVAL)}
	fn write_at(self: Arc<Self>, _: u64, _: &[u8]) -> Result<usize, KernelErrors> {Err(KernelErrors::EINVAL)}
	fn statfs(&self) -> Result<crate::vfs::superblock::Statfs, KernelErrors> {Err(KernelErrors::EINVAL)}
	fn set_len(&self, _: usize) -> Result<(), KernelErrors> { Err(KernelErrors::EINVAL) }
}

#[derive(Debug)]
pub struct PtySlaveInode{
	id: InodeId,
	pty: Arc<Pty>
}

impl PtySlaveInode {
	pub fn new(pty: Arc<Pty>) -> Self {
		Self {
			id: NEXT_INO.fetch_add(1, core::sync::atomic::Ordering::Relaxed),
			pty,
		}
	}
}

impl Inode for PtySlaveInode {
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
		ReadWait::PtySlave(self.pty.index)
	}

	fn read_at(self: Arc<Self>, _: u64, buf: &mut[u8]) -> Result<usize, KernelErrors> {
		let mut ldisc = self.pty.ldisc.lock();
		if ldisc.completed.is_empty() {
			if self.pty.master_fds.load(Ordering::Acquire) == 0 {
				return Ok(0);
			}
			return Err(KernelErrors::EAGAIN);
		}
		let mut n = 0;
		while n < buf.len() {
			if let Some(b) = ldisc.completed.pop_front() {
				buf[n] = b;
				n += 1;
			} else {
				break;
			}
		}
		Ok(n)
	}

	fn write_at(self: Arc<Self>, _: u64, buf: &[u8]) -> Result<usize, KernelErrors> {
		let mut q = self.pty.slave_to_master.lock();
		for &b in buf {
			if q.len() < 4096 {
				q.push_back(b);
			}
		}

		drop(q);
		wake_by_blockedby(crate::scheduler::process::BlockedBy::PtyMasterRead { pty_index: self.pty.index });
		Ok(buf.len())
	}
	
	fn lookup(self: Arc<Self>, _: &str, _: Option<Arc<VfsDentry>>)	-> Result<Arc<VfsDentry>, KernelErrors> { Err(KernelErrors::EINVAL) }
	fn create(self: Arc<Self>, _: &str, _: u16) -> Result<Arc<dyn Inode>, KernelErrors> { Err(KernelErrors::EINVAL) }
	fn mknod(self: Arc<Self>, _: &str, _: u16, _: crate::vfs::inode::DeviceId) -> Result<(), KernelErrors> { Err(KernelErrors::EINVAL) }
	fn mkdir(self: Arc<Self>, _: &str, _: u16) -> Result<Arc<dyn Inode>, KernelErrors> { Err(KernelErrors::EINVAL) }
	fn statfs(&self) -> Result<crate::vfs::superblock::Statfs, KernelErrors> { Err(KernelErrors::EINVAL) }
	fn getdents(&self, _: &mut u64, _: usize) -> Result<Vec<u8>, KernelErrors> { Err(KernelErrors::EINVAL) }
	fn set_len(&self, _: usize) -> Result<(), KernelErrors> { Err(KernelErrors::EINVAL) }

	fn on_fd_installed(self: Arc<Self>, _: u64) {
		self.pty.slave_opened.store(true, Ordering::Release);
		self.pty.slave_fds.fetch_add(1, Ordering::Release);
	}

	fn on_fd_removed(self: Arc<Self>, _: u64) {
		let prev = self.pty.slave_fds.fetch_sub(1, Ordering::AcqRel);
		if prev == 1 {
			queue_fd_wake(crate::scheduler::process::BlockedBy::PtyMasterRead { pty_index: self.pty.index });
		}
	}
}

