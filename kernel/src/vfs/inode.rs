use core::{fmt::{Debug, Display}, sync::atomic::AtomicU64};

use alloc::{sync::Arc, vec::Vec};
use x86_64::PhysAddr;
use crate::{errno::KernelErrors, kerror, vfs::{InodeId, Stat, dentry::VfsDentry, superblock::Statfs}};

//Start at one because 0 is root
pub static NEXT_INO: AtomicU64 = AtomicU64::new(1);

#[derive(PartialEq, Eq, Debug, Clone, Copy, PartialOrd, Ord)]
pub enum VfsInodeType {
	Unknown = 0,
	FIFO = 1,
	CharDev = 2,
	Directory = 4,
	BlockDev = 6,
	Regular = 8,
	Symlink = 10,
	Socket = 12,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, PartialOrd, Ord)]
pub struct DeviceId {
	pub major: u16,
	pub minor: u16,
}

impl Display for DeviceId {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}:{}", self.major, self.minor)
	}
}

/// Why a blocking `read` should sleep when the inode returns `EAGAIN`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadWait {
	Stdin,
	PtySlave(u32),
	PtyMaster(u32),
}

pub trait Inode: Send + Sync + Debug {
	fn lookup(self: Arc<Self>, name: &str, parent: Option<Arc<VfsDentry>>)	-> Result<Arc<VfsDentry>, KernelErrors>;
	fn create(self: Arc<Self>, basename: &str, mode: u16) -> Result<Arc<dyn Inode>, KernelErrors>;
	fn mknod(self: Arc<Self>, basename: &str, mode: u16, dev_id: DeviceId) -> Result<(), KernelErrors>;
	fn mkdir(self: Arc<Self>, basename: &str, mode: u16) -> Result<Arc<dyn Inode>, KernelErrors>;
	fn read_at(self: Arc<Self>, offset: u64, buf: &mut[u8]) -> Result<usize, KernelErrors>;
	fn write_at(self: Arc<Self>, offset: u64, buf: &[u8]) -> Result<usize, KernelErrors>;
 	fn is_dir(&self) -> bool;
 	fn is_file(&self) -> bool;
	fn id(&self) -> InodeId;
	fn statfs(&self) -> Result<Statfs, KernelErrors>;
	fn len(&self) -> usize;
	fn set_len(&self, length: usize) -> Result<(), KernelErrors>;
	fn itype(&self) -> VfsInodeType;
	fn reset(&self) {}
	fn getdents(&self, offset: &mut u64, max_bytes: usize) -> Result<Vec<u8>, KernelErrors>;
	fn stat(&self) -> Result<Stat, KernelErrors>;
	fn dev_id(&self) -> Option<DeviceId> {
		None
	}
	fn insert_child(self: Arc<Self>, _name: &str, _child:Arc<dyn Inode>) -> Result<(), KernelErrors>{
		Err(KernelErrors::ENOSYS)
	}
	fn read_wait(&self) -> ReadWait {
		ReadWait::Stdin
	}
	fn ioctl(self: Arc<Self>, _request: u32, _arg: u32, _buf: &mut [u8]) -> Result<(), KernelErrors> {
		kerror!("trait ioctl");
		Err(KernelErrors::ENOTTY)
	}
	fn fb_pages(self: Arc<Self>) -> Option<(PhysAddr, usize)> {
		None
	}

	/// An fd-table slot now holds this inode. `offset` is the file offset (the wm client id).
	fn on_fd_installed(self: Arc<Self>, _offset: u64) {}

	/// An fd-table slot holding this inode was removed.
	fn on_fd_removed(self: Arc<Self>, _offset: u64) {}
}



impl From<u8> for VfsInodeType {
	fn from(value: u8) -> Self {
		match value {
			1 => VfsInodeType::FIFO,
			2 => VfsInodeType::CharDev,
			4 => VfsInodeType::Directory,
			6 => VfsInodeType::BlockDev,
			8 => VfsInodeType::Regular,
			10 => VfsInodeType::Symlink,
			12 => VfsInodeType::Socket,
			_ => VfsInodeType::Unknown,
		}
	}
}