use crate::vfs::inode::Inode;
use core::{any::Any, fmt::Debug};
use alloc::sync::Arc;
use bitflags::bitflags;

pub const S_IFMT: u32  = 0o170000;
pub const S_IFDIR: u32 = 0o040000;
pub const S_IFCHR: u32 = 0o020000;
pub const S_IFBLK: u32 = 0o060000;
pub const S_IFREG: u32 = 0o100000;

bitflags! {
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
	pub struct VfsFileOpenflags: u32 {
		const O_PATH 		= 	0o010000000;
		const O_SYNC		= 	0o004010000;
		///Enable the close-on-exec flag for the new file descriptor.
		///Means that this file is closed when the process runs a exec/ve()
		const O_CLOEXEC		=	0o002000000;
		const O_NOATIME		=	0o001000000;
		const O_NOFOLLOW	=	0o000400000;
		///If the path is not a directory, cause open() to fail.
		const O_DIRECTORY	=	0o000200000;
		const O_LARGEFILE	=	0o000100000;
		const O_DIRECT		=	0o000040000;
		const FASYNC		=	0o000020000;
		const O_DSYNC		=	0o000010000;
		const O_NONBLOCK	=	0o000004000;
		///Open file in append mode. Before each write(), the file offset is positioned at the end of the file, as if with lseek.
		const O_APPEND		=	0o000002000;
		const O_TRUNC		=	0o000001000;
		const O_NOCTTY		=	0o000000400;
		const O_EXCL		=	0o000000200;
		///If the path does not exist, create it as a regular file.
		const O_CREAT		=	0o000000100;
		const O_RDWR		=	0o000000002;
		const O_ACCMODE		=	0o000000003;
		const O_WRONLY		=	0o000000001;
		const O_RDONLY		=	0o000000000;
	}
}

pub const AT_FDCWD: i64 = -100;

pub struct VfsFile {
	pub inode: Arc<dyn Inode>,
	pub offset: Arc<spin::Mutex<u64>>,
	pub flags: VfsFileOpenflags,
	pub driver_data: Option<Arc<dyn Any + Send + Sync>>,
	/// True only for the value stored in an fd-table slot.
	fd_slot: bool,
}

impl VfsFile {
	pub fn new(inode: Arc<dyn Inode>, offset: u64, flags: VfsFileOpenflags) -> Self {
		Self { inode, offset: Arc::new(spin::Mutex::new(offset)), flags, driver_data: None, fd_slot: false }
	}

	/// Mark this value as an fd-table entry and count it on the inode.
	pub fn into_slot(mut self) -> Self {
		let off = *self.offset.lock();
		self.fd_slot = true;
		self.inode.clone().on_fd_installed(off);
		self
	}
	pub fn with_driver_data(mut self, data: Arc<dyn Any + Send + Sync>) -> Self {
		self.driver_data = Some(data);
		self
	}
	pub fn len(&self) -> usize {
		self.inode.len()
	}
}

impl Clone for VfsFile {
	fn clone(&self) -> Self {
		Self {
			inode: self.inode.clone(),
			offset: self.offset.clone(),
			flags: self.flags,
			driver_data: self.driver_data.clone(),
			fd_slot: false,
		}
	}
}

impl Drop for VfsFile {
	fn drop(&mut self) {
		if !self.fd_slot {
			return;
		}
		let off = *self.offset.lock();
		self.inode.clone().on_fd_removed(off);
	}
}

impl Debug for VfsFile {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("VfsFile").field("inode", &self.inode.id()).field("offset", &self.offset.as_ref().lock()).field("flags", &self.flags).finish()
	}
}