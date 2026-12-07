use alloc::{string::String, vec::Vec};
use uhv::{graphics::{Color, Line, Rect}, protocol::{WmEvent, WmRequest}};

use crate::canvas::Canvas;

const TITLE_BAR_H: i32 = 16;
const TITLE_PAD_X: i32 = 4;
pub type ClientId = u32;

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
	pub close_btn: Rect
}


pub enum DrawOp {
	FillRect { x: i32, y: i32, w: i32, h: i32, color: u32 },
	DrawText { x: i32, y: i32, text:String, color: u32, scale: u32 },
	DrawLine { x0: i32, y0: i32, x1: i32, y1: i32, w:u32, color: u32 },
}


pub struct WindowManager {
	windows: Vec<ManagedWindow>,
	next_window_id: u32,
	focused: Option<u32>,
	drag: Option<DragState>,
	cursor_x: i32,
	cursor_y: i32,
	prev_left: bool,
	screen_w: i32,
	screen_h: i32,
}

struct DragState {
    window_id: u32,
    grab_dx: i32,
    grab_dy: i32,
}


impl WindowManager {
	pub fn new(screen_w: i32, screen_h: i32) -> Self {
		Self {
			windows: Vec::new(),
			next_window_id: 1,
			focused: None,
			drag:None,
			cursor_x: screen_w / 2,
			cursor_y: screen_h / 2,
			prev_left: false,
			screen_w,
			screen_h,
		}
	}
	
	pub fn handle_request<F>(&mut self, client: ClientId, req: WmRequest, mut reply: F)
	where 
		F: FnMut(ClientId, WmEvent),
	{
		match req {
			WmRequest::CreateWindow { x, y, w, h, title } => {
				let title = decode_fixed_str(&title);
				let id = self.next_window_id;
				self.next_window_id += 1;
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
					close_btn: Rect::new((x + w.max(50)) - 15, (y + TITLE_BAR_H) - 15, 14, 14)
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
							text: decode_fixed_str(&text),
							color,
							scale,
						});
						win.dirty = true;
					}
				}
			}
			WmRequest::Present { id } => {
				if let Some(win) = self.window_mut(id) {
					win.front = core::mem::take(&mut win.ops);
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
			if let Some(win) = self.window_mut(id) {
				win.x = new_x;
				win.y = new_y;
				win.dirty = true;
			}
		}

		let target = self.drag.as_ref().map(|d| d.window_id)
			.or_else(|| self.hit_test(cx, cy).map(|i| self.windows[i].id));

		if let Some(id) = target {
			if let Some(owner) = self.owner_of(id) {
				let local_x = cx - self.window_ref(id).map(|w| w.x).unwrap_or(0);
				let local_y = cy - self.window_ref(id).map(|w| w.y).unwrap_or(0);
				reply(owner, WmEvent::MouseMove { x: local_x, y: local_y });
				if left != self.prev_left {
					reply(owner, WmEvent::MouseButton { button: 0, pressed: left, x: local_x, y: local_y });
				}
			}
		}

		self.prev_left = left;
	}

	pub fn compose(&mut self, canvas: &mut Canvas) {
		canvas.clear(0x000000);
		for win in &mut self.windows {
			//if !win.dirty {continue;}
			canvas.fill_rect(win.x, win.y, win.w, win.h, win.color);
			let tb = lighten(win.color, 5);
			//Draw the title bar
			canvas.fill_rect(win.x, win.y, win.w, TITLE_BAR_H, tb);
			let t = uhv::graphics::Text::new(
				win.title.clone(), 
				win.x + TITLE_PAD_X, 
				win.y + (TITLE_BAR_H - 8) / 2, 
				uhv::graphics::Color::black()
			);
			//draw the title bar text
			canvas.draw_text(&t);
			//Draw the title bar buttons
			//close btn
			win.close_btn.set_pos((win.x + win.w) - 15, (win.y + TITLE_BAR_H) - 15);
			canvas.fill_rect(win.close_btn.x(), win.close_btn.y(), win.close_btn.w(), win.close_btn.h(), Color::red().as_u32());
			canvas.draw_line(&Line::new(win.close_btn.x()+5, win.close_btn.y()+5, (win.close_btn.x() + win.close_btn.w())-5, (win.close_btn.y()+win.close_btn.h())-5));
			canvas.draw_line(&Line::new((win.close_btn.x() + win.close_btn.w())-5, win.close_btn.y()+5, win.close_btn.x()+5, (win.close_btn.y()+win.close_btn.h())-5));

			for op in &win.front {
				match op {
					DrawOp::FillRect { x, y, w, h, color } => {
						canvas.fill_rect_at(win.x, win.y + TITLE_BAR_H, *x, *y, *w, *h, *color)
					}
					DrawOp::DrawText { .. } => {
						draw_text_op(canvas, win.x, win.y+TITLE_BAR_H, op)
					}
					DrawOp::DrawLine { .. } => {
						draw_line_op(canvas, win.x, win.y, op)
					}
				}
			}
			win.dirty = false;
		}

		self.draw_cursor(canvas);

	}

	fn draw_cursor(&self, canvas: &mut Canvas) {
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
		self.windows.retain(|w| w.id != id);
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

fn decode_color(c: u32) -> uhv::graphics::Color {
    uhv::graphics::Color::new(((c >> 16) & 0xff) as u8, ((c >> 8) & 0xff) as u8, (c & 0xff) as u8)
}

fn draw_text_op(canvas: &mut Canvas, ox: i32, oy: i32, op: &DrawOp) {
    if let DrawOp::DrawText { x, y, text, color, scale } = op {
        let t = uhv::graphics::Text::new(
            text.clone(),
            ox + x,
            oy + y,
            uhv::graphics::Color::from_u32(*color),
        ).with_scale(*scale);
        canvas.draw_text(&t);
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