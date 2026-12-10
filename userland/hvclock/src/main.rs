#![no_std]
#![no_main]
extern crate alloc;
use uhv::{protocol::WmEvent, *};


#[unsafe(no_mangle)]
extern "Rust" fn main(_: isize, _: *const *const u8) -> i32 {

	let Ok(mut wm) = WmConnection::connect() else {
		return -1;
	};

	let Ok(win) = wm.create_window(50, 50, 200, 140, b"hvclock\0") else {
		return -1;
	};
	
	let mut dt = SysTime {
		millis: 0,
	};
	sys_clock_gettime(0, &mut dt);
	let mut timebuf = [0u8;32];
	loop {
		let text: &[u8] = fmt_hms_buf(dt.millis, &mut timebuf);
		if wm.fill_rect(win, 0, 0, 200, 140-16, 0x696969).is_err(){
			break;
		};
		if wm.fill_rect(win, ((200 - (16*text.len() as i32)) / 2) - 5, ((140-16)/2-8)- 5, 5 + (16*text.len() as i32) + 5 , 10 + 16, 0x0).is_err(){
			break;
		}
		if wm.draw_text(win, (200 - (16*text.len() as i32)) / 2, (140-16)/2-8, text, 0xfcfcfa, 2).is_err() {
			break;
		}
		let _ = wm.present(win);
		nanosleep(0,50_000_000);
		sys_clock_gettime(0, &mut dt);
		match wm.poll_event() {
			Ok(Some(WmEvent::CloseRequested { .. })) => break,
			Ok(_) => {},
			Err(_) => break,
		}
	}
	let _ = wm.destroy_window(win);
	0
}

pub fn fmt_hms_buf(millis: u64, out: &mut [u8]) -> &[u8] {
    let day_secs = (millis / 1_000) % 86_400;
    let hours = (day_secs / 3_600) as u8;
    let mins = ((day_secs % 3_600) / 60) as u8;
    let secs = (day_secs % 60) as u8;

    let mut pos = 0;

    for &b in &[
        b'0' + (hours / 10),
        b'0' + (hours % 10),
        b':',
        b'0' + (mins / 10),
        b'0' + (mins % 10),
        b':',
        b'0' + (secs / 10),
        b'0' + (secs % 10),
    ] {
        if pos < out.len() {
            out[pos] = b;
            pos += 1;
        }
    }

    &out[..pos]
}