use alloc::sync::Arc;

use crate::{
	drivers::keyboard::pop_input_event, errno::KernelErrors, fs::devtmpfs::makedev,
	vfs::{self, InodeId, file::S_IFCHR, inode::{Inode, VfsInodeType}},
};

#[derive(Debug)]
pub struct EventInode {
	id: InodeId,
}

impl Inode for EventInode {
	fn id(&self) -> InodeId { self.id }

	fn stat(&self) -> Result<crate::vfs::Stat, KernelErrors> {
		Ok(vfs::Stat {
			st_rdev: makedev(13, 64),
			st_mode: S_IFCHR | 0o666,
			st_ino: self.id(),
			..Default::default()
		})
	}

	fn is_dir(&self) -> bool { false }
	fn is_file(&self) -> bool { true }
	fn itype(&self) -> VfsInodeType { VfsInodeType::CharDev }
	fn len(&self) -> usize { 0 }
	fn reset(&self) {}

	fn read_at(self: Arc<Self>, _: u64, buf: &mut [u8]) -> Result<usize, KernelErrors> {
		const EVENT_LEN: usize = 2;
		if buf.len() < EVENT_LEN {
			return Ok(0);
		}
		let mut n = 0;
		while n + EVENT_LEN <= buf.len() {
			match pop_input_event() {
				Ok(event) => {
					buf[n] = event.key;
					buf[n + 1] = event.pressed;
					n += EVENT_LEN;
				}
				Err(KernelErrors::EAGAIN) => {
					if n == 0 {
						return Err(KernelErrors::EAGAIN);
					}
					return Ok(n);
				}
				Err(err) => return Err(err),
			}
		}
		Ok(n)
	}

	fn write_at(self: Arc<Self>, _: u64, _: &[u8]) -> Result<usize, KernelErrors> {
		Err(KernelErrors::EINVAL)
	}

	fn statfs(&self) -> Result<crate::vfs::superblock::Statfs, KernelErrors> {
		Err(KernelErrors::EINVAL)
	}

	fn lookup(self: Arc<Self>, _: &str, _: Option<Arc<crate::vfs::dentry::VfsDentry>>) -> Result<Arc<crate::vfs::dentry::VfsDentry>, KernelErrors> {
		Err(KernelErrors::EINVAL)
	}

	fn create(self: Arc<Self>, _: &str, _: u16) -> Result<Arc<dyn Inode>, KernelErrors> {
		Err(KernelErrors::EINVAL)
	}

	fn mknod(self: Arc<Self>, _: &str, _: u16, _: crate::vfs::inode::DeviceId) -> Result<(), KernelErrors> {
		Err(KernelErrors::EINVAL)
	}

	fn mkdir(self: Arc<Self>, _: &str, _: u16) -> Result<Arc<dyn Inode>, KernelErrors> {
		Err(KernelErrors::EINVAL)
	}

	fn readdir(self: Arc<Self>, _: u64) -> Result<Option<crate::vfs::dentry::VfsDirent>, KernelErrors> {
		Err(KernelErrors::EINVAL)
	}

	fn getdents(&self, _: &mut u64, _: usize) -> Result<alloc::vec::Vec<u8>, KernelErrors> {
		Err(KernelErrors::EINVAL)
	}
}

pub fn event0() -> Arc<EventInode> {
	Arc::new(EventInode {
		id: vfs::inode::NEXT_INO.fetch_add(1, core::sync::atomic::Ordering::Relaxed),
	})
}
