use core::sync::atomic::AtomicU32;

use alloc::{collections::VecDeque, sync::Arc, vec::Vec};
use spin::Mutex;
use crate::{errno::KernelErrors, fs::devtmpfs::makedev, vfs::{InodeId, Stat, file::S_IFCHR, inode::{Inode, NEXT_INO, VfsInodeType}}};

pub type ClientId = u32;
pub const WM_CLIENT_ID: ClientId = 0;
pub const WM_TITLE_LEN: usize = 64;
pub const WM_TEXT_LEN: usize = 128;
pub const WM_IOCTL_CLAIM_OWNER: u32 = 0x5700;
pub const WM_IOCTL_POP_REQUEST: u32 = 0x5701;
pub const WM_IOCTL_PUSH_EVENT: u32 = 0x5702;
pub const WM_IOCTL_IS_READY: u32 = 0x5703;
pub const WM_IOCTL_POP_CLOSED: u32 = 0x5704;
pub static WM_DEVICE: spin::Once<Arc<WmInode>> = spin::Once::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SurfaceType {
	Normal,
	Desktop,
	Panel,
	Popup
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
	Desktop,
	Normal,
	Above,
	Active
}

#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub enum WmRequest {
	CreateWindow { x: i32, y: i32, w: i32, h: i32, title: [u8; 64], layer: Layer, surface_type: SurfaceType},
	DestroyWindow { id: u32 },
	FillRect { id:u32, x: i32, y: i32, w: i32, h: i32, color: u32},
	DrawText { id: u32, x: i32, y: i32, text: [u8; 128], color: u32, scale: u32 },
	DrawLine { id: u32, x0: i32, y0: i32, x1:i32, y1: i32, w: u32, color: u32 },
	Plot { id: u32, x: i32, y: i32, color: u32},
	Present { id: u32 },
	Blit { id: u32, x: i32, y: i32, w: u32, pixels: [u32; 32] },
	SubscribeDesktop,
	ActivateWindow { id: u32 },
}

#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub enum WmEvent {
	WindowCreated { id: u32 },
	MouseMove { x: i32, y: i32 },
	MouseButton { id: u32, button: u8, pressed: bool, x: i32, y: i32 },
	Key { code: u32, pressed: bool },
	FocusGained { id: u32 },
	FocusLost { id: u32 },
	CloseRequested { id: u32 },
	WindowMapped { id:u32, title: [u8;64] },
	WindowUnmapped { id:u32 },
	WindowActivated { id:u32 },
}

#[derive(Debug)]
pub struct WmClient {
	pub id: u32,
	pub fds: u32,
	pub requests: VecDeque<WmRequest>,
	pub events: VecDeque<WmEvent>,
}

#[derive(Debug)]
pub struct WmInode {
	id: InodeId,
	clients: Mutex<Vec<WmClient>>,
	next_client_id: AtomicU32,
	closed: Mutex<VecDeque<ClientId>>,
}

impl Inode for WmInode {


	fn read_at(self: alloc::sync::Arc<Self>, offset: u64, buf: &mut[u8]) -> Result<usize, crate::errno::KernelErrors> {
		let client_id = offset as u32;

		let mut cs = self.clients.lock();
		let evt_size = core::mem::size_of::<WmEvent>();

		let client = match cs.iter_mut().find(|c| c.id == client_id) {
			Some(c) => c,
			None => {
				return Err(KernelErrors::EBADF);
			}
		};

		if let Some(evt) = client.events.pop_front() {
			if buf.len() < evt_size {
				client.events.push_front(evt);
				return Err(KernelErrors::EINVAL);
			}
			let src = unsafe {
				core::slice::from_raw_parts(&evt as *const WmEvent as *const u8, evt_size)
			};

			buf[..evt_size].copy_from_slice(src);
			return Ok(evt_size)
		} else {
			Err(KernelErrors::EAGAIN)
		}
	}

	fn write_at(self: alloc::sync::Arc<Self>, offset: u64, buf: &[u8]) -> Result<usize, crate::errno::KernelErrors> {
		let client_id = offset as u32;
		let req_size = core::mem::size_of::<WmRequest>();
		if buf.len() < req_size {
			return Err(KernelErrors::EINVAL);
		}
		let n = buf.len() / req_size;
		let mut cs = self.clients.lock();
		let client = cs.iter_mut()
			.find(|c| c.id == client_id)
			.ok_or(KernelErrors::EBADF)?;
		for i in 0..n {
			let off = i * req_size;
			let req = unsafe {
				core::ptr::read_unaligned(buf.as_ptr().add(off) as *const WmRequest)
			};
			client.requests.push_back(req);
		}

		Ok(n * req_size)
	}

	fn is_dir(&self) -> bool {
		false
	}

	fn is_file(&self) -> bool {
		true
	}

	fn id(&self) -> crate::vfs::InodeId {
		self.id
	}

	fn statfs(&self) -> Result<crate::vfs::superblock::Statfs, crate::errno::KernelErrors> {
		Err(KernelErrors::EINVAL)
	}

	fn len(&self) -> usize {
		0
	}

	fn itype(&self) -> crate::vfs::inode::VfsInodeType {
		VfsInodeType::CharDev
	}

	fn stat(&self) -> Result<crate::vfs::Stat, crate::errno::KernelErrors> {
		Ok(Stat {
			st_rdev: makedev(29, 1),
			st_mode: S_IFCHR | 0o666,
			st_ino: self.id(),
			..Default::default()
		})
	}

	fn getdents(&self, _: &mut u64, _: usize) -> Result<alloc::vec::Vec<u8>, crate::errno::KernelErrors> {
		Err(KernelErrors::EINVAL)
	}
	fn lookup(self: alloc::sync::Arc<Self>, _: &str, _: Option<alloc::sync::Arc<crate::vfs::dentry::VfsDentry>>)	-> Result<alloc::sync::Arc<crate::vfs::dentry::VfsDentry>, crate::errno::KernelErrors> {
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

	fn ioctl(self: Arc<Self>, request: u32, arg: u32, buf: &mut [u8]) -> Result<(), KernelErrors> {
		match request {
			WM_IOCTL_CLAIM_OWNER => {
				let mut cs = self.clients.lock();
				if cs.iter().any(|c| c.id == WM_CLIENT_ID) {
					return Err(KernelErrors::EBUSY);
				}
				let Some(_me) = cs.pop() else {
					return Err(KernelErrors::EBADF);
				};
				cs.push(WmClient {
					id: WM_CLIENT_ID,
					fds: 0,
					requests: VecDeque::new(),
					events: VecDeque::new(),
				});
				Ok(())
			}
			WM_IOCTL_IS_READY => {
				if self.wm_claimed() { Ok(()) } else { Err(KernelErrors::EAGAIN) }
			}
			WM_IOCTL_POP_REQUEST => {
				let req_size = core::mem::size_of::<WmRequest>();
				let rec_size = 4 + req_size;
				if buf.len() < 4 + rec_size {
					return Err(KernelErrors::EINVAL);
				}
				let max = ((buf.len() - 4) / rec_size).min(26);
				let mut batch = [(0u32, WmRequest::Present { id: 0 }); 26];
				let mut n = self.pop_request(&mut batch[..max]);
				if n == 0 {
					return Err(KernelErrors::EAGAIN);
				}

				for i in 0..n {
					let (client_id, req) = batch[i];
					let off = 4 + i * rec_size;
					buf[off..off + 4].copy_from_slice(&client_id.to_le_bytes());
					unsafe {
						core::ptr::write_unaligned(buf.as_mut_ptr().add(off + 4) as *mut WmRequest, req);
					}
				}
				buf[0..4].copy_from_slice(&(n as u32).to_le_bytes());
				Ok(())
			}
			WM_IOCTL_PUSH_EVENT => {
				if buf.len() < core::mem::size_of::<WmEvent>() {
					return Err(KernelErrors::EINVAL);
				}
				let evt = unsafe { core::ptr::read_unaligned(buf.as_ptr() as *const WmEvent) };
				self.push_event(arg, evt)
			}
			WM_IOCTL_POP_CLOSED => {
				if buf.len() < 4 {
					return Err(KernelErrors::EINVAL);
				}
				let id = self.closed.lock().pop_front().ok_or(KernelErrors::EAGAIN)?;
				buf[0..4].copy_from_slice(&id.to_le_bytes());
				Ok(())
			}
			_ => Err(KernelErrors::ENOTTY),
		}
	}
	fn set_len(&self, _: usize) -> Result<(), KernelErrors> {
		return Err(KernelErrors::EINVAL);
	}

	fn on_fd_installed(self: Arc<Self>, offset: u64) {
		self.adjust_fds(offset as u32, true);
	}

	fn on_fd_removed(self: Arc<Self>, offset: u64) {
		self.adjust_fds(offset as u32, false);
	}
}


impl WmInode {
	pub fn wm_claimed(&self) -> bool {
		self.clients.lock().iter().any(|c| c.id == WM_CLIENT_ID)
	}
	pub fn open_client(&self) -> ClientId {
		let id = self.next_client_id.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
		self.clients.lock().push(WmClient {
			id,
			fds: 0,
			requests: VecDeque::new(),
			events: VecDeque::new(),
		});
		id
	}

	pub fn close_client(&self, id: ClientId) {
		self.clients.lock().retain(|c| c.id != id);
	}

	fn adjust_fds(&self, id: ClientId, install: bool) {
		if id == WM_CLIENT_ID {
			return;
		}
		let mut cs = self.clients.lock();
		let Some(pos) = cs.iter().position(|c| c.id == id) else {
			return;
		};
		if install {
			cs[pos].fds = cs[pos].fds.saturating_add(1);
			return;
		}
		if cs[pos].fds == 0 {
			return;
		}
		cs[pos].fds -= 1;
		if cs[pos].fds > 0 {
			return;
		}
		cs.remove(pos);
		drop(cs);
		self.closed.lock().push_back(id);
	}

	pub fn pop_request(&self, out: &mut [(ClientId, WmRequest)]) -> usize {
		let mut cs = self.clients.lock();
		let mut n = 0usize;
		while n < out.len() {
			let mut found = false;
			for c in cs.iter_mut() {
				if let Some(r) = c.requests.pop_front() {
					out[n] = (c.id, r);
					n += 1;
					found = true;
					break;
				}
			}
			if !found {
				break;
			}
		}
		n
	}

	pub fn push_event(&self, client_id: ClientId, evt: WmEvent) -> Result<(), KernelErrors> {
		let mut cs = self.clients.lock();
		let evts = 
		&mut cs.iter_mut()
			.find(|c| c.id == client_id)
			.ok_or(KernelErrors::ESRCH)?
			.events;
		if evts.len() >= 256 {
			let _ = evts.pop_front();
		}
		evts.push_back(evt);
		Ok(())
	}

	pub fn broadcast_event(&self, evt: WmEvent) {
		let mut cs = self.clients.lock();
		for c in cs.iter_mut() {
			c.events.push_back(evt);
		}
	}

	pub fn client_count(&self) -> usize {
		self.clients.lock().len()
	}

}

pub fn wm_device() -> &'static Arc<WmInode> {
	WM_DEVICE.call_once(|| {
		Arc::new(WmInode {
			id: NEXT_INO.fetch_add(1, core::sync::atomic::Ordering::Relaxed),
			clients: Mutex::new(Vec::new()),
			next_client_id: AtomicU32::new(1),
			closed: Mutex::new(VecDeque::new()),
		 })
	})
}

pub fn wm_device_id() -> Option<InodeId> {
	WM_DEVICE.get().map(|d| d.id)
}