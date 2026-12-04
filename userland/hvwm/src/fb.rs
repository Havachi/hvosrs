pub struct Framebuffer {
	pub fb_width: usize,
	pub fb_height: usize,
	pub stride: usize,
	pixels: *mut u32,
}

impl Framebuffer {
    pub fn new(width: usize, height: usize, stride: usize, pixels: *mut u32) -> Self {
        Self {
            fb_width: width,
            fb_height: height,
            stride,
            pixels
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
    }
}