use alloc::{string::String, vec, vec::Vec};
use uhv::{graphics::{Color, Line, Rect}, protocol::{WmEvent, WmRequest}};

use crate::canvas::Canvas;

const TITLE_BAR_H: i32 = 16;
const TITLE_PAD_X: i32 = 4;
pub type ClientId = u32;

const DEFAULT_BACKGROUND_COLOR: u32 = 0x696969;

pub struct ManagedWindow {
	pub id: u32,
	pub owner: ClientId,
	pub x: i32,
	pub y: i32,
	pub w: i32,
	pub h: i32,
	pub title: String,
	pub color: u32,
	pub ops: Vec<DrawOp>,
	pub front: Vec<DrawOp>,
	pub dirty: bool,
	pub close_btn: Rect,
	pub pixels: Vec<u32>
}


pub enum DrawOp {
	FillRect { x: i32, y: i32, w: i32, h: i32, color: u32 },
	DrawText { x: i32, y: i32, text:[u8;128], color: u32, scale: u32 },
	DrawLine { x0: i32, y0: i32, x1: i32, y1: i32, w:u32, color: u32 },
}


pub struct WindowManager {
	windows: Vec<ManagedWindow>,
	next_window_id: u32,
	focused: Option<u32>,
	drag: Option<DragState>,
	cursor_x: i32,
	cursor_y: i32,
	last_move: Option<(i32, i32)>,
	prev_left: bool,
	screen_w: i32,
	screen_h: i32,
	pub under_cursor: [u32; CURSOR_W * CURSOR_H],
	pub under_x: i32,
	pub under_y: i32,
	damage_x: i32,
	damage_y: i32,
	damage_w: i32,
	damage_h: i32,
}

struct DragState {
    window_id: u32,
    grab_dx: i32,
    grab_dy: i32,
}

pub const CURSOR_W: usize = 13;
pub const CURSOR_H: usize = 23;

impl WindowManager {
	pub fn new(screen_w: i32, screen_h: i32) -> Self {
		Self {
			windows: Vec::new(),
			next_window_id: 1,
			focused: None,
			drag:None,
			cursor_x: screen_w / 2,
			cursor_y: screen_h / 2,
			last_move: None,
			prev_left: false,
			screen_w,
			screen_h,
			under_cursor: [0; CURSOR_W * CURSOR_H],
			under_x: 0,
			under_y: 0,
			damage_x: 0,
			damage_y: 0,
			damage_w: 0,
			damage_h: 0,
		}
	}
	
	pub fn cursor_x(&self) -> i32 { self.cursor_x }
	pub fn cursor_y(&self) -> i32 { self.cursor_y }

	pub fn handle_request<F>(&mut self, client: ClientId, req: WmRequest, mut reply: F)
	where 
		F: FnMut(ClientId, WmEvent),
	{
		match req {
			WmRequest::CreateWindow { x, y, w, h, title } => {
				let title = decode_fixed_str(&title);
				let id = self.next_window_id;
				self.next_window_id += 1;
				let cw = w as usize;
				let ch = (h - TITLE_BAR_H) as usize;
				let win = ManagedWindow {
					id,
					owner: client,
					x,y,
					w: w.max(50),
					h: h.max(TITLE_BAR_H + 10),
					title,
					color: 0x696969,
					ops: Vec::new(),
					front: Vec::new(),
					dirty: true,
					close_btn: Rect::new((x + w.max(50)) - 15, (y + TITLE_BAR_H) - 15, 14, 14),
					pixels: vec![DEFAULT_BACKGROUND_COLOR; cw * ch],
				};

				self.windows.push(win);
				self.focus(id, client, &mut reply);
				reply(client, WmEvent::WindowCreated { id })
			}
			WmRequest::DestroyWindow { id } => {
				if self.owner_of(id) == Some(client) {
					self.destroy_window(id);
				}
			}
			WmRequest::FillRect { id, x, y, w, h, color } => {
				if let Some(win) = self.window_mut(id) {
					if win.owner == client {
						win.ops.push(DrawOp::FillRect { x, y, w, h, color });
						win.dirty = true;
					}
				}
			}
			

			WmRequest::DrawText { id, x, y, text, color, scale } => {
				if let Some(win) = self.window_mut(id) {
					if win.owner == client {
						win.ops.push(DrawOp::DrawText {
							x, y,
							text,
							color,
							scale,
						});
						win.dirty = true;
					}
				}
			}
			WmRequest::Present { id } => {
				if let Some(win) = self.window_mut(id) {
					Self::paint_front(win);
					win.dirty = true;
				}
            }
			WmRequest::DrawLine { id, x0, y0, x1, y1, w, color } => {
				if let Some(win) = self.window_mut(id) {
					if win.owner == client {
						win.ops.push(DrawOp::DrawLine { x0, y0, x1, y1, w, color });
						win.dirty = true;
					}
				}
			}
		}
	}

	pub fn route_input<F>(&mut self, cx:i32, cy: i32, left: bool, mut reply: F)
	where 
		F: FnMut(ClientId, WmEvent)
	{
		self.cursor_x = cx.clamp(0, self.screen_w - 1);
		self.cursor_y = cy.clamp(0, self.screen_h - 1);

		let cx = self.cursor_x;
		let cy = self.cursor_y;
		let pressed_edge = left && !self.prev_left;
		let released_edge = !left && self.prev_left;

		if pressed_edge {
			if let Some(idx) = self.hit_test(cx, cy) {
				let win_id = self.windows[idx].id;
				let owner = self.windows[idx].owner;
				let win = self.windows.remove(idx);
				self.windows.push(win);
				self.focus(win_id, owner, &mut reply);
				if self.on_close_btn(win_id, cx, cy) {
					reply(owner, WmEvent::CloseRequested { id: win_id });
				}
				if self.in_title_bar(win_id, cx, cy) {
					let win = self.window_ref(win_id).unwrap();
					self.drag = Some(DragState {
						window_id: win_id,
						grab_dx: cx - win.x,
						grab_dy: cy - win.y,
					});
				}
			} else {
				if let Some(old) = self.focused.take() {
					if let Some(owner) = self.owner_of(old) {
						reply(owner, WmEvent::FocusLost { id: old });
					}
				}
			}
		}

		if released_edge {
			self.drag = None;
		}

		if let Some(d) = &self.drag {
			let dx = cx - d.grab_dx;
			let dy = cy - d.grab_dy;
			let id = d.window_id;
			let w = self.window_ref(id).map(|w| w.w).unwrap_or(0);
			let new_x = dx.clamp(-w / 2, self.screen_w - w / 2);
			let new_y = dy.clamp(0, self.screen_h - TITLE_BAR_H);
			let moved = if let Some(win) = self.window_mut(id) {
				let old = (win.x, win.y, win.w, win.h);
				win.x = new_x;
				win.y = new_y;
				win.dirty = true;
				Some(old)
			} else {
				None
			};

			if let Some((old_x, old_y, w, h)) = moved {
				self.mark_damage(old_x, old_y, w, h);
				self.mark_damage(new_x, new_y, w, h);
			}
		}

		let target = self.drag.as_ref().map(|d| d.window_id)
			.or_else(|| self.hit_test(cx, cy).map(|i| self.windows[i].id));

		if let Some(id) = target {
			if let Some(owner) = self.owner_of(id) {
				let local_x = cx - self.window_ref(id).map(|w| w.x).unwrap_or(0);
				let local_y = cy - self.window_ref(id).map(|w| w.y).unwrap_or(0);
				if self.last_move != Some((cx, cy)) {
					reply(owner, WmEvent::MouseMove { x: local_x, y: local_y });
					self.last_move = Some((cx, cy));
				}
				if left != self.prev_left {
					reply(owner, WmEvent::MouseButton { button: 0, pressed: left, x: local_x, y: local_y });
				}
			}
		}

		self.prev_left = left;
	}

	pub fn any_dirty(&self) -> bool {
		self.windows.iter().any(|w| w.dirty)
	}

	pub fn compose(&mut self, canvas: &mut Canvas) {
		canvas.clear(0x000000);
		for win in &mut self.windows {
			Self::draw_window(canvas, win);
		}
	}

	fn draw_window(canvas: &mut Canvas, win: &mut ManagedWindow) {
		let ch = (win.h - TITLE_BAR_H).max(0) as usize;
		canvas.blit(win.x, win.y + TITLE_BAR_H, &win.pixels, win.w.max(0) as usize, ch);
		let tb = lighten(win.color, 5);
		canvas.fill_rect(win.x, win.y, win.w, TITLE_BAR_H, tb);
		canvas.draw_str(
			&win.title,
			win.x + TITLE_PAD_X,
			win.y + (TITLE_BAR_H - 8) / 2,
			Color::black().as_u32(),
			1,
		);
		//Draw the title bar buttons
		//close btn
		win.close_btn.set_pos((win.x + win.w) - 15, (win.y + TITLE_BAR_H) - 15);
		canvas.fill_rect(win.close_btn.x(), win.close_btn.y(), win.close_btn.w(), win.close_btn.h(), Color::red().as_u32());
		canvas.draw_line(&Line::new(win.close_btn.x()+5, win.close_btn.y()+5, (win.close_btn.x() + win.close_btn.w())-5, (win.close_btn.y()+win.close_btn.h())-5));
		canvas.draw_line(&Line::new((win.close_btn.x() + win.close_btn.w())-5, win.close_btn.y()+5, win.close_btn.x()+5, (win.close_btn.y()+win.close_btn.h())-5));

		win.dirty = false;
	}

	pub fn draw_cursor(&self, canvas: &mut Canvas) {
		let (x,y) = (self.cursor_x, self.cursor_y);
		let s = 2;
		let points = [
			(x,y),
			(x,y + 8 * s),
			(x + 2 * s, y + 6 * s),
			(x + 4 * s, y + 11 * s),
			(x + 6 * s, y + 10 * s),
			(x + 4 * s, y + 6 * s),
			(x + 6 * s, y + 6 * s)
		];

		for i in 0..points.len(){
			
			let startx = points[i].0;
			let starty = points[i].1;
			let endx = points[(i+1) % points.len()].0;
			let endy = points[(i+1) % points.len()].1;
			let ln = Line::new(startx, starty, endx, endy).with_color(Color::white());
			canvas.draw_line(&ln);
		}
	}

	pub fn place_cursor(&mut self, canvas: &mut Canvas) {
		canvas.read_rect(self.cursor_x, self.cursor_y, &mut self.under_cursor);
		self.under_x = self.cursor_x;
		self.under_y = self.cursor_y;
		self.draw_cursor(canvas);
	}

	pub fn move_cursor(&mut self, canvas: &mut Canvas) -> (i32,i32,i32,i32) {
		let old_x = self.under_x;
		let old_y = self.under_y;
		canvas.write_rect(old_x, old_y, &self.under_cursor);
		canvas.read_rect(self.cursor_x, self.cursor_y, &mut self.under_cursor);
		self.under_x = self.cursor_x;
		self.under_y = self.cursor_y;
		self.draw_cursor(canvas);
		let x = old_x.min(self.cursor_x);
		let y = old_y.min(self.cursor_y);
		let r = old_x.max(self.cursor_x) + CURSOR_W as i32;
		let b = old_y.max(self.cursor_y) + CURSOR_H as i32;
		(x, y, r - x, b - y)
	}

	fn window_ref(&self, id: u32) -> Option<&ManagedWindow> {
		self.windows.iter().find(|w| w.id == id)
	}

	fn window_mut(&mut self, id: u32) -> Option<&mut ManagedWindow> {
		self.windows.iter_mut().find(|w| w.id == id)
	}
	pub fn owner_of(&self, id: u32) -> Option<ClientId> {
		self.window_ref(id).map(|w| w.owner)
	}

	fn destroy_window(&mut self, id: u32) {
		let old = if let Some(win) = self.window_ref(id) {
			Some((win.x, win.y, win.w, win.h))
		} else {
			None
		};
		self.windows.retain(|w| w.id != id);

		if let Some((x,y,w,h)) = old {
			self.mark_damage(x, y, w, h);
		}

		if self.focused == Some(id) { self.focused = None; }
		if self.drag.as_ref().map(|d| d.window_id) == Some(id) { self.drag = None}
	}

	fn focus<F>(&mut self, id: u32, owner: ClientId, mut reply: F)
	where F: FnMut(ClientId, WmEvent)
	{
		if self.focused == Some(id) { return; }
		if let Some(old) = self.focused {
			if let Some(old_owner) = self.owner_of(old) {
				reply(old_owner, WmEvent::FocusLost { id:old });
			}
		}
		self.focused = Some(id);
		reply(owner, WmEvent::FocusGained { id });
	}
	fn hit_test(&self, x: i32, y: i32) -> Option<usize> {
        for (i, w) in self.windows.iter().enumerate().rev() {
            if x >= w.x && x < w.x + w.w && y >= w.y && y < w.y + w.h {
                return Some(i);
            }
        }
        None
    }
	fn in_title_bar(&self, id:u32, x:i32, y: i32) -> bool {
		match self.window_ref(id) {
			Some(w) => y >= w.y && y < w.y + TITLE_BAR_H && x >= w.x && x < w.x + w.w,
			None => false,
		}
	}

	fn on_close_btn(&self, id:u32, x:i32, y: i32) -> bool {
		match self.window_ref(id) {
			Some(w) => y >= w.close_btn.y() && y < w.close_btn.y() + TITLE_BAR_H && x >= w.close_btn.x() && x < w.close_btn.x() + w.close_btn.w(),
			None => false,
		}
	}

	pub fn focused(&self) -> Option<u32> {
		self.focused
	}

	fn mark_damage(&mut self, x: i32, y: i32, w: i32, h: i32) {
		if w <= 0 || h <= 0 { return; }
		if self.damage_w == 0 || self.damage_h == 0 {
			self.damage_x = x;
			self.damage_y = y;
			self.damage_w = w;
			self.damage_h = h;
			return;
		}

		let x1 = self.damage_x.min(x);
		let y1 = self.damage_y.min(y);
		let x2 = (self.damage_x + self.damage_w).max(x + w);
		let y2 = (self.damage_y + self.damage_h).max(y + h);
		self.damage_x = x1;
		self.damage_y = y1;
		self.damage_w = x2 - x1;
		self.damage_h = y2 - y1;
	}

	pub fn repair(&mut self, canvas: &mut Canvas) -> (i32,i32,i32,i32) {
		let old_cx = self.under_x;
		let old_cy = self.under_y;
		canvas.write_rect(old_cx, old_cy, &self.under_cursor);

		let mut extra = [(0i32,0,0,0); 16];
		let mut n = 0;
		for win in &self.windows {
			if win.dirty && n < extra.len() {
				extra[n] = (win.x, win.y, win.w, win.h);
				n += 1;
			}
		}
		for &(x,y,w,h) in &extra[..n] {
			self.mark_damage(x, y, w, h);
		}

		let dx = self.damage_x;
		let dy = self.damage_y;
		let dw = self.damage_w;
		let dh = self.damage_h;
		self.damage_w = 0;
		self.damage_h = 0;
		canvas.fill_rect(dx, dy, dw, dh, 0x000000);

		let mut x = dx;
		let mut y = dy;
		let mut right = dx + dw;
		let mut bottom = dy + dh;
		for win in &mut self.windows {
			if !rect_overlap(win.x, win.y, win.w, win.h, dx, dy, dw, dh) {
				continue;
			}
			x = x.min(win.x);
			y = y.min(win.y);
			right = right.max(win.x + win.w);
			bottom = bottom.max(win.y + win.h);
			Self::draw_window(canvas, win);
		}
		self.place_cursor(canvas);

		let cw = CURSOR_W as i32;
		let ch = CURSOR_H as i32;
		x = x.min(old_cx).min(self.under_x);
		y = y.min(old_cy).min(self.under_y);
		right = right.max(old_cx + cw).max(self.under_x + cw);
		bottom = bottom.max(old_cy + ch).max(self.under_y + ch);

		(x,y,right-x, bottom-y)
	}
	fn paint_front(win: &mut ManagedWindow) {
		let cw = win.w.max(0) as usize;
		let ch = (win.h - TITLE_BAR_H).max(0) as usize;
		let pixels = core::mem::take(&mut win.pixels);
		let mut client = Canvas::from_buf(cw, ch, pixels);
		for op in win.ops.drain(..) {
			match &op {
				DrawOp::FillRect { x, y, w, h, color } => {
					client.fill_rect(*x, *y, *w, *h, *color);
				},
				DrawOp::DrawText { .. } => {
					draw_text_op(&mut client, 0, 0, &op);
				},
				DrawOp::DrawLine { .. } => {
					draw_line_op(&mut client, 0, -TITLE_BAR_H, &op);
				}
			}
		}
		win.pixels = client.into_buf();
	}
}

fn decode_fixed_str(bytes: &[u8]) -> String {
	let s = core::str::from_utf8(bytes).unwrap_or("");
	String::from(s)
}

fn lighten(c: u32, amount: u32) -> u32 {
	let (r, g, b) = ((c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff);
	let f = |v: u32| (v + (255 - v) * amount / 100).min(255);
	(f(r) << 16) | (f(g) << 8) | f(b)	
}

fn draw_text_op(canvas: &mut Canvas, ox: i32, oy: i32, op: &DrawOp) {
    if let DrawOp::DrawText { x, y, text, color, scale } = op {
		let n = text.iter().position(|&b| b==0).unwrap_or(text.len());
		let s = core::str::from_utf8(&text[..n]).unwrap_or("");
		canvas.draw_str(s, ox + x, oy + y, *color, *scale);
    }
}


fn draw_line_op(canvas: &mut Canvas, ox: i32, oy: i32, op: &DrawOp) {
	if let DrawOp::DrawLine { x0, y0, x1, y1, w, color } = op {
		let line = uhv::graphics::Line::new(
			ox + x0, 
			oy + y0, 
			ox + x1, 
			oy + y1
		).with_color(Color::from_u32(*color)).with_width(*w);
		canvas.draw_line(&line)
	}

}

fn rect_overlap(ax: i32, ay: i32, aw: i32, ah: i32, bx: i32, by: i32, bw: i32, bh: i32) -> bool {
	ax < bx + bw && ax + aw > bx && ay < by + bh && ay + ah > by
}

