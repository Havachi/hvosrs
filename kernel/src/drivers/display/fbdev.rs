use core::cmp::{max, min};

use spin::Mutex;
use x86_64::{PhysAddr, VirtAddr};

use crate::{drivers::display::display::KernelDisplay, memory::{PAGE_SIZE, pmm::PhysAllocator, vmm::{phys_to_virt, virt_to_phys}}};



pub static FBDEV: Mutex<lazyinit::LazyInit<FbDevice>> = Mutex::new(lazyinit::LazyInit::new());


#[derive(Debug, Clone, Copy)]
pub struct FbInfo {
	pub width: u32,
	pub height: u32,
	pub pitch: u32,
	pub bpp: u32,
	pub len: u64,
}

/// Bytes to copy from the back buffer to the live framebuffer.
/// The addresses stay valid for the life of the machine, so the copy
/// does not need the `FBDEV` lock.
pub struct FbFlush {
	dst: *mut u8,
	src: *const u8,
	dst_pitch: usize,
	src_pitch: usize,
	row_bytes: usize,
	rows: usize,
}

impl FbFlush {
	pub fn run(self) {
		unsafe {
			for row in 0..self.rows {
				core::ptr::copy_nonoverlapping(
					self.src.add(row * self.src_pitch),
					self.dst.add(row * self.dst_pitch),
					self.row_bytes,
				);
			}
		}
	}
}

pub struct FbDevice {
	info: FbInfo,
	live_fb_phys: PhysAddr,
	live_pitch: u64,
	back_phys: PhysAddr,
	back_frames: usize,
	dirty_x: u32,
	dirty_y: u32,
	dirty_w: u32,
	dirty_h: u32,
}

impl FbDevice {
	pub fn init(fb: &limine::framebuffer::Framebuffer) -> Self {
		assert_eq!(fb.bpp, 32, "FbDevice supports only 32bpp framebuffers");
		let width = fb.width as u32;
		let height = fb.height as u32;
		let back_pitch = width * 4;
		let len = (back_pitch as u64) * (height as u64);
		let frames = ((len + PAGE_SIZE as u64 - 1) / PAGE_SIZE as u64) as usize;
		let back_phys = PhysAllocator::allocate_n_frame(frames)
			.expect("FbDevice: out of memory allocating back buffer");
		let back_virt = phys_to_virt(back_phys);
		unsafe {
			core::ptr::write_bytes(back_virt.as_mut_ptr::<u8>(), 0, (frames * PAGE_SIZE) as usize);
		}
		Self {
			info: FbInfo { width, height, pitch: back_pitch, bpp: 32, len },
			live_fb_phys: virt_to_phys(VirtAddr::new(fb.address() as u64)),
			live_pitch: fb.pitch,
			back_phys,
			back_frames: frames,
			dirty_x: 0,
			dirty_y: 0,
			dirty_w: 0,
			dirty_h: 0,
		}
	}
	pub fn info(&self) -> FbInfo { self.info }
	pub fn back_buffer_phys(&self) -> PhysAddr { self.back_phys }
	pub fn back_buffer_frames(&self) -> usize { self.back_frames }
	pub fn back_buffer_virt(&self) -> VirtAddr { phys_to_virt(self.back_phys) }

	pub fn back_display(&self) -> KernelDisplay {
		KernelDisplay::from_raw(
			self.back_buffer_virt().as_mut_ptr::<u32>(), 
			self.info.width as u64,
			self.info.height as u64,
			self.info.pitch as u64,
			self.info.bpp as u16
		)
	}

	pub fn flush(&self) {
		let dst = phys_to_virt(self.live_fb_phys);
		let src = self.back_buffer_virt();
		let row_bytes = (self.info.width * 4) as usize;
		unsafe {
			for y in 0..self.info.height as usize {
				let d = dst.as_mut_ptr::<u8>().add(y * self.live_pitch as usize);
				let s = src.as_ptr::<u8>().add(y * self.info.pitch as usize);
				core::ptr::copy_nonoverlapping(s, d, row_bytes);
			}
		}
	}

	/// Snapshot of one dirty rectangle. The copy runs after `FBDEV` is released.
	pub fn plan_flush(&self, x: u32, y: u32, w: u32, h: u32) -> Option<FbFlush> {
		if x >= self.info.width || y >= self.info.height { return None; }
		let w = w.min(self.info.width - x) as usize;
		let h = h.min(self.info.height - y) as usize;
		if w == 0 || h == 0 { return None; }
		let dst = phys_to_virt(self.live_fb_phys);
		let src = self.back_buffer_virt();
		let x = x as usize;
		let y = y as usize;
		Some(FbFlush {
			dst: unsafe { dst.as_mut_ptr::<u8>().add(y * self.live_pitch as usize + x * 4) },
			src: unsafe { src.as_ptr::<u8>().add(y * self.info.pitch as usize + x * 4) },
			dst_pitch: self.live_pitch as usize,
			src_pitch: self.info.pitch as usize,
			row_bytes: w * 4,
			rows: h,
		})
	}

	pub fn flush_rect(&self, x: u32, y: u32, w: u32, h: u32) {
		if x >= self.info.width || y >= self.info.height { return; }
		let w = w.min(self.info.width - x) as usize;
		let h = h.min(self.info.height - y) as usize;
		let row_bytes = w * 4;
		let dst = phys_to_virt(self.live_fb_phys);
		let src = self.back_buffer_virt();
		unsafe {
			for row in 0..h {
				let dy = (y as usize + row) * self.live_pitch as usize + x as usize * 4;
				let sy = (y as usize + row) * self.info.pitch as usize + x as usize * 4;
				core::ptr::copy_nonoverlapping(
					src.as_ptr::<u8>().add(sy),
					dst.as_mut_ptr::<u8>().add(dy),
				row_bytes);
			}
		}
	}

	pub fn get_fix_screeninfo(&self) -> FbFixScreenInfo {
		let info = self.info();
		FbFixScreenInfo {
			id: *b"liminefb\0\0\0\0\0\0\0\0",
			smem_start: self.live_fb_phys.as_u64(),
			smem_len: info.pitch * info.height,
			fb_type: FB_TYPE_PACKED_PIXELS,
			fb_type_aux: 0,
			visual: FB_VISUAL_TRUECOLOR,
			xpanstep: 0,
			ypanstep: 0,
			ywrapstep: 0,
			line_length: info.pitch,
			mmio_start: 0,
			mmio_len: 0,
			accel: 0,
			capabilities: 0,
			reserved: [0u16; 2],
		}
	}
	pub fn get_var_screeninfo(&self) -> FbVarScreenInfo {
		let info = self.info();
		FbVarScreenInfo {
			xres: info.width,
			yres: info.height,
			xres_visual: info.width,
			yres_visual: info.height,
			bits_per_pixel: 32,
			red: FbBitfield { offset: 16, length: 8, msb_right: 0 },
			green: FbBitfield { offset: 8, length: 8, msb_right: 0 },
			blue: FbBitfield { offset: 0, length: 8, msb_right: 0 },
			transp: FbBitfield { offset: 24, length: 8, msb_right: 0 },
			..Default::default()
		}
	}

	///mark the whole screen dirty
	pub fn mark_screen_dirty(&mut self) {
		self.mark_dirty(0, 0, self.info.width, self.info.height);
	}

	pub fn mark_dirty(&mut self, x: u32, y: u32, w: u32, h: u32) {

		if x >= self.info.width || y >= self.info.height { return; }

		let w = min(w, self.info.width - x);
		let h = min(h, self.info.height - y);

		//If any of the width or height of a dirty rectangle is zero, I consider that it doesn't exist
		if w == 0 || h == 0 { return; }
		//Check if the rectangle is outside the fb

		if self.dirty_h > 0 && self.dirty_w > 0 {
			//already a dirty rectangle, find the smallest rectangle that cover both.

			let new_dirty_x1 = min(x, self.dirty_x);
			let new_dirty_y1 = min(y, self.dirty_y);

			let new_dirty_x2 = max(x + w, self.dirty_x + self.dirty_w);
			let new_dirty_y2 = max(y + h, self.dirty_y + self.dirty_h);
			
			self.dirty_x = new_dirty_x1;
			self.dirty_y = new_dirty_y1;
			self.dirty_w = new_dirty_x2 - new_dirty_x1;
			self.dirty_h = new_dirty_y2 - new_dirty_y1;

		} else {
			self.dirty_x = x;
			self.dirty_y = y;
			self.dirty_w = w;
			self.dirty_h = h;
		}
	}

	pub fn take_dirty(&mut self) -> Option<(u32, u32, u32, u32)> {
		if self.dirty_w == 0 {
			return None;
		} else {
			let coord = (self.dirty_x, self.dirty_y, self.dirty_w, self.dirty_h);
			self.dirty_x = 0;
			self.dirty_y = 0;
			self.dirty_w = 0;
			self.dirty_h = 0;
			return Some(coord);
		}
	}

}


pub fn init(fb: &limine::framebuffer::Framebuffer) {
	FBDEV.lock().call_once(|| FbDevice::init(fb)).and_then(|fbd| {
		fbd.flush();
		Some(())
	});

}


#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]
pub struct FbFixScreenInfo {
	///identifier
	id: [u8; 16],
	///Start of framebuffer mem
	/// (physical address)
	smem_start: u64,
	///Length of framebuffer mem
	smem_len: u32,
	///See FB_TYPE_ consts
	fb_type: u32,
	///Interleave for interleaved Planes
	fb_type_aux: u32,
	///See FbVisual
	visual: u32,
	///zero if no hardware panning
	xpanstep: u16,
	///zero if no hardware panning
	ypanstep: u16,
	///zero if no hardware ywrap
	ywrapstep: u16,
	///zero if no hardware ywrap
	line_length: u32,
	///Start of Memory Mapped I/O
	/// (physical address)
	mmio_start: u64,
	///Length of Memory Mapped I/O 
	mmio_len: u32, 
	///Indicate to driver which specific chip/card we have
	accel: u32,
	///See FB_CAP_ consts
	capabilities: u16,
	///Reserved for future compatibility
	reserved: [u16; 2]
}

/* FB_TYPES */
///Packed Pixels
pub const FB_TYPE_PACKED_PIXELS: u32 =		0;
///Non interleaved planes 
pub const FB_TYPE_PLANES: u32 =				1;
///Interleaved planes   
pub const FB_TYPE_INTERLEAVED_PLANES: u32 =	2;
///Text/attributes  
pub const FB_TYPE_TEXT: u32 =				3;
///EGA/VGA planes   
pub const FB_TYPE_VGA_PLANES: u32 =			4;
///Type identified by a V4L2 FOURCC 
pub const FB_TYPE_FOURCC: u32 =				5;

/* FB_VISUALS */

///Monochr. 1=Black 0=White
pub const FB_VISUAL_MONO01: u32 =		0;
///Monochr. 1=White 0=Black
pub const FB_VISUAL_MONO10: u32 =		1;
///True color
pub const FB_VISUAL_TRUECOLOR: u32 =	2;
///Pseudo color (like atari)
pub const FB_VISUAL_PSEUDOCOLOR: u32 =	3;
///Direct color 
pub const FB_VISUAL_DIRECTCOLOR: u32 =	4;
///Pseudo color readonly 
pub const FB_VISUAL_STATIC_PSEUDOCOLOR: u32 =	5;
///Visual identified by a V4L2 FOURCC
pub const FB_VISUAL_FOURCC: u32 =		6;

/* FB_ACCEL */
///no hardware accelerator
pub const FB_ACCEL_NONE: u32 = 0;

/* FB_CAP */
pub const FB_CAP_FOURCC: u32 = 1;

/* FB_ACCTIVATE */
///Set values immediately (or vbl)
pub const FB_ACTIVATE_NOW: u32 = 0;
///activate on next open
pub const FB_ACTIVATE_NXTOPEN: u32 = 1;
///don't set, round up impossible
pub const FB_ACTIVATE_TEST: u32 =		2;
pub const FB_ACTIVATE_MASK: u32 =		15;
/* values */
///activate values on next vbl
pub const FB_ACTIVATE_VBL: u32 =		16;
///change colormap on vbl
pub const FB_CHANGE_CMAP_VBL: u32 =		32;
///change all VCs on this fb
pub const FB_ACTIVATE_ALL: u32 =		64;
///force apply even when no change
pub const FB_ACTIVATE_FORCE: u32 =		128;
///invalidate videomode
pub const FB_ACTIVATE_INV_MODE: u32 =	256;

/* FB_SYNC */
///horizontal sync high active
pub const FB_SYNC_HOR_HIGH_ACT: u32 =		1;
///vertical sync high active 
pub const FB_SYNC_VERT_HIGH_ACT: u32 =		2;
///external sync
pub const FB_SYNC_EXT: u32 =				4;
///composite sync high active
pub const FB_SYNC_COMP_HIGH_ACT: u32 =		8;
///broadcast video timings
pub const FB_SYNC_BROADCAST: u32 =			16;
///sync on green
pub const FB_SYNC_ON_GREEN: u32 =			32;

/* FB_VMODE */
///non interlaced
pub const FB_VMODE_NONINTERLACED: u32 =		0;
///interlaced
pub const FB_VMODE_INTERLACED: u32 =		1;
///double scan
pub const FB_VMODE_DOUBLE: u32 =			2;
///interlaced: top line first
pub const FB_VMODE_ODD_FLD_XPAN: u32 =		4;
pub const FB_VMODE_MASK: u32 =				255;
///ywrap instead of panning
pub const FB_VMODE_YWRAP: u32 =				256;
///smooth xpan possible (internally used)
pub const FB_VMODE_SMOOTH_XPAN: u32 =		512;
///don't update x/yoffset
pub const FB_VMODE_CONUPDATE: u32 =			512;



#[repr(C, packed)]
#[derive(Debug, Clone, Copy, Default)]

struct FbBitfield {
	///beginning of bitfield
	offset: u32,
	///length of bitfield
	length: u32,
	/// != 0 : Most significant bit is right
	msb_right: u32
}



#[repr(C, packed)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FbVarScreenInfo {
	///visible resolution X
	xres: u32,
	///visible resolution Y
	yres: u32,

	///Virual resolution X
	xres_visual:u32,
	///Virual resolution Y
	yres_visual: u32,

	///offset from virtual to visible X
	xoffset: u32,
	///offset from virtual to visible Y
	yoffset: u32,

	///you know what it is
	bits_per_pixel: u32,
	/// 0=color, 1=grayscale, >1 = FOURCC
	grayscale: u32,
	//bitfield in fb mem if true color, else only length is significant
	red: FbBitfield,
	green: FbBitfield,
	blue: FbBitfield,
	///transparency
	transp: FbBitfield,
	///!= 0 Non standard pixel format
	nonstd: u32,
	///See FB_ACTIVATE consts
	activate: u32,
	///height of picture in mm
	height: u32,
	///width of picture in mm
	width: u32,
	///(OBSOLETE)
	accel_flags: u32,
	/* Timing: All values in pixclocks, except pixclock (of course) */
	///pixel clock in ps (pico second)
	pixclock: u32,
	///time from sync to picture
	left_margin: u32,
	///time from picture to sync
	right_margin: u32,
	///time from sync to picture
	upper_margin: u32,
	lower_margin: u32,
	///length of horizontal sync
	hsync_len: u32,
	///length of vertical sync
	vsync_len: u32,
	///See FB_SYNC_ consts
	sync: u32,
	///See FB_VMODE_ consts
	vmode: u32,
	///angle we rotate counter clockwise
	rotate: u32,
	///colorspace for FOURCC-based modes
	colorspace: u32,
	///Reserved
	reserved: [u32;4],
}