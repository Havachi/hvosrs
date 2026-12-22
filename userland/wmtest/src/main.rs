#![no_std]
#![no_main]
extern crate alloc;
use alloc::{collections::VecDeque, format, vec::Vec};
use spin::Mutex;
use uhv::{protocol::WmEvent, *};

const WIN_W: i32 = 200;
const WIN_H: i32 = 208;

static PLOT_HIST: Mutex<VecDeque<i32>> = Mutex::new(VecDeque::new()); 

#[unsafe(no_mangle)]
extern "Rust" fn main(_: isize, _: *const *const u8) -> i32 {
	println!("wmtest started");
	let Some(mut wm) = WmConnection::connect().ok() else { return -1; };
	let Ok(win_id) = wm.create_window(100, 100, WIN_W, WIN_H, b"wmtest") else { return -1; };
	println!("win_id: {}", win_id);
	let mut ftest = 0.0;
	let mut dir = true;
	let Ok(_) = wm.present(win_id) else { return -1; };
	loop {
		match wm.poll_event() {
			Ok(Some(WmEvent::CloseRequested { .. })) => break,
			Ok(_) => {}
			Err(_) => break,
		}
		let t = format!("val: {:.2}\0", ftest);

		let _ = wm.fill_rect(win_id, 0, 0, WIN_W, WIN_H, 0xa0a0a0);
		let _ = wm.draw_text(win_id, 10, 10,t.as_bytes(), 0xFFFFFF, 1);

		draw_slider(&mut wm, win_id, ftest);
		draw_color(&mut wm, win_id, ftest);
		plot_test(&mut wm, win_id, ftest);
			draw_circle(&mut wm, win_id, 100, 100 +(ftest * 10.0) as i32, 10 + (ftest * 10.0) as i32, 0x0000FF);
		let Ok(_) = wm.present(win_id) else { return -1; };
		if dir == true {
			ftest += 0.01;
		} else {
			ftest -= 0.01;
		}
		if ftest >= 1.0 {
			dir = false;
		}
		if ftest <= 0.01 {
			dir = true;
		}
		nanosleep(0, 16_000_000);
	}

	let _ = wm.destroy_window(win_id);
	0
}


fn draw_circle(wm: &mut WmConnection, win: WindowId, cx: i32, cy: i32, radius: i32, color: u32) {
	if radius < 0 { return; }
	let mut x = 0;
	let mut y = radius;
	let mut d = 1 - radius;

	draw_circle_octants(wm, win, cx, cy, x, y, color);

	while x < y {
		x += 1;
		if d < 0 {
			d += 2 * x + 1;
		} else {
			y -= 1;
			d += 2 * (x - y) + 1;
		}
		draw_circle_octants(wm, win, cx, cy, x, y, color);
	}
}

fn plot_test(wm: &mut WmConnection, win: WindowId, current: f32) {
	let mut hist = PLOT_HIST.lock();
	let total_w = (WIN_W - 20) as usize;
	let val = (current * 100.0) as i32;

	while hist.len() > total_w {
		hist.pop_back();
	}
	if hist.len() == total_w {
		hist.pop_back();
		hist.push_front(val);
	} else {
		hist.push_front(val);
	}

	for (i, v) in hist.iter().enumerate() {
		let _ = wm.plot(win, 190-i as i32, 50 - (*v/10), 0x00FF00);
	}
}

fn draw_slider(wm: &mut WmConnection, win: WindowId, current: f32) {
	let sx = 10 + (current * (WIN_W-20) as f32) as i32;
	let _ = wm.fill_rect(win, sx, 20, 3, 10, 0xFF0000);
}

fn draw_color(wm: &mut WmConnection, win: WindowId, current: f32) {
    const LUT_LEN: usize = 180;
    const GRADIENT: [u32; LUT_LEN] = {
        let mut lut = [0u32; LUT_LEN];
        let mut i = 0;
        while i < LUT_LEN {
            let scaled = (i as u64 * 6 * 65536) / (LUT_LEN as u64);
            let sector = (scaled >> 16) as u32;
            let frac = (((scaled & 0xFFFF) * 255) >> 16) as u32;
            let inv = 255 - frac;

            let (r, g, b) = match sector {
                0 => (255, frac, 0),
                1 => (inv, 255, 0),
                2 => (0, 255, frac),
                3 => (0, inv, 255),
                4 => (frac, 0, 255),
                _ => (255, 0, inv),
            };

            lut[i] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
            i += 1;
        }
        lut
    };

    let x: i32 = 10;
    let y: i32 = 30;
    let w: usize = 180;
    let h: i32 = 10;

    let offset = ((current * LUT_LEN as f32) as usize) % LUT_LEN;

    let mut col = 0;
    while col < w {
        let color = GRADIENT[(offset + col) % LUT_LEN];

        let mut run_w = 1;
        while col + run_w < w && GRADIENT[(offset + col + run_w) % LUT_LEN] == color {
            run_w += 1;
        }

        wm.fill_rect(win, x + col as i32, y, run_w as i32, h, color);
        col += run_w;
    }
}


fn draw_circle_octants(wm: &mut WmConnection, win: WindowId, cx: i32, cy: i32, x: i32, y: i32, color: u32) {
	let _ = wm.plot(win, cx+x, cy+y, color);
	let _ = wm.plot(win, cx-x, cy+y, color);
	let _ = wm.plot(win, cx+x, cy-y, color);
	let _ = wm.plot(win, cx-x, cy-y, color);
	let _ = wm.plot(win, cx+y, cy+x, color);
	let _ = wm.plot(win, cx-y, cy+x, color);
	let _ = wm.plot(win, cx+y, cy-x, color);
	let _ = wm.plot(win, cx-y, cy-x, color);
}