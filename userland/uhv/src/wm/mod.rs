use crate::{close, open, println, wm::protocol::{WmEvent, WmRequest}};

pub mod protocol;
pub mod api;


pub type WindowId = u32;
pub const WM_TITLE_LEN: usize = 64;
pub const WM_TEXT_LEN: usize = 128;
#[derive(Debug, Clone)]
pub struct WmConnection {
	fd: i64,
}

impl WmConnection {
	pub fn connect() -> Result<Self, i64>{
		let fd = open(
			b"/dev/wm\0",
			(crate::VfsFileOpenflags::O_RDWR | crate::VfsFileOpenflags::O_NONBLOCK).bits() as u64,
		);
		if fd < 0 { return Err(fd) }
		Ok(Self { fd })
	}
   	pub fn create_window(&mut self, x:i32, y:i32, w:i32, h:i32, title:&[u8]) -> Result<WindowId, i64>{
		let mut t = [0u8; WM_TITLE_LEN];
		let n = title.len().min(WM_TITLE_LEN);
		t[..n].copy_from_slice(&title[..n]);
		self.send(&WmRequest::CreateWindow { x, y, w, h, title: t })?;
		loop {
			match self.recv()? {
				WmEvent::WindowCreated { id } => {return Ok(id)},
				_ => {continue},
			}
		}
	}
    pub fn fill_rect(&mut self, win: WindowId, x: i32, y: i32, w: i32, h: i32, color: u32) -> Result<(), i64> {
		self.send(&WmRequest::FillRect { id: win, x, y, w, h, color })
	}

    pub fn draw_text(&mut self, win: WindowId, x: i32, y: i32, text: &[u8], color: u32, scale: u32) -> Result<(), i64> {
		let mut t = [0u8; WM_TEXT_LEN];
		let n = text.len().min(WM_TEXT_LEN);
		t[..n].copy_from_slice(&text[..n]);
		self.send(&WmRequest::DrawText { id: win, x, y, text: t, color, scale })
	}

    pub fn draw_text_withbg(&mut self, win: WindowId, x: i32, y: i32, text: &[u8], fg: u32, bg: u32, scale: u32) -> Result<(), i64> {
		let mut t = [0u8; WM_TEXT_LEN];
		let n = text.len().min(WM_TEXT_LEN);
		t[..n].copy_from_slice(&text[..n]);

		let w = (n * 8) as i32;
		self.fill_rect(win, x-4, y-4, w+8,8 + 8, bg)?;

		self.send(&WmRequest::DrawText { id: win, x, y, text: t, color: fg, scale })
	}

	pub fn draw_line(&mut self, win: WindowId, x0:i32, y0:i32, x1:i32, y1:i32, color: u32, width:u32) -> Result<(), i64> {
		self.send(&WmRequest::DrawLine { id: win, x0, y0, x1, y1, w:width, color })
	}

    pub fn present(&mut self, win: WindowId) -> Result<(), i64> {
		self.send(&WmRequest::Present { id: win })
	}

    pub fn destroy_window(&mut self, win: WindowId) -> Result<(), i64> {
		self.send(&WmRequest::DestroyWindow { id: win })
	}

    pub fn poll_event(&mut self) -> Result<Option<WmEvent>, i64> {
		let mut buf = [0u8; size_of::<WmEvent>()];
        let n = crate::read(self.fd, &mut buf);
        if n < 0 {
			if n == -11 {
				return Ok(None);
			} 
            return Err(n);
        }
        if n as usize != size_of::<WmEvent>() {
            return Err(-1);
        }
        Ok(Some(unsafe {
            core::ptr::read_unaligned(buf.as_ptr() as *const WmEvent)
        }))
	}

    pub fn wait_event(&mut self) -> Result<WmEvent, i64> {
		Err(-1)
	}

	fn send(&mut self, req: &WmRequest) -> Result<(), i64> {
		let bytes = unsafe {
			core::slice::from_raw_parts(
				req as *const WmRequest as *const u8,
				size_of::<WmRequest>()
			)
		};

		let n = crate::write(self.fd, bytes);
		if n < 0 { return Err(n); }
		if n as usize != size_of::<WmRequest>() { return Err(-1); }
		Ok(()) 
	}

	fn recv(&mut self) -> Result<WmEvent, i64> {
		let mut buf = [0u8; size_of::<WmEvent>()];
		loop {
			let n = crate::read(self.fd, &mut buf);
			if n < 0 {
				crate::nanosleep(0, 1_000_000);
				continue;
			}
			if n as usize == size_of::<WmEvent>() {
				return Ok(unsafe {
					core::ptr::read_unaligned(buf.as_ptr() as *const WmEvent)
				});
			}
		}
	}
}

impl Drop for WmConnection {
	fn drop(&mut self) {
		let _ = close(self.fd);
	}
}