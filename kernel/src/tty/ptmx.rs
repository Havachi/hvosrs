use alloc::sync::Arc;

use crate::{errno::KernelErrors, fs::devtmpfs::makedev, vfs::{InodeId, Stat, file::S_IFCHR, inode::{Inode, NEXT_INO}}};

#[derive(Debug)]
pub struct PtmxInode {
	id: InodeId,
}

impl PtmxInode {
	pub fn new() -> Self {
		Self { id: NEXT_INO.fetch_add(1, core::sync::atomic::Ordering::Relaxed)}
	}
}

impl Inode for PtmxInode {
	fn is_dir(&self) -> bool {
		false
	}

	fn is_file(&self) -> bool {
		true
	}

	fn id(&self) -> InodeId {
		self.id
	}

	fn statfs(&self) -> Result<crate::vfs::superblock::Statfs, crate::errno::KernelErrors> {
		todo!()
	}

	fn len(&self) -> usize {
		0
	}

	fn stat(&self) -> Result<Stat, crate::errno::KernelErrors> {
		Ok(Stat {
			st_rdev: makedev(5, 2),
			st_mode: S_IFCHR | 0o666,
			st_ino: self.id(),
			..Default::default()
		})
	}

	fn lookup(self: alloc::sync::Arc<Self>, _: &str, _: Option<alloc::sync::Arc<crate::vfs::dentry::VfsDentry>>) -> Result<alloc::sync::Arc<crate::vfs::dentry::VfsDentry>, crate::errno::KernelErrors> {
		Err(KernelErrors::EINVAL)
	}

	fn create(self: alloc::sync::Arc<Self>, _: &str, _: u16) -> Result<alloc::sync::Arc<dyn Inode>, crate::errno::KernelErrors> {
		Err(KernelErrors::EINVAL)
	}
	fn mknod(self: alloc::sync::Arc<Self>, _: &str, _: u16, _: crate::vfs::inode::DeviceId) -> Result<(), crate::errno::KernelErrors> {
		Err(KernelErrors::EINVAL)
	}

	fn mkdir(self: alloc::sync::Arc<Self>, _: &str, _: u16) -> Result<alloc::sync::Arc<dyn Inode>, crate::errno::KernelErrors> {
		Err(KernelErrors::EINVAL)
	}

	fn read_at(self: alloc::sync::Arc<Self>, _: u64, _: &mut[u8]) -> Result<usize, crate::errno::KernelErrors> {
		Err(KernelErrors::EIO)
	}

	fn write_at(self: alloc::sync::Arc<Self>, _: u64, _: &[u8]) -> Result<usize, crate::errno::KernelErrors> {
		Err(KernelErrors::EIO)
	}
	fn itype(&self) -> crate::vfs::inode::VfsInodeType {
		crate::vfs::inode::VfsInodeType::CharDev
	}

	fn getdents(&self, _: &mut u64, _: usize) -> Result<alloc::vec::Vec<u8>, crate::errno::KernelErrors> {
		Err(KernelErrors::EINVAL)
	}
	fn ioctl(self: Arc<Self>, _request: u32, _arg: u32, _buf: &mut [u8]) -> Result<(), KernelErrors> {
		Err(KernelErrors::ENOTTY)
	}
	fn set_len(&self, _: usize) -> Result<(), KernelErrors> {
		Err(KernelErrors::EINVAL)
	}
}

pub static PTMX_INODE: spin::Once<Arc<PtmxInode>> = spin::Once::new();

pub fn ptmx_id() -> InodeId {
	PTMX_INODE.get().map(|i| i.id()).unwrap_or(u64::MAX)
}