use core::cmp::min;
use uhv::ioctl;


pub struct Framebuffer {
	pub fb_width: usize,
	pub fb_height: usize,
	pub stride: usize,
	pixels: *mut u32,
    fb_fd: i64,
}

impl Framebuffer {
    pub fn new(width: usize, height: usize, stride: usize, pixels: *mut u32, fb_fd: i64) -> Self {
        Self {
            fb_width: width,
            fb_height: height,
            stride,
            pixels,
            fb_fd
        }
    }

    pub fn present(&self, src: &[u32]) {
        debug_assert_eq!(src.len(), self.fb_width * self.fb_height);

        for y in 0..self.fb_height {
            let dst_row = unsafe { self.pixels.add(y * self.stride) };
            let src_start = y * self.fb_width;
            let src_end = src_start + self.fb_width;
            unsafe {
                core::ptr::copy_nonoverlapping(
                    src[src_start..src_end].as_ptr(),
                    dst_row,
                    self.fb_width,
                );
            }
        }
        let [bx, by, bw, bh] = [0u32, 0u32, self.fb_width as u32, self.fb_height as u32].map(u32::to_le_bytes);
        let mut buf: [u8; 16] = [
            bx[0], bx[1], bx[2], bx[3],
            by[0], by[1], by[2], by[3],
            bw[0], bw[1], bw[2], bw[3],
            bh[0], bh[1], bh[2], bh[3],
        ];
        ioctl(self.fb_fd, uhv::ioctl::FBIO_MARK_DIRTY as u32, 0, &mut buf);
    }
    pub fn present_rect(&self, src: &[u32], x: i32, y: i32, w: i32, h: i32) {
        if x >= self.fb_width as i32 || y >= self.fb_height as i32 { return; }
        let w = min(w, self.fb_width as i32 - x);
        let h = min(h, self.fb_height as i32 - y);
        if w == 0 || h == 0 { return; }
        let fb_width = self.fb_width as i32;

        let mut x = x;
        let mut y = y;
        let mut w = w;
        let mut h = h;
        if x < 0 { w += x; x = 0; }
        if y < 0 { h += y; y = 0; }
        if w <= 0 || h <= 0 { return; }
        for row in 0..h {
            let sy = y + row;
            let src_start = (sy * fb_width + x) as usize;
            let dest_start = (sy * self.stride as i32 + x) as usize;
            unsafe {
                let src_ptr = src[src_start..src_start+ w as usize].as_ptr();
                let dst_ptr = self.pixels.add(dest_start);
                core::ptr::copy_nonoverlapping(src_ptr, dst_ptr, w as usize);
            }
        }

        let [bx, by, bw, bh] = [x as u32, y as u32, w as u32, h as u32].map(u32::to_le_bytes);
        let mut buf: [u8; 16] = [
            bx[0], bx[1], bx[2], bx[3],
            by[0], by[1], by[2], by[3],
            bw[0], bw[1], bw[2], bw[3],
            bh[0], bh[1], bh[2], bh[3],
        ];
        ioctl(self.fb_fd, uhv::ioctl::FBIO_MARK_DIRTY as u32, 0, &mut buf);
    }
}