use alloc::{slice, sync::Arc};

use crate::{drivers::display::{FBDEV, fbdev::{FbFixScreenInfo, FbVarScreenInfo}}, errno::KernelErrors, fs::devtmpfs::makedev, vfs::{self, InodeId, file::S_IFCHR, inode::{Inode, VfsInodeType}}};

pub const FBIOGET_VSCREENINFO: u64 = 0x4600;
pub const FBIOGET_FSCREENINFO: u64 = 0x4602;
pub const FBIO_MARK_DIRTY: u64 = 0x4603;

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

	fn getdents(&self, _: &mut u64, _: usize) -> Result<alloc::vec::Vec<u8>, KernelErrors> {
		Err(KernelErrors::EINVAL)
	}
	fn ioctl(self: Arc<Self>, request: u32, _arg: u32, buf: &mut [u8]) -> Result<(), KernelErrors> {
		match request as u64 {
			FBIOGET_FSCREENINFO => {
				let fbdev = FBDEV.lock();
				let len = size_of::<FbFixScreenInfo>();
				let info = &fbdev.get_fix_screeninfo() as *const FbFixScreenInfo as *const u8;
				let slice = unsafe { slice::from_raw_parts(info, len) };
				buf[0..len].copy_from_slice(slice);
			}
			FBIOGET_VSCREENINFO => {
				let fbdev = FBDEV.lock();
				let len = size_of::<FbVarScreenInfo>();
				let info = &fbdev.get_var_screeninfo() as *const FbVarScreenInfo as *const u8;
				let slice = unsafe { slice::from_raw_parts(info, len) };
				buf[0..len].copy_from_slice(slice);
			}
			FBIO_MARK_DIRTY => {
				if buf.len() < 16 { return Err(KernelErrors::EINVAL); }
				let x = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
				let y = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
				let w = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]);
				let h = u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]);
				FBDEV.lock().mark_dirty(x, y, w, h);
				return Ok(())
			}
			_ => {
				return Err(KernelErrors::ENOTTY);
			}
		}
		Ok(())	
	}
	fn fb_pages(self: Arc<Self>) -> Option<(x86_64::PhysAddr, usize)> {
		let fbdev = FBDEV.lock();
		Some((fbdev.back_buffer_phys(), fbdev.back_buffer_frames()))
	}

	fn set_len(&self, _: usize) -> Result<(), KernelErrors> {
		return Err(KernelErrors::EINVAL);
	}
}


pub fn fb0() -> Arc<FbInode> {
	Arc::new(
		FbInode { id: vfs::inode::NEXT_INO.fetch_add(1, core::sync::atomic::Ordering::Relaxed) }
	)
}

