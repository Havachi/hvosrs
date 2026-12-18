#![no_std]
#![no_main]
extern crate alloc;
use alloc::{string::String, vec::Vec};
use uhv::{graphics::{Color, Rect, image::load_image}, protocol::WmEvent, screen::Screen, time::fmt_hms_buf, *};

const PANEL_COLOR: u32 = 0x666666;
const TASKBAR_HEIGHT: i32 = 30;
const CLOCK_PREF_W: i32 = 8*8 + 16;
const GAP: i32 = 4;

#[unsafe(no_mangle)]
extern "Rust" fn main(_: isize, _: *const *const u8) -> i32 {
	println!("desk running");
	let Ok(mut wm) = WmConnection::connect() else {
		return -1;
	};
	let Ok(screen) = WmConnection::get_screen(0) else { return -1; };
	let Ok(desktop_id) = create_background(&mut wm, screen) else { return -1 };
	let Ok(mut bar) = Taskbar::empty(&mut wm, screen) else { return -1; };
	bar.add_item(TaskbarItem::start());
	bar.add_item(TaskbarItem::spacer());
	bar.add_item(TaskbarItem::clock());

	if bar.draw(&mut wm).is_err() {
		destroy_desk(&mut wm, desktop_id, &bar);
		return -1;
	}

	let _ = wm.present(desktop_id);
	let _ = wm.present(bar.id);

	loop {
		let _ = update_clock(&mut wm, &bar);
		loop {
			match wm.poll_event() {
				Ok(Some(WmEvent::CloseRequested { .. })) => {
					destroy_desk(&mut wm, desktop_id, &bar);
					return 0;
				}
				Ok(Some(WmEvent::MouseButton { id, button, pressed, x, y })) => {
					if !pressed || button != 0 { break; }
					if !bar.on_click_menu(&mut wm, id, y) {
						bar.on_click(&mut wm, id, x, y);
					}
					
				}
				Ok(_) => {break}
				Err(_) => {
					destroy_desk(&mut wm, desktop_id, &bar);
					return -1;
				}
			}
		}
		nanosleep(0, 4_000_000);
	}
}

fn destroy_desk(wm: &mut WmConnection, desktop_id: WindowId, bar: &Taskbar) {
	for slot in &bar.slots {
		if let BarItemKind::Start { menu: Some(id), .. } = slot.kind {
			let _ = wm.destroy_window(id);
		}
	}
	let _ = wm.destroy_window(bar.id);
	let _ = wm.destroy_window(desktop_id);
}

fn create_background(wm: &mut WmConnection, screen: Screen) -> Result<WindowId, i64> {
	let desktop_id =  wm.create_desktop(0, 0,screen.width as i32, screen.height as i32)?;
	wm.fill_rect(desktop_id, 0, 0, screen.width as i32, screen.height as i32, 0x0)?;
	draw_file(wm, desktop_id, "/usr/share/wallpaper/wp.bmp\0", 0, 0)?;
	Ok(desktop_id)
}

fn update_clock(wm: &mut WmConnection, bar: &Taskbar) -> Result<(), i64> {
	let Some(slot) = bar.slots.iter().find(|s| matches!(s.kind, BarItemKind::Clock)) else {
		return Ok(());
	};
	let lx = slot.rect.x() - bar.x;
	let ly = slot.rect.y() - bar.y;
	let w = slot.rect.w();
	let h = slot.rect.h();
	let mut dt = SysTime{ millis: 0 };
	sys_clock_gettime(0, &mut dt);
	let mut timebuf = [0u8;32];
	let text = fmt_hms_buf(dt.millis, &mut timebuf);
	let base = Color::from_u32(PANEL_COLOR);
	wm.fill_rect(bar.id, lx+3, ly+3, w-6, h-6, base.darken(15).as_u32())?;
	wm.fill_rect(bar.id, lx+4, ly+4, w-8, h-8, base.darken(10).as_u32())?;
	let tx = lx + w / 2 - text.len() as i32 * 4;
	let ty = ly + h / 2 - 4;
	wm.draw_text(bar.id, tx, ty, text, 0xFFFFFF, 1)?;
	wm.present(bar.id)?;
	Ok(())
}

fn draw_file(wm: &mut WmConnection, win: WindowId, path: &str, x: i32, y: i32) -> Result<(), i64> {
	let image = load_image(path).map_err(|err| match err {
		uhv::graphics::image::ImageError::Io(n) => n,
		_ => -1,
	})?;
	wm.draw_image(win, x, y, &image)
}



type ClickFn = fn(&mut WmConnection, &mut TaskbarItem);

pub struct TaskbarItem {
	kind: BarItemKind,
	rect: Rect,
	on_click: Option<ClickFn>,
	pref_w: i32,
	min_w: i32,
	flex: i32,
}

impl TaskbarItem {
	pub fn start() -> Self {
		Self {
			kind: BarItemKind::Start { pressed: false, menu: None, entries: scan_app() },
			rect: Rect::new(0, 0, 0, 0),
			on_click: Some(toggle_start_menu),
			pref_w: 5*8+8,
			min_w: 5*8,
			flex: 0,
		}
	}
	pub fn spacer() -> Self {
		Self {
			kind: BarItemKind::Spacer,
			rect: Rect::new(0, 0, 0, 0),
			on_click: None,
			pref_w: 0,
			min_w: 0,
			flex: 1,
		}
	}
	pub fn clock() -> Self {
		Self {
			kind: BarItemKind::Clock,
			rect: Rect::new(0, 0, 0, 0),
			on_click: None,
			pref_w: CLOCK_PREF_W,
			min_w: 8 * 8,
			flex: 0,
		}
	}
}

pub enum BarItemKind {
	Start { pressed: bool, menu: Option<WindowId>, entries: Vec<MenuEntry>},
	Spacer,
	Clock,
}

pub struct Taskbar {
	id: WindowId,
	x: i32,
	y: i32,
	w: i32,
	h: i32,
	slots: Vec<TaskbarItem>,
}

impl Taskbar {
 	pub fn empty(wm: &mut WmConnection, screen: Screen) -> Result<Taskbar, i64> {
		let sw = screen.width as i32;
		let sh = screen.height as i32;
		let taskbar_id = wm.create_panel(
			0,
			sh - TASKBAR_HEIGHT,
			sw,
			TASKBAR_HEIGHT
		)?;
		wm.fill_rect(taskbar_id, 0, 0, sw, TASKBAR_HEIGHT, PANEL_COLOR)?;
		let taskbar = Taskbar {
			id: taskbar_id,
			x: 0,
			y: sh - TASKBAR_HEIGHT,
			w: sw,
			h: TASKBAR_HEIGHT,
			slots: Vec::new(),
		};
		Ok(taskbar)
	}
	
	pub fn on_click(&mut self, wm: &mut WmConnection, id: WindowId, x: i32, y: i32) {
		if id != self.id { return; }
		let x = self.x + x;
		let y = self.y + y;
		
		let Some(slot) = self.slots.iter_mut().find(|s|
			x >= s.rect.x() && x <= s.rect.x() + s.rect.w()
			&& y >= s.rect.y() && y <= s.rect.y() + s.rect.h()
		) else { return; };
		if let Some(f) = slot.on_click {
			f(wm, slot)
		}
	}

	pub fn draw(&mut self, wm: &mut WmConnection) -> Result<(), i64> {

		wm.fill_rect(self.id, 0, 0, self.w, self.h, PANEL_COLOR)?;
		let panel = Rect::new(self.x, self.y, self.w, self.h);
		let base = Color::from_u32(PANEL_COLOR);
		for slot in &self.slots {
			if !panel.contains(slot.rect.x(), slot.rect.y()) {
				continue;
			}
			let lx = slot.rect.x() - self.x;
			let ly = slot.rect.y() - self.y;
			let w = slot.rect.w();
			let h = slot.rect.h();
			
			match &slot.kind {
				BarItemKind::Start { pressed, ..} => {
					let bx = lx + 3;
					let by = ly + 3;
					let bw = w - 4;
					let bh = h - 6;
					let color = if *pressed { base.darken(40)} else{ base };
					wm.fill_rect(self.id, bx, by, bw + 2, bh + 2, base.darken(40).as_u32())?;
					wm.fill_rect(self.id, bx - 1, by - 1, bw + 1, bh + 1, base.lighten(40).as_u32())?;
					wm.fill_rect(self.id, bx, by, bw, bh, color.as_u32())?;
					let label = b"Start";
					let tx = lx + w / 2 - label.len() as i32 * 4;
					let ty = ly + h / 2 - 4;
					wm.draw_text(self.id, tx, ty, label, 0xFFFFFF, 1)?;
				},
				BarItemKind::Spacer => {},
				BarItemKind::Clock => {
					wm.fill_rect(self.id, lx + 3, ly + 3, w - 6, h - 6, base.darken(15).as_u32())?;
				},
			}
		}			
		Ok(())
	}

	pub fn add_item(&mut self, item: TaskbarItem) {
		self.slots.push(item);
		self.relayout();
	}

	pub fn remove_item(&mut self, index: usize) -> TaskbarItem {
		let item = self.slots.remove(index);
		self.relayout();
		item
	}

	pub fn relayout(&mut self) {
		let n = self.slots.len();
		if n == 0 { return; }

		let gaps = (n as i32 - 1) * GAP;

		let mut fixed = gaps;
		let mut flex_sum = 0;
		for item in &self.slots {
			if item.flex == 0 {
				fixed += item.pref_w;
			} else {
				flex_sum += item.flex;
			}
		}
		let free = self.w - fixed;

		let mut widths = Vec::with_capacity(n);
		if free >= 0 {
			let mut remaining = free;
			let mut flex_left = flex_sum;
			for item in &self.slots {
				if item.flex == 0 || flex_left == 0 {
					widths.push(item.pref_w);
				} else {
					let w = remaining * item.flex / flex_left;
					remaining -= w;
					flex_left -= item.flex;
					widths.push(w);
				}
			}
		} else {
			let mut deficit = -free;
			for item in &self.slots {
				if item.flex > 0 {
					deficit += item.min_w;
				}
			}
			for item in &self.slots {
				if item.flex > 0 {
					widths.push(item.min_w);
				} else {
					let shrink = deficit.min(item.pref_w - item.min_w);
					deficit -= shrink;
					widths.push(item.pref_w - shrink);
				}
			}
		}

		let mut x = self.x;
		for (item, w) in self.slots.iter_mut().zip(widths) {
			item.rect.set_pos(x, self.y);
			item.rect.set_size(w, self.h);
			x += w + GAP;
		}

	}
	pub fn on_click_menu(&mut self, wm: &mut WmConnection, id: WindowId, y: i32) -> bool {
		let Some(slot) = self.slots.iter_mut().find(|slot| {
			matches!(slot.kind, BarItemKind::Start { menu: Some(menu_id), .. } if menu_id == id)
		}) else {
			return false;
		};
		let row = (y - 4) / MENU_ROW;
		if let BarItemKind::Start { entries, ..} = &mut slot.kind {
			if row >= 0 && (row as usize) < entries.len() {
				if let Some(entry) = entries.get(row as usize) {
					launch(entry.path.clone(), entry.terminal);
				}
			}
		} 

		if let BarItemKind::Start { pressed, menu,.. } = &mut slot.kind {
			if let Some(menu_id) = menu.take() {
				let _ = wm.destroy_window(menu_id);
			}
			*pressed = false;
		}
		let _ = self.draw(wm);
		let _ = wm.present(self.id);
		true
	}


}

pub fn toggle_start_menu(wm: &mut WmConnection, item: &mut TaskbarItem) {
	let BarItemKind::Start { pressed, menu, entries} = &mut item.kind else { return; };
	if let Some(id) = menu.take() {
		let _ = wm.destroy_window(id);
		*pressed = false;
		return;
	}
	*entries = scan_app();

	let menu_h = (8 + entries.len() as i32 * MENU_ROW).min(MENU_MIN_H);
	let Ok(id) = wm.create_popup(item.rect.x(), item.rect.y() - menu_h, MENU_W, menu_h) else { return; };
	let base_color = Color::from_u32(PANEL_COLOR);
	let _ = wm.fill_rect(id, 0, 0, MENU_W, menu_h, base_color.as_u32());
	for (i, entry) in entries.iter().enumerate() {
		let y = (i as i32 * MENU_ROW) + 4;
		let _ = wm.draw_button(id, 4, y, MENU_W - 8, MENU_ROW - 4, base_color.darken(10).as_u32(), &entry.label, 0xFFFFFF, 1);
	}
	let _ = wm.present(id);
	*menu = Some(id);
	*pressed = true;
}


pub struct MenuEntry { label: Vec<u8>, path: Vec<u8>, terminal: bool }

const MENU_W: i32 = 160;
const MENU_ROW: i32 = 24;
const MENU_MIN_H: i32 = MENU_ROW * 4;
fn launch(path: Vec<u8>, term: bool) {
	if term == true {

	} else {
		let pid = fork();
		if pid == 0 {
			let argv: [*const u8; 2] = [path.as_ptr(), core::ptr::null()];
			execve(&path, argv.as_ptr(), core::ptr::null());
			exit(1)
		}
	}
}

fn scan_app() -> Vec<MenuEntry> {
	const APPS: &str = "/usr/share/applications";
	let fd = open(APPS.as_bytes(), (VfsFileOpenflags::O_DIRECTORY | VfsFileOpenflags::O_RDONLY).bits() as u64);
	if fd < 0 {
		return Vec::new();
	}

	let mut names = Vec::new();
	let mut raw = [0u8; 512];
	loop {
		let n = getdents(fd, &mut raw);
		if n <= 0 {
			break;
		}
		let mut off = 0usize;
		while off + 19 <= n as usize {
			let reclen = u16::from_le_bytes([raw[off + 16], raw[off +17]]) as usize;
			if reclen == 0 || off + reclen > n as usize {
				break;
			}
			let name_end = raw[off + 19..off + reclen].iter().position(|&b| b == 0).unwrap_or(0);
			let name = &raw[off + 19..off + 19 + name_end];
			if raw[off + 18] == 8 && name.ends_with(b".desktop") {
				names.push(name.to_vec());
			}
			off += reclen;
		}
	}
	close(fd);
	let mut entries = Vec::new();
	for name in names {
		let mut path = String::from(APPS);
		path.push('/');
		path.push_str(core::str::from_utf8(&name).unwrap_or(""));
		let Ok(text) = read_file(&path) else { continue };
		let Some(entry) = parse_desktop(&text) else { continue };
		entries.push(entry);
	}
	entries.sort_by(|a, b| a.label.cmp(&b.label));
	return entries;
}

fn parse_desktop(buf: &[u8]) -> Option<MenuEntry> {
    let mut label = None;
    let mut path = None;
    let mut terminal = false;
    for line in buf.split(|&b| b == b'\n') {
        let line = line.strip_suffix(&[b'\r']).unwrap_or(line);
        let Some(eq) = line.iter().position(|&b| b == b'=') else { continue };
        let key = &line[..eq];
        let value = &line[eq + 1..];
        if key == b"Name" && label.is_none() {
            label = Some(value.to_vec());
        } else if key == b"Exec" && path.is_none() {
            let mut path_bytes = value.to_vec();
            path_bytes.push(0);
            path = Some(path_bytes);
        } else if key == b"Terminal" {
            terminal = value == b"true";
        }
    }
    Some(MenuEntry { label: label?, path: path?, terminal })
}