use alloc::sync::Arc;

use crate::{errno::KernelErrors, fs::devtmpfs::makedev, vfs::{self, InodeId, file::S_IFCHR, inode::{Inode, VfsInodeType}}};


#[derive(Debug)]
pub struct FbInode {
	id: InodeId,
}


impl Inode for FbInode {






	fn id(&self) -> InodeId { self.id }









	fn stat(&self) -> Result<crate::vfs::Stat, KernelErrors> {
		Ok(vfs::Stat {
			st_rdev: makedev(29, 0),
			st_mode: S_IFCHR | 0o666,
			st_ino: self.id(),
			..Default::default()
		})
	}


	fn is_dir(&self) -> bool {false}
	fn is_file(&self) -> bool {true}
	fn itype(&self) -> VfsInodeType { VfsInodeType::CharDev }
	fn len(&self) -> usize {0}
	fn reset(&self) {}
	fn read_at(self: alloc::sync::Arc<Self>, _: u64, _: &mut[u8]) -> Result<usize, KernelErrors> {
		Err(KernelErrors::EINVAL)
	}
	fn write_at(self: alloc::sync::Arc<Self>, _: u64, _: &[u8]) -> Result<usize, KernelErrors> {
		Err(KernelErrors::EINVAL)
	}
	fn statfs(&self) -> Result<crate::vfs::superblock::Statfs, KernelErrors> {
		Err(KernelErrors::EINVAL)
	}
	fn lookup(self: alloc::sync::Arc<Self>, _: &str, _: Option<alloc::sync::Arc<crate::vfs::dentry::VfsDentry>>)	-> Result<alloc::sync::Arc<crate::vfs::dentry::VfsDentry>, KernelErrors> {
		Err(KernelErrors::EINVAL)
	}

	fn create(self: alloc::sync::Arc<Self>, _: &str, _: u16) -> Result<alloc::sync::Arc<dyn Inode>, KernelErrors> {
		Err(KernelErrors::EINVAL)
	}

	fn mknod(self: alloc::sync::Arc<Self>, _: &str, _: u16, _: crate::vfs::inode::DeviceId) -> Result<(), KernelErrors> {
		Err(KernelErrors::EINVAL)
	}

	fn mkdir(self: alloc::sync::Arc<Self>, _: &str, _: u16) -> Result<alloc::sync::Arc<dyn Inode>, KernelErrors> {
		Err(KernelErrors::EINVAL)
	}

	fn readdir(self: alloc::sync::Arc<Self>, _: u64) -> Result<Option<crate::vfs::dentry::VfsDirent>, KernelErrors> {
		Err(KernelErrors::EINVAL)
	}

	fn getdents(&self, _: &mut u64, _: usize) -> Result<alloc::vec::Vec<u8>, KernelErrors> {
		Err(KernelErrors::EINVAL)
	}
}


pub fn fb0() -> Arc<FbInode> {
	Arc::new(
		FbInode { id: vfs::inode::NEXT_INO.fetch_add(1, core::sync::atomic::Ordering::Relaxed) }
	)
}