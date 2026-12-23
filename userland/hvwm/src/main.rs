#![no_std]
#![no_main]
pub mod canvas;
pub mod wm;
pub mod fb;
pub mod window;

extern crate alloc;
use alloc::vec::Vec;
use uhv::{display::{FbFixScreenInfo, FbVarScreenInfo}, ioctl::{WM_IOCTL_CLAIM_OWNER, WM_IOCTL_POP_CLOSED, WM_IOCTL_POP_REQUEST, WM_IOCTL_PUSH_EVENT}, protocol::{WmEvent, WmRequest}, *};

use crate::{canvas::Canvas, fb::Framebuffer, window::ManagedWindow, wm::WindowManager};


pub fn init_framebuffer() -> Result<Framebuffer, i64>{

	let fb_fd = open(b"/dev/fb0", (VfsFileOpenflags::O_RDWR | VfsFileOpenflags::O_NONBLOCK).bits() as u64);
	if fb_fd < 0 {
		return Err(-1);
	}
	let mut buf = [0u8; 4096];

	let ret = ioctl(fb_fd, FBIOGET_FSCREENINFO as u32, 0, &mut buf);
	if ret < 0 {
		eprintln!("Failed to ioctl the framebuffer: {}", errno_to_str(ret));
		return Err(-1);
	}
	let fix = unsafe { FbFixScreenInfo::from_raw(&buf[0..size_of::<FbFixScreenInfo>()]) };

	let ret = ioctl(fb_fd, FBIOGET_VSCREENINFO as u32, 0, &mut buf[size_of::<FbFixScreenInfo>()..]);
	if ret < 0 {
		eprintln!("Failed to ioctl the framebuffer: {}", errno_to_str(ret));
		return Err(-1);
	}
	let var = unsafe { FbVarScreenInfo::from_raw(&buf[size_of::<FbFixScreenInfo>()..size_of::<FbVarScreenInfo>()]) };
	let smemlen= fix.smem_len as u64;
	let prot = MmapProt::PROT_READ | MmapProt::PROT_WRITE;
	let flags = MmapFlags::MAP_SHARED;
	let mapped = mmap(0, smemlen, prot.bits() as u64, flags.bits() as u64, fb_fd, 0);
	if mapped < 0 {
		eprintln!("Failed to mmap: {}", errno_to_str(mapped));
		return Err(-1);
	}
	let stride = fix.line_length as usize / 4;
	Ok(Framebuffer::new(var.xres as usize, var.yres as usize, stride, mapped as *mut u32, fb_fd))
}

#[unsafe(no_mangle)]
extern "Rust" fn main(_: isize, _: *const *const u8) -> i32 {
	println!("wm started");
	let flags_rdwnb = (VfsFileOpenflags::O_RDWR | VfsFileOpenflags::O_NONBLOCK).bits() as u64;

	let wm_fd = open(b"/dev/wm", flags_rdwnb);
	if wm_fd < 0 {
		eprintln!("wm: open /dev/wm failed: {}", errno_to_str(wm_fd));
		return -1;
	}
	let r = ioctl(wm_fd, WM_IOCTL_CLAIM_OWNER, 0, &mut []);
	if r < 0 {
		eprintln!("wm: CLAIM_OWNER failed: {}", errno_to_str(r));
		return -1;
	}
	println!("wm claimed");
	let Ok(fb) = init_framebuffer() else { exit(3) };

	let mouse_fd = open(b"/dev/mouse0", VfsFileOpenflags::O_NONBLOCK.bits() as u64);
	let kbd_fd = open(b"/dev/event0", VfsFileOpenflags::O_NONBLOCK.bits() as u64);
	let mut canvas = Canvas::new(fb.fb_width, fb.fb_height);
	let mut wm = WindowManager::new(fb.fb_width as i32, fb.fb_height as i32);
	let mut req_buf = [0u8; 4096];
	let (mut cx, mut cy) = (fb.fb_width as i32 / 2, fb.fb_height as i32 / 2);
	let mut left = false;
	const FRAME_MS: u64 = 16;
	wm.compose(&mut canvas);
	wm.place_cursor(&mut canvas);
	wm.draw_cursor(&mut canvas);
	fb.present(canvas.as_slice());


	loop {
		let frame_start = mono_ms();
		loop {
			let r = ioctl(wm_fd, WM_IOCTL_POP_REQUEST, 0, &mut req_buf);
			if r < 0 {break;}
			let count = u32::from_le_bytes(req_buf[0..4].try_into().unwrap()) as usize;
			let rec_size = 4 + core::mem::size_of::<WmRequest>();

			for i in 0..count {
				let off = 4 + i * rec_size;
				let client = u32::from_le_bytes(req_buf[off..off + 4].try_into().unwrap());
				let req = unsafe {
					core::ptr::read_unaligned(req_buf.as_ptr().add(off + 4) as *const WmRequest)
				};
				wm.handle_request(client, req, |cid, evt| push_event(wm_fd, cid, &evt));
			}

		}
		poll_closed(wm_fd, &mut wm);
		let prev_cx = cx;
		let prev_cy = cy;
		poll_mouse(mouse_fd, &mut cx, &mut cy, &mut left, fb.fb_width as i32, fb.fb_height as i32);
		poll_keyboard(kbd_fd, &mut |ch, pressed| {
			if !pressed { return; }
			if let Some(win_id) = wm.focused() {
				if let Some(owner) = wm.owner_of(win_id) {
					push_event(wm_fd, owner, &WmEvent::Key { code:ch, pressed: true });
				}
			}
		});

		wm.route_input(cx, cy, left, |cid, evt| push_event(wm_fd, cid, &evt));
		if wm.any_dirty() {
			let (x,y,w,h) = wm.repair(&mut canvas);
			fb.present_rect(canvas.as_slice(), x,y,w,h);
		} else if cx != prev_cx || cy != prev_cy {
			let (union_x, union_y, union_w, union_h) = wm.move_cursor(&mut canvas);
			fb.present_rect(canvas.as_slice(), union_x, union_y, union_w, union_h);
		}
		let elapsed = mono_ms().saturating_sub(frame_start);
		if elapsed < FRAME_MS {
			nanosleep(0, ((FRAME_MS - elapsed) as i64) * 1_000_000);
		}
	}
}

fn mono_ms() -> u64 {
	let mut time = SysTime::default();
	let _ = sys_clock_gettime(1, &mut time);
	time.millis
}

fn poll_closed(wm_fd: i64, wm: &mut WindowManager) {
	let mut buf = [0u8; 4];
	loop {
		let r = ioctl(wm_fd, WM_IOCTL_POP_CLOSED, 0, &mut buf);
		if r < 0 {
			break;
		}
		wm.destroy_client(u32::from_le_bytes(buf), |cid, evt| push_event(wm_fd, cid, &evt));
	}
}

fn push_event(wm_fd: i64, client: u32, evt: &WmEvent){
	let bytes = unsafe {
		core::slice::from_raw_parts_mut(evt as *const _ as *mut u8, core::mem::size_of::<WmEvent>())
	};
	let _ = ioctl(wm_fd, WM_IOCTL_PUSH_EVENT, client, bytes);
}

fn poll_mouse(fd: i64, cx: &mut i32, cy: &mut i32, prev_left: &mut bool, screen_w: i32, screen_h: i32) {
	let mut data = [0u8;3];
	while read(fd, &mut data) == 3 {
		let dx = data[0] as i8 as i32; 
		let dy = data[1] as i8 as i32; 
		*cx = (*cx + dx).clamp(0, screen_w - 1);
		*cy = (*cy - dy).clamp(0, screen_h - 1);
		*prev_left = data[2] & 0x1 != 0;
	}
}

fn poll_keyboard(kbd_fd: i64, emit: &mut dyn FnMut(u32, bool)) {
    let mut buf = [0u8; 32];
    loop {
        let n = read(kbd_fd, &mut buf);
        if n < 2 { break; }
        let mut i = 0;
        while i + 2 <= n as usize {
            let ch = buf[i] as u32;
            let pressed = buf[i + 1] != 0;
            if ch != 0 {
                emit(ch, pressed);
            }
            i += 2;
        }
        if (n as usize) < buf.len() { break; }
    }
}
