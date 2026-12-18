use alloc::vec;
use alloc::vec::Vec;
use uhv::graphics::{Color, font_8x8_glyph, image::Image};

use crate::wm::{CURSOR_H, CURSOR_W};
pub struct Canvas {
	pub width: usize,
	pub height: usize,
	pub stride: usize,
	buf: Vec<u32>,
}

impl Canvas {
	pub fn new(width: usize, height: usize) -> Self {
		Self {
			width,
			height,
			stride: width,
			buf: vec![0u32; width * height],
		}
	}

	pub fn from_buf(width: usize, height: usize, buf: Vec<u32>) -> Self {
		Self { width, height, stride: width, buf }
	}

	pub fn into_buf (self) -> Vec<u32> {
		self.buf
	}

	pub fn blit(&mut self, dx: i32, dy: i32, src: &[u32], sw: usize, sh: usize) {
		if sw == 0 || sh == 0 { return; }
		for row in 0..sh {
			let sy = dy + row as i32;
			if sy < 0 || sy as usize >= self.height { continue; }
			let mut sx0 = 0i32;
			let mut dx0 = dx;
			if dx0 < 0 {
				sx0 = -dx0;
				dx0 = 0;
			}
			if (sx0 as usize) >= sw || (dx0 as usize) >= self.width { continue; }
			let mut len = sw -sx0 as usize;
			if dx0 as usize + len > self.width {
				len = self.width - dx0 as usize;
			}
			let src_off = row * sw + sx0 as usize;
			let dst_off = sy as usize * self.stride + dx0 as usize;
			self.buf[dst_off..dst_off + len]
				.copy_from_slice(&src[src_off..src_off+len]);
		}
	}


	#[inline]
	pub fn as_slice(&self) -> &[u32] {&self.buf}
	#[inline]
	pub fn as_mut_slice(&mut self) -> &mut [u32] {&mut self.buf}

	pub fn put(&mut self, x: i32, y: i32, color: u32) {
		if x < 0 || y < 0 { return; }
		let (x,y) = (x as usize, y as usize);
		if x >= self.width || y >= self.height { return; }
		self.buf[y * self.stride + x] = color;
	}

	pub fn clear(&mut self, color: u32) {
		if color == 0 {
			unsafe {
				core::ptr::write_bytes(self.buf.as_mut_ptr(), 0, self.buf.len());
			}
		} else {
			self.buf.fill(color);
		}
	}

	pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
		if w <= 0 || h <= 0 { return; }
		let x0 = x.max(0) as usize;
		let y0 = y.max(0) as usize;
		let x1 = ((x as i64 + w as i64).min(self.width as i64)).max(0) as usize;
		let y1 = ((y as i64 + h as i64).min(self.height as i64)).max(0) as usize;
		if x0 >= x1 || y0 >= y1 { return; }
		for row in y0..y1 {
			let start = row * self.stride + x0;
			let end = row * self.stride + x1;
			self.buf[start..end].fill(color);
		}
	}

	pub fn fill_rect_at(&mut self, ox: i32, oy: i32, x: i32, y: i32, w: i32, h: i32, color: u32) {
		self.fill_rect(ox+x, oy+y, w, h, color);
	}

	fn draw_glyph(&mut self, bits: &[u8; 8], x: i32, y: i32, color: u32, scale: i32) {
        if scale <= 0 { return; }
        for (row, byte) in bits.iter().enumerate() {
            for col in 0..8 {
                if byte & (0x80 >> col) == 0 { continue; }
                let gx0 = x + col as i32 * scale;
                let gy0 = y + row as i32 * scale;
                for py in 0..scale {
                    for px in 0..scale {
                        self.put(gx0 + px, gy0 + py, color);
                    }
                }
            }
        }
    }

	pub fn draw_text(&mut self, text: &uhv::graphics::Text) {
		self.draw_str(&text.content, text.x, text.y, text.color.as_u32(), text.scale);
	}

	pub fn draw_str(&mut self, text: &str, x: i32, y: i32, color: u32, scale: u32) {
		let scale = scale as i32;
		if scale <= 0 { return; }
		let lh = 8 * scale;
		let mut cx = x;
		let mut cy = y;

		for ch in text.chars() {
			if ch == '\n' {
				cx = x;
				cy += lh;
				continue;
			}
			if let Some(bits) = font_8x8_glyph(ch) {
				if scale == 1 {
					self.draw_glyph_1x(bits, cx, cy, color);
				} else {
					self.draw_glyph(bits, cx, cy, color, scale);
				}
				cx += 8 * scale;
			}
		}
	}

	fn draw_glyph_1x(&mut self, bits: &[u8; 8], x: i32, y: i32, color: u32) {
		for (row, byte) in bits.iter().enumerate() {
			if *byte == 0 { continue; }
			let py = y + row as i32;
			if py < 0 || py as usize >= self.height { continue; }
			let row_off = py as usize * self.stride;
			for col in 0..8 {
				if byte & (0x80 >> col) == 0 { continue; }
				let px = x + col as i32;
				if px < 0 || px as usize >= self.width { continue; }
				self.buf[row_off + px as usize] = color;
			}
		}
	}

	pub fn draw_line(&mut self, line: &uhv::graphics::Line) {
		
		if (line.end_y - line.origin_y).abs() < (line.end_x - line.origin_x).abs() {
			if line.origin_x > line.end_x {
				self.plot_line_low(line.end_x, line.end_y, line.origin_x, line.origin_y, line.color);
			} else {
				self.plot_line_low(line.origin_x, line.origin_y, line.end_x, line.end_y,line.color);
			} 
		} else {
			if line.origin_y > line.end_y {
				self.plot_line_high(line.end_x, line.end_y, line.origin_x, line.origin_y, line.color);
			} else {
				self.plot_line_high(line.origin_x, line.origin_y, line.end_x, line.end_y,line.color);
			}
		}
	}

	fn plot_line_low(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, fill: Color) {
		let dx = x1 - x0;
		let mut dy = y1 - y0;
		let mut yi = 1;
		if dy < 0 {
			yi = -1;
			dy = -dy;
		}
		let mut d = (2 * dy) - dx;
		let mut y = y0;

		for x in x0..=x1 {
			self.put(x, y, fill.as_u32());
			if d > 0 {
				y += yi;
				d += 2* (dy - dx)
			} else {
				d += 2*dy;
			}
		}
	}

	fn plot_line_high(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, fill: Color) {
		let mut dx = x1 - x0;
		let dy = y1 - y0;
		let mut xi = 1;
		if dx < 0 {
			xi = -1;
			dx = -dx;
		}
		let mut d = (2 * dx) - dy;
		let mut x = x0;

		for y in y0..=y1 {
			self.put(x, y, fill.as_u32());
			if d > 0 {
				x += xi;
				d += 2 * (dx - dy)
			} else {
				d += 2*dx;
			}
		}
	}

	pub fn read_rect(&self, x: i32, y: i32, w: usize, h: usize, dest: &mut [u32]) {
		for row in 0..h{
			for col in 0..w {
				let saved_i = row * w + col;
				if saved_i >= dest.len() {
					return;
				}
				let sx = x + col as i32;
				let sy = y + row as i32;
				if sx < 0 || sy < 0 || sx >= self.width as i32 || sy >= self.height as i32 {
					continue;
				}
				let screen_i = sy as usize * self.stride + sx as usize;
				dest[saved_i] = self.buf[screen_i];
			}
		}
	}

	pub fn write_rect(&mut self, x: i32, y: i32, w: usize, h: usize, src: &[u32]) {
		for row in 0..h{
			for col in 0..w {
				let saved_i = row * w + col;
				if saved_i >= src.len() {
					return;
				}
				let sx = x + col as i32;
				let sy = y + row as i32;
				if sx < 0 || sy < 0 || sx >= self.width as i32 || sy >= self.height as i32 {
					continue;
				}
				let screen_i = sy as usize * self.stride + sx as usize;
				self.buf[screen_i] = src[saved_i];
			}
		}
	}

	pub fn blit_clipped(
		&mut self, dx: i32, dy: i32, src: &[u32], sw: usize, sh: usize,
		clip_x: i32, clip_y: i32, clip_w: i32, clip_h: i32
	) {
		if sw == 0 || sh == 0 || clip_w <= 0 || clip_h <= 0 { return; }
		let x0 = dx.max(clip_x);
		let y0 = dy.max(clip_y);
		let x1 = (dx + sw as i32).min(clip_x + clip_w);
		let y1 = (dy + sh as i32).min(clip_y + clip_h);
		if x0 >= x1 || y0 >= y1 { return; }
		for sy in y0..y1 {
			if sy < 0 || sy as usize >= self.height { return; }
			let row = (sy - dy) as usize;
			let col = (x0 - dx) as usize;
			let mut len = (x1 - x0) as usize;
			let mut dest_x = x0;
			if dest_x < 0 {
				let skip = (-dest_x) as usize;
				if skip >= len { continue; }
				len -= skip;
				dest_x = 0;
			}
			if dest_x as usize >= self.width { continue; }
			if dest_x as usize + len > self.width {
				len = self.width - dest_x as usize;
			}
			let src_col = (dest_x - dx) as usize;
			let src_off = row * sw + src_col;
			let dst_off = sy as usize * self.stride + dest_x as usize;
			self.buf[dst_off..dst_off + len]
				.copy_from_slice(&src[src_off..src_off + len]);
		}
	}

	pub fn draw_image(&mut self, x: i32, y: i32, image: &Image) {
		if image.w <= 0 || image.h <= 0 {
			return;
		}
		let iw = image.w as usize;
		let ih = image.h as usize;
		let src_y0 = if y < 0 { (-y) as usize } else { 0 };
		if src_y0 >= ih {
			return;
		}
		let dest_y0 = y.saturating_add(src_y0 as i32);
		if dest_y0 < 0 || dest_y0 >= self.height as i32 {
			return;
		}
		let rows = (ih - src_y0).min(self.height - dest_y0 as usize);

		let mut sx0 = 0i32;
		let mut dx0 = x;
		if dx0 < 0 {
			sx0 = -dx0;
			dx0 = 0;
		}
		if sx0 as usize >= iw || dx0 as usize >= self.width {
			return;
		}
		let mut len = iw - sx0 as usize;
		if dx0 as usize + len > self.width {
			len = self.width - dx0 as usize;
		}
		if len == 0 {
			return;
		}

		let mut row = alloc::vec![0u32; iw];
		let sx0 = sx0 as usize;
		for i in 0..rows {
			if image.read_row(src_y0 + i, &mut row).is_err() {
				return;
			}
			let dst_off = (dest_y0 as usize + i) * self.stride + dx0 as usize;
			self.buf[dst_off..dst_off + len].copy_from_slice(&row[sx0..sx0 + len]);
		}
	} 
}

