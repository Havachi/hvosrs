#![no_std]
#![no_main]
extern crate alloc;
use uhv::{graphics::Color, protocol::WmEvent, time::fmt_hms_buf, *};


#[unsafe(no_mangle)]
extern "Rust" fn main(_: isize, _: *const *const u8) -> i32 {

	let Ok(mut wm) = WmConnection::connect() else {
		return -1;
	};

	let Ok(win) = wm.create_window(50, 50, 100, 55, b"hvclock\0") else {
		return -1;
	};
	let _=  wm.fill_rect(win, 0, 0, 100, 50, 0xA0A0A0);
	loop {
		let _ = update_clock(&mut wm, win);
		match wm.poll_event() {
			Ok(Some(WmEvent::CloseRequested { .. })) => break,
			Ok(_) => {},
			Err(_) => break,
		}
		nanosleep(0, 50_000_000);
	}
	let _ = wm.destroy_window(win);
	0
}

fn update_clock(wm: &mut WmConnection, win: WindowId) -> Result<(), i64> {

	let lx = 0;
	let ly = 0;
	let w = 100;
	let h = 40;
	let mut dt = SysTime{ millis: 0 };
	sys_clock_gettime(0, &mut dt);
	let mut timebuf = [0u8;32];
	let text = fmt_hms_buf(dt.millis, &mut timebuf);
	let base = Color::from_u32(0xa0a0a0);
	wm.fill_rect(win, lx+3, ly+3, w-6, h-6, base.darken(15).as_u32())?;
	wm.fill_rect(win, lx+4, ly+4, w-8, h-8, base.darken(10).as_u32())?;
	let tx = lx + w / 2 - text.len() as i32 * 4;
	let ty = ly + h / 2 - 4;
	wm.draw_text(win, tx, ty, text, 0xFFFFFF, 1)?;
	wm.present(win)?;
	Ok(())
}