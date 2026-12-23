use alloc::vec::Vec;
use crate::{VfsFileOpenflags, close, display::FbVarScreenInfo, graphics::{Color, image::{Image, ImageError}}, ioctl::FBIOGET_VSCREENINFO, open, protocol::Layer, screen::Screen, wm::protocol::{WmEvent, WmRequest}};

pub mod protocol;
pub mod api;
pub mod screen;

pub type WindowId = u32;
pub type ScreenId = u32;
pub const WM_TITLE_LEN: usize = 64;
pub const WM_TEXT_LEN: usize = 128;
#[derive(Debug, Clone)]
pub struct WmConnection {
	fd: i64,
	req_in_buffer: usize,
	buffer: [u8; 26 * size_of::<WmRequest>()],
	pending: Vec<WmEvent>,
}

impl WmConnection {
	pub fn connect() -> Result<Self, i64>{
		let fd = open(
			b"/dev/wm\0",
			(crate::VfsFileOpenflags::O_RDWR | crate::VfsFileOpenflags::O_NONBLOCK).bits() as u64,
		);
		if fd < 0 { return Err(fd) }
		Ok(Self { fd, req_in_buffer: 0, buffer: [0; 26 * size_of::<WmRequest>()], pending: Vec::new() })
	}

	pub fn get_screen(_id: ScreenId) -> Result<Screen, i64> {
		let fd = open(b"/dev/fb0", VfsFileOpenflags::O_RDWR.bits() as u64);
		if fd < 0 { return Err(fd); }
		let mut buf = alloc::vec![0u8; size_of::<FbVarScreenInfo>()];
		let ret = crate::syscalls::ioctl(fd, FBIOGET_VSCREENINFO as u32, 0, &mut buf[..size_of::<FbVarScreenInfo>()]);
		if ret < 0 {
			close(fd);
			return Err(ret);
		}
		let var = unsafe { FbVarScreenInfo::from_raw(&buf[..size_of::<FbVarScreenInfo>()]) };
		close(fd);
		Ok(Screen {
			width: var.xres,
			height: var.yres,
		})
	}

	///Create a normal window 
   	pub fn create_window(&mut self, x:i32, y:i32, w:i32, h:i32, title:&[u8]) -> Result<WindowId, i64>{
		let mut t = [0u8; WM_TITLE_LEN];
		let n = title.len().min(WM_TITLE_LEN);
		t[..n].copy_from_slice(&title[..n]);
		self.send(&WmRequest::CreateWindow { x, y, w, h, title: t, layer: protocol::Layer::Normal, surface_type: protocol::SurfaceType::Normal })?;
		self.flush()?;
		loop {
			match self.recv()? {
				WmEvent::WindowCreated { id } => {return Ok(id)},
				other => {
					self.pending.push(other);
					continue
				},
			}
		}
	}

	///Create a window with layer parameter
   	pub fn create_desktop(&mut self, x:i32, y:i32, w:i32, h:i32) -> Result<WindowId, i64>{
		self.send(&WmRequest::CreateWindow { x, y, w, h, title: [0u8;64], layer: Layer::Desktop, surface_type: protocol::SurfaceType::Desktop })?;
		self.flush()?;
		loop {
			match self.recv()? {
				WmEvent::WindowCreated { id } => {return Ok(id)},
				other => {
					self.pending.push(other);
					continue
				},
			}
		}
	}

	pub fn create_panel(&mut self,x:i32, y:i32, w:i32, h:i32) -> Result<WindowId, i64> {
		self.send(&WmRequest::CreateWindow { x, y, w, h, title: [0u8;64], layer: Layer::Above, surface_type: protocol::SurfaceType::Panel })?;
		self.flush()?;
		loop {
			match self.recv()? {
				WmEvent::WindowCreated { id } => {return Ok(id)},
				other => {
					self.pending.push(other);
					continue
				},
			}
		}
	}

	pub fn create_popup(&mut self,x:i32, y:i32, w:i32, h:i32) -> Result<WindowId, i64> {
		self.send(&WmRequest::CreateWindow { x, y, w, h, title: [0u8;64], layer: Layer::Active, surface_type: protocol::SurfaceType::Popup })?;
		self.flush()?;
		loop {
			match self.recv()? {
				WmEvent::WindowCreated { id } => {return Ok(id)},
				other => {
					self.pending.push(other);
					continue
				},
			}
		}
	}

	pub fn draw_scanline(&mut self, win: WindowId, dst_x: i32, dst_y: i32, row_pixels: &[u32]) -> Result<(), i64> {
		let mut col = 0usize;
		let len = row_pixels.len();
		while col < len {
			let n = (len - col).min(32);
			let mut pixels = [0u32; 32];
			pixels[..n].copy_from_slice(&row_pixels[col..col + n]);
			self.send(&WmRequest::Blit {
				id: win,
				x: dst_x + col as i32,
				y: dst_y,
				w: n as u32,
				pixels 
			})?;
			col += n;
		}
		Ok(())
	}

	pub fn draw_image(&mut self, win: WindowId, x: i32, y: i32, image: &Image) -> Result<(), i64> {
		if image.w <= 0 || image.h <= 0 {
			return Ok(());
		}
		let iw = image.w as usize;
		let ih = image.h as usize;
		let mut row = alloc::vec![0u32; iw];
		for src_y in 0..ih {
			image.read_row(src_y, &mut row).map_err(image_error_code)?;
			self.draw_scanline(win, x, y + src_y as i32, &row)?;
		}
		Ok(())
	}

    pub fn fill_rect(&mut self, win: WindowId, x: i32, y: i32, w: i32, h: i32, color: u32) -> Result<(), i64> {
		self.send(&WmRequest::FillRect { id: win, x, y, w, h, color })
	}

	pub fn fill_rect_with_border(&mut self, win: WindowId, x: i32, y: i32, w: i32, h: i32, color: u32) -> Result<(), i64> {
		self.fill_rect(win, x, y, w, h, color)?;

		self.draw_line(win, x, y, x + w, y, color, 1)?;
		self.draw_line(win, x+w, y, x+w, y+h, color, 1)?;
		self.draw_line(win, x+w, y+h, x, y+h, color, 1)?;
		self.draw_line(win, x, y+h, x, y, color, 1)?;
		Ok(())
	}

	pub fn draw_button(&mut self, win: WindowId, x: i32, y: i32, w: i32, h: i32, color: u32, text: &[u8], text_color: u32, text_scale: u32) -> Result<(), i64> {
		let base_color = Color::from_u32(color);
		let bx = x+1;
		let by = y+1;
		let bw = w-1;
		let bh = h-1;
		self.fill_rect(win, bx-1,by-1,bw+1,bh+1, base_color.lighten(50).as_u32())?;
		self.fill_rect(win, bx,by,bw+2,bh+2, base_color.darken(50).as_u32())?;
		self.fill_rect(win, bx,by,bw,bh, base_color.darken(10).as_u32())?;
		let tx = bx + (bw / 2) - ((text.len() as i32 * 8) / 2);
		let ty = by + (bh / 2) - (8 / 2);
		self.draw_text(win, tx, ty, text, text_color, text_scale)?;
		Ok(())
	}

    pub fn draw_text(&mut self, win: WindowId, x: i32, y: i32, text: &[u8], color: u32, scale: u32) -> Result<(), i64> {
		let mut t = [0u8; WM_TEXT_LEN];
		let n = text.len().min(WM_TEXT_LEN);
		t[..n].copy_from_slice(&text[..n]);
		self.send(&WmRequest::DrawText { id: win, x, y, text: t, color, scale })
	}

	pub fn draw_text_center_xy(&mut self, win: WindowId, bx: i32, by: i32, bw: i32, bh:i32, text: &[u8], color: u32, scale: u32) -> Result<(), i64> {
		let mut t = [0u8; WM_TEXT_LEN];
		let n = text.len().min(WM_TEXT_LEN);
		t[..n].copy_from_slice(&text[..n]);

		let text_w = (n * 8) as i32;

		let x = (bx + bw) - text_w / 2;
		let y = (by + bh) / 2 - 8/2;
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
		self.send(&WmRequest::Present { id: win })?;
		self.flush()
	}

    pub fn destroy_window(&mut self, win: WindowId) -> Result<(), i64> {
		self.send(&WmRequest::DestroyWindow { id: win })?;
		self.flush()
	}

    pub fn poll_event(&mut self) -> Result<Option<WmEvent>, i64> {
		if !self.pending.is_empty() {
			return Ok(Some(self.pending.remove(0)));
		}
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

	pub fn plot(&mut self, win: WindowId, x: i32, y: i32, color: u32) -> Result<(), i64> {
		self.send(&WmRequest::Plot { id: win, x, y, color })
	}

	fn send(&mut self, req: &WmRequest) -> Result<(), i64> {
		let need = (self.req_in_buffer + 1) * size_of::<WmRequest>();
		if need > self.buffer.len() {
			self.flush()?;
		}

		let bytes = bytemuck::bytes_of(req);
		let off = self.req_in_buffer * size_of::<WmRequest>();
		self.buffer[off..off + bytes.len()].copy_from_slice(bytes);
		self.req_in_buffer += 1;
		if self.req_in_buffer == 26 {
			self.flush()?;
		}
		Ok(()) 
	}

	fn flush(&mut self) -> Result<(), i64> {
		if self.req_in_buffer == 0 { return Ok(()); }
		let total = size_of::<WmRequest>() * self.req_in_buffer;
		let mut n = 0;
		while n < total {
			let ret = crate::write(self.fd, &self.buffer[n..total]);
			if ret <= 0 { return Err(ret); }
			n += ret as usize;
		}
		self.req_in_buffer = 0;
		return Ok(());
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
	pub fn subscribe_desktop(&mut self) -> Result<(), i64> {
		self.send(&WmRequest::SubscribeDesktop)?;
		self.flush()
	}
	pub fn activate_window(&mut self, id: WindowId) -> Result<(), i64> {
		self.send(&WmRequest::ActivateWindow { id })?;
		self.flush()
	}
}

impl Drop for WmConnection {
	fn drop(&mut self) {
		let _ = close(self.fd);
	}
}

fn image_error_code(err: ImageError) -> i64 {
	match err {
		ImageError::Io(n) => n,
		_ => -1,
	}
}

