use spin::Mutex;
use x86_64::{PhysAddr, VirtAddr};

use crate::{drivers::display::display::KernelDisplay, ksprint, memory::{PAGE_SIZE, pmm::PhysAllocator, vmm::{phys_to_virt, virt_to_phys}}};



pub static FBDEV: Mutex<lazyinit::LazyInit<FbDevice>> = Mutex::new(lazyinit::LazyInit::new());


#[derive(Debug, Clone, Copy)]
pub struct FbInfo {
	pub width: u32,
	pub height: u32,
	pub pitch: u32,
	pub bpp: u32,
	pub len: u64,
}

pub struct FbDevice {
	info: FbInfo,
	live_fb_phys: PhysAddr,
	live_pitch: u64,
	back_phys: PhysAddr,
	back_frames: usize,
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
}


pub fn init(fb: &limine::framebuffer::Framebuffer) {
	FBDEV.lock().call_once(|| FbDevice::init(fb)).and_then(|fbd| {
		fbd.flush();
		Some(())
	});

}