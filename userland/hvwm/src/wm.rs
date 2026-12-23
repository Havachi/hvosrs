use alloc::{string::String, vec, vec::Vec};
use once_cell::race::OnceBox;
use uhv::{graphics::{Color, DEFAULT_OSPALETTE, Line, Rect, image::{Image, load_image, load_xcursor}}, protocol::{Layer, SurfaceType, WmEvent, WmRequest}};

use crate::{canvas::{Canvas}, window::ManagedWindow};

const TITLE_BAR_H: i32 = 24;
const TITLE_PAD_X: i32 = 8;
pub type ClientId = u32;

const SHADOW_OFF: i32 = 3;
const SHADOW_BLUR: i32 = 8;


static CLOSE_ICON: OnceBox<Image> = OnceBox::new();

pub enum DrawOp {
	FillRect { x: i32, y: i32, w: i32, h: i32, color: u32 },
	DrawText { x: i32, y: i32, text:[u8;128], color: u32, scale: u32 },
	DrawLine { x0: i32, y0: i32, x1: i32, y1: i32, w:u32, color: u32 },
	Plot { x: i32, y: i32, color: u32 },
	Blit { x: i32, y: i32, w: u32, pixels: [u32; 32] }
}


pub struct WindowManager {
	windows: Vec<ManagedWindow>,
	next_window_id: u32,
	focused: Option<u32>,
	focus_history: Vec<u32>,
	drag: Option<DragState>,
	last_move: Option<(i32, i32)>,
	prev_left: bool,
	screen_w: i32,
	screen_h: i32,
	pub under_x: i32,
	pub under_y: i32,
	damage_x: i32,
	damage_y: i32,
	damage_w: i32,
	damage_h: i32,
	cursor_x: i32,
	cursor_y: i32,
	cursor_image: Option<Image>,
	cursor_w: usize,
	cursor_h: usize,
	cursor_hot_x: i32,
	cursor_hot_y: i32,
	pub under_cursor: Vec<u32>,
	next_stack: u32,
	blur_scratch: Vec<u32>,
	shadow_mask: Vec<u32>,
	desk_client: Option<ClientId>,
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
		let _ = CLOSE_ICON.get_or_init(|| {
			alloc::boxed::Box::new(
				load_image("/usr/share/icons/close.png")
					.and_then(Image::decoded)
					.unwrap_or_else(|_| Image::empty()),
			)
		});

		let loaded = load_xcursor("/usr/share/cursors/default", 24).ok();
		let (cursor_w, cursor_h, cursor_hot_x, cursor_hot_y, cursor_image) = match loaded {
			Some(cursor) => (
				cursor.image.w as usize,
				cursor.image.h as usize,
				cursor.xhot,
				cursor.yhot,
				Some(cursor.image)
			),
			None => (CURSOR_W, CURSOR_H, 0,0,None),
		};
		Self {
			windows: Vec::new(),
			next_window_id: 1,
			focused: None,
			focus_history: Vec::new(),
			drag:None,
			last_move: None,
			prev_left: false,
			screen_w,
			screen_h,
			under_x: 0,
			under_y: 0,
			damage_x: 0,
			damage_y: 0,
			damage_w: 0,
			damage_h: 0,
			cursor_x: screen_w / 2,
			cursor_y: screen_h / 2,
			cursor_image,
			cursor_w,
			cursor_h,
			cursor_hot_x,
			cursor_hot_y,
			under_cursor: alloc::vec![0; cursor_w * cursor_h],
			next_stack: 0,
			blur_scratch: Vec::new(),
			shadow_mask: Vec::new(),
			desk_client: None,
		}
	}
	
	pub fn cursor_x(&self) -> i32 { self.cursor_x }
	pub fn cursor_y(&self) -> i32 { self.cursor_y }
	pub fn cursor_origin(&self) -> (i32, i32) {
		(self.cursor_x - self.cursor_hot_x, self.cursor_y - self.cursor_hot_y)
	}

	pub fn handle_request<F>(&mut self, client: ClientId, req: WmRequest, mut reply: F)
	where 
		F: FnMut(ClientId, WmEvent),
	{
		match req {
			WmRequest::CreateWindow { x, y, w, h, title, layer , surface_type} => {
				let title_str = decode_fixed_str(&title);
				let id = self.next_window_id;
				self.next_window_id += 1;

				let win = if surface_type == SurfaceType::Normal {	
					let cw = w as usize;
					let ch = (h - TITLE_BAR_H) as usize;
					ManagedWindow {
						id,
						stack: self.next_stack,
						owner: client,
						x,y,
						w: w.max(50),
						h: h.max(TITLE_BAR_H + 10),
						title: title_str,
						color: 0xFF000000,
						ops: Vec::new(),
						front: Vec::new(),
						dirty: true,
						close_btn: Rect::new(x + w - 20, y + (TITLE_BAR_H - 16) / 2, 16, 16),
						pixels: vec![0xFF000000; cw * ch],
						has_frame: true,
						has_titlebar: true,
						has_alpha: false,
						surface_type: surface_type,
						layer: layer,
						blur_radius: 0,
						focused: false,
						close_btn_hovered: false,
					}
				} else if surface_type == SurfaceType::Desktop {
					ManagedWindow {
						id,
						stack: self.next_stack,
						owner: client,
						x,y,
						w: w,
						h: h,
						title: title_str,
						color: 0xFFa0a0a0,
						ops: Vec::new(),
						front: Vec::new(),
						dirty: true,
						close_btn: Rect::new(0,0,0,0),
						pixels: vec![0xFFa0a0a0; (w * h) as usize],
						has_frame: false,
						has_titlebar: false,
						has_alpha: false,
						surface_type: surface_type,
						layer: layer,
						blur_radius: 0,
						focused: false,
						close_btn_hovered: false,
					}
				} else if surface_type == SurfaceType::Panel {
					ManagedWindow {
						id,
						stack: self.next_stack,
						owner: client,
						x,y,
						w: w,
						h: h,
						title: title_str,
						color: 0x7fa0a0a0,
						ops: Vec::new(),
						front: Vec::new(),
						dirty: true,
						close_btn: Rect::new(0,0,0,0),
						pixels: vec![0x7fa0a0a0; (w * h) as usize],
						has_frame: false,
						has_titlebar: false,
						has_alpha: true,
						surface_type: surface_type,
						layer: layer,
						blur_radius: 8,
						focused: false,
						close_btn_hovered: false,
					}
				} else {
					ManagedWindow {
						id,
						stack: self.next_stack,
						owner: client,
						x,y,
						w: w,
						h: h,
						title: title_str,
						color: 0xFFa0a0a0,
						ops: Vec::new(),
						front: Vec::new(),
						dirty: true,
						close_btn: Rect::new(0,0,0,0),
						pixels: vec![0xFFa0a0a0; (w * h) as usize],
						has_frame: false,
						has_titlebar: false,
						has_alpha: true,
						surface_type: surface_type,
						layer: layer,
						blur_radius: 8,
						focused: false,
						close_btn_hovered: false,
					}
				};
				self.next_stack += 1;
				if layer == Layer::Desktop {
					self.windows.insert(0, win);
				} else {
					self.windows.push(win);
					self.focus(id, client, &mut reply);
				}
				reply(client, WmEvent::WindowCreated { id });
				if surface_type == SurfaceType::Normal && self.desk_client.is_some() {
					let Some(desk) = self.desk_client else { return };
					let n = title.len().min(64);
					let mut title_c = [0u8; 64];
					title_c[..n].copy_from_slice(&title);
					reply(desk, WmEvent::WindowMapped { id, title: title_c })
				}

			}
			WmRequest::DestroyWindow { id } => {
				if self.owner_of(id) == Some(client) {
					let Some(win) = self.window_ref(id) else {return;};
					if let Some(desk) = self.desk_client && win.surface_type == SurfaceType::Normal {
						reply(desk, WmEvent::WindowUnmapped { id })
					}
					self.destroy_window(id, &mut reply);
				}
			}
			WmRequest::FillRect { id, x, y, w, h, color } => {
				if let Some(win) = self.window_mut(id) {
					if win.owner == client {
						win.ops.push(DrawOp::FillRect { x, y, w, h, color });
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
					}
				}
			}
			WmRequest::Plot { id, x, y, color } => {
				if let Some(win) = self.window_mut(id) {
					if win.owner == client {
						win.ops.push(DrawOp::Plot { x, y, color });
					}
				}
			}
			WmRequest::Blit { id, x, y, w, pixels } => {
				if let Some(win) = self.window_mut(id) {
					if win.owner == client {
						win.ops.push(DrawOp::Blit { x, y, w, pixels });
					}
				}
			}
			WmRequest::SubscribeDesktop => {
				self.desk_client = Some(client);
				for win in &self.windows {
					if win.surface_type == SurfaceType::Normal {
						let mut title = [0u8; 64];
						let bytes = win.title.as_bytes();
						let n = bytes.len().min(64);
						title[..n].copy_from_slice(&bytes[..n]);
						reply(client, WmEvent::WindowMapped { id: win.id, title });
					}
				}
				reply(client, WmEvent::WindowActivated { id: self.focused.unwrap_or(0) })
			}
			WmRequest::ActivateWindow { id } => {
				if self.desk_client != Some(client) {
					return;
				}
				let Some(win) = self.window_ref(id) else { return };
				if win.surface_type != SurfaceType::Normal {
					return;
				}
				let owner = win.owner;
				self.raise(id);
				self.focus(id, owner, &mut reply);
			}

		}
	}

	pub fn raise (&mut self, id: u32) {
		let ns = self.next_stack;
		if let Some(win) = self.window_mut(id) {
			win.stack = ns;
			win.dirty = true;
		}
		self.next_stack += 1;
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
				if self.windows[idx].surface_type == SurfaceType::Normal {
					let win_id = self.windows[idx].id;
					let owner = self.windows[idx].owner;
					let win = self.windows.remove(idx);
					self.windows.push(win);
					self.raise(win_id);
					
					self.focus(win_id, owner, &mut reply);
					if self.on_close_btn(win_id, cx, cy) {
						reply(owner, WmEvent::CloseRequested { id: win_id });
					} else if self.in_title_bar(win_id, cx, cy) {
						let win = self.window_ref(win_id).unwrap();
						self.drag = Some(DragState {
							window_id: win_id,
							grab_dx: cx - win.x,
							grab_dy: cy - win.y,
						});
					}
				}
			} else {
				if let Some(old) = self.focused.take() {
					if let Some(owner) = self.owner_of(old) {
						reply(owner, WmEvent::FocusLost { id: old });
					}
					if let Some(desk) = self.desk_client {
						reply(desk, WmEvent::WindowActivated { id: 0 });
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
			let max_y = (self.screen_h - self.bottom_reserved() - TITLE_BAR_H).max(0);
			let new_y = dy.clamp(0, max_y);
			let size = self.window_ref(id).map(|w| (w.w, w.h)).unwrap_or((0,0));
			let moved = if let Some(win) = self.window_mut(id) {
				let old = (win.x, win.y);
				win.x = new_x;
				win.y = new_y;
				win.dirty = true;
				Some(old)
			} else {
				None
			};

			if let Some((old_x, old_y)) = moved {
				let (dx, dy, dw, dh) = shadow_extent(old_x, old_y, size.0, size.1);
				self.mark_damage(dx, dy, dw, dh);
				let (nx, ny, nw, nh) = shadow_extent(new_x, new_y,size.0, size.1);
				self.mark_damage(nx, ny, nw, nh);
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
					reply(owner, WmEvent::MouseButton { id, button: 0, pressed: left, x: local_x, y: local_y });
				}
			}
		}
		self.prev_left = left;
		self.update_close_hover(self.cursor_x, self.cursor_y);
	}

	pub fn any_dirty(&self) -> bool {
		self.windows.iter().any(|w| w.dirty)
	}

	pub fn compose(&mut self, canvas: &mut Canvas) {
		let mut ordered: Vec<&mut ManagedWindow> = self.windows.iter_mut().collect();
		ordered.sort_unstable_by_key(|w| (w.layer, w.stack));
		let mut scratch = core::mem::take(&mut self.blur_scratch);
		let mut shadow_mask = core::mem::take(&mut self.shadow_mask);
		for win in ordered {
			Self::draw_window(canvas, win, None, &mut scratch, &mut shadow_mask);
		}
		self.blur_scratch = scratch;
		self.shadow_mask = shadow_mask;
	}

	fn draw_window(canvas: &mut Canvas, win: &mut ManagedWindow, clip: Option<(i32, i32, i32, i32)>, scratch: &mut Vec<u32>, shadow_masks: &mut Vec<u32>) {
		let (cx, cy, cw, ch_clip) = clip.unwrap_or((0,0, canvas.width as i32, canvas.height as i32));
		if win.surface_type == SurfaceType::Normal {
			let ch = (win.h - TITLE_BAR_H).max(0) as usize;

			//1.Shadows
			let (mx, my, mw, mh) = shadow_extent(win.x, win.y, win.w, win.h);
			let mw_u = mw.max(0) as usize;
			let mh_u = mh.max(0) as usize;
			shadow_masks.clear();
			shadow_masks.resize(mw_u * mh_u, 0);
			let peak = (DEFAULT_OSPALETTE.shadow.as_u32_with_alpha() >> 24) & 0xFF;
			let fill_x0 = SHADOW_BLUR;
			let fill_y0 = SHADOW_BLUR;
			let fill_x1 = SHADOW_BLUR + win.w;
			let fill_y1 = SHADOW_BLUR + win.h;
			for y in fill_y0.max(0)..fill_y1.min(mh) {
				let row = y as usize * mw_u;
				for x in fill_x0.max(0)..fill_x1.min(mw) {
					shadow_masks[row + x as usize] = peak;
				}
			}
			Canvas::bloc_blur_alpha(shadow_masks, mw_u, mh_u, SHADOW_BLUR as usize, scratch);
			canvas.blend_alpha_mask(mx, my, shadow_masks, mw_u, mh_u, cx, cy, cw, ch_clip);
			//2.Titlebar
			Self::draw_title_bar(canvas, win,(cx, cy, cw, ch_clip));
			//3.close btn
			Self::draw_close_button(canvas, win, (cx, cy, cw, ch_clip));
			//4.client
			if win.has_alpha {
				canvas.blit_clipped_alpha(
					win.x, win.y + TITLE_BAR_H, &win.pixels,
					win.w.max(0) as usize, ch, cx, cy, cw, ch_clip
				);
			} else {
				canvas.blit_clipped(
					win.x, win.y + TITLE_BAR_H, &win.pixels,
					win.w.max(0) as usize, ch,
					cx, cy, cw, ch_clip,
				);
			}
			//5.frame
			Self::draw_frame(canvas, win, (cx, cy, cw, ch_clip));


		} else {
			if win.blur_radius > 0 {
				canvas.box_blur_region(
					Rect::new(win.x, win.y, win.w, win.h), 
					win.blur_radius, 
					scratch
				);
			}
			if win.has_alpha {
				canvas.blit_clipped_alpha(
					win.x, win.y, &win.pixels,
					win.w.max(0) as usize, win.h.max(0) as usize,
					cx, cy, cw, ch_clip
				);
			} else {
				canvas.blit_clipped(
					win.x, win.y, &win.pixels,
					win.w.max(0) as usize, win.h.max(0) as usize,
					cx,cy,cw,ch_clip,
				);
			}

		}
		win.dirty = false;
	}

	fn draw_title_bar(canvas: &mut Canvas, win: &mut ManagedWindow, clip: (i32, i32, i32, i32)) {
		let tb_color = if win.focused { DEFAULT_OSPALETTE.title_focused } else { DEFAULT_OSPALETTE.title_inactive };
		if let Some((x,y,w,h)) = clip_rect(win.x, win.y, win.w, TITLE_BAR_H, clip.0, clip.1, clip.2, clip.3) {
			canvas.fill_rect_blend(x, y, w, h, tb_color.as_u32_with_alpha());
		}
		//Window title
		canvas.draw_str(
			&win.title,
			win.x + TITLE_PAD_X,
			win.y + (TITLE_BAR_H - 8) / 2,
			DEFAULT_OSPALETTE.title_text.as_u32_with_alpha(),
			1,
		);
	}

	fn draw_close_button(canvas: &mut Canvas, win: &mut ManagedWindow, clip: (i32, i32, i32, i32)) {
		win.close_btn.set_pos((win.x + win.w) - win.close_btn.w(), win.y + (TITLE_BAR_H - win.close_btn.h()) /2);
		let (cx, cy, cw, ch) = clip;
		if win.close_btn_hovered {
			if let Some((x,y,w,h)) = clip_rect(
				win.close_btn.x(),
				win.close_btn.y(),
				win.close_btn.w(), 
				win.close_btn.h(), 
				clip.0, clip.1, clip.2, clip.3
			){
				canvas.fill_rect(x, y, w, h, DEFAULT_OSPALETTE.close_hover.as_u32_with_alpha());
			}
		}
		if let Some(icon) = CLOSE_ICON.get() {
			let mut row = [0u32; 16];
			for iy in 0..icon.h as usize {
				if icon.read_row(iy, &mut row).is_err() {
					break;
				}
				for ix in 0..icon.w as usize {
					let a = (row[ix] >> 24) & 0xFF;
					if a == 0 {
						continue;
					}
					let src = DEFAULT_OSPALETTE.title_text.with_alpha(a as u8);
					let dx = win.close_btn.x() + ix as i32;
					let dy = win.close_btn.y() + iy as i32;
					if dx < cx || dy < cy || dx >= cx + cw || dy >= cy + ch {
						continue;
					}
					canvas.blend_put(dx, dy, src);
				}
			}
		}
	}

	fn draw_frame(canvas: &mut Canvas, win: &mut ManagedWindow, clip: (i32, i32, i32, i32)) {
		let color = DEFAULT_OSPALETTE.border_inactive;
		//top
		if let Some((x, y, w, h)) = clip_rect(win.x, win.y, win.w, 1, clip.0, clip.1, clip.2, clip.3) {
			canvas.fill_rect(x, y, w, h, color.as_u32_with_alpha());
		}
		//left
		if let Some((x, y, w, h)) = clip_rect(win.x, win.y, 1, win.h, clip.0, clip.1, clip.2, clip.3) {
			canvas.fill_rect(x, y, w, h, color.as_u32_with_alpha());
		}
		//right
		if let Some((x, y, w, h)) = clip_rect(win.x + win.w - 1, win.y, 1, win.h, clip.0, clip.1, clip.2, clip.3) {
			canvas.fill_rect(x, y, w, h, color.as_u32_with_alpha());
		}
		//bottom
		if let Some((x, y, w, h)) = clip_rect(win.x, win.y + win.h - 1, win.w, 1, clip.0, clip.1, clip.2, clip.3) {
			canvas.fill_rect(x, y, w, h, color.as_u32_with_alpha());
		}
	}

	pub fn draw_cursor(&self, canvas: &mut Canvas) {
		let Some(image) = &self.cursor_image  else {
			self.draw_line_cursor(canvas);
			return;
		};
		let (ox, oy) = self.cursor_origin();
		let mut row = alloc::vec![0u32; self.cursor_w];
		for y in 0..self.cursor_h {
			if image.read_row(y, &mut row).is_err() {
				return;
			}
			for x in 0..self.cursor_w {
				let px = row[x];
				if px >> 24 == 0 {
					continue;
				}
				canvas.put(ox +x as i32, oy + y as i32, px & 0x00FF_FFFF);
			}
		}
	}

	pub fn draw_line_cursor(&self, canvas: &mut Canvas) {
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
		let (x,y) = self.cursor_origin();
		
		canvas.read_rect(x, y, self.cursor_w, self.cursor_h, &mut self.under_cursor);
		self.under_x = x;
		self.under_y = y;
		self.draw_cursor(canvas);
	}

	pub fn move_cursor(&mut self, canvas: &mut Canvas) -> (i32,i32,i32,i32) {
		let (nx,ny) = self.cursor_origin();
		let old_x = self.under_x;
		let old_y = self.under_y;
		canvas.write_rect(old_x, old_y, self.cursor_w, self.cursor_h, &self.under_cursor);
		canvas.read_rect(nx,ny, self.cursor_w, self.cursor_h, &mut self.under_cursor);
		self.under_x = nx;
		self.under_y = ny;
		self.draw_cursor(canvas);
		let x = old_x.min(nx);
		let y = old_y.min(ny);
		let r = old_x.max(nx) + self.cursor_w as i32;
		let b = old_y.max(ny) + self.cursor_h as i32;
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

	fn destroy_window<F>(&mut self, id: u32, mut reply: F)
	where
		F: FnMut(ClientId, WmEvent)
	{
		let old = if let Some(win) = self.window_ref(id) {
			if win.surface_type == SurfaceType::Normal {
				Some(shadow_extent(win.x, win.y, win.w, win.h))
			} else {
				Some((win.x, win.y, win.w, win.h))
			}
		} else {
			None
		};
		self.windows.retain(|w| w.id != id);

		if let Some((x,y,w,h)) = old {
			self.mark_damage(x, y, w, h);
		}

		self.focus_history.retain(|&prev| prev != id);
		if self.focused == Some(id) {
			self.focused = None;
			while let Some(prev) = self.focus_history.pop() {
				let Some(win) = self.window_ref(prev) else { continue; };
				if win.surface_type != SurfaceType::Normal {
					continue;
				}
				let owner = win.owner;
				self.focus(prev, owner, &mut reply);
				break;
			}
			if self.focused.is_none() {
				if let Some(desk) = self.desk_client {
					reply(desk, WmEvent::WindowActivated { id:0 })
				}
			}
		}
		if self.drag.as_ref().map(|d| d.window_id) == Some(id) { self.drag = None}
	}

	fn focus<F>(&mut self, id: u32, owner: ClientId, mut reply: F)
	where F: FnMut(ClientId, WmEvent)
	{
		if self.focused == Some(id) { return; }
		if let Some(old) = self.focused {
			if let Some(win) = self.window_mut(old) {
				win.focused = false;
				win.dirty = true;
			}
			if let Some(old_owner) = self.owner_of(old) {
				reply(old_owner, WmEvent::FocusLost { id:old });
			}
			if old != id {
				self.focus_history.retain(|&prev| prev != old && prev != id);
				self.focus_history.push(old);
			}
		}
		self.focused = Some(id);
		if let Some(win) = self.window_mut(id) {
			win.focused = true;
			win.dirty = true;
		}
		reply(owner, WmEvent::FocusGained { id });
		if let Some(desk) = self.desk_client {
			reply(desk, WmEvent::WindowActivated { id })
		}
	}
	
	fn hit_test(&self, x: i32, y: i32) -> Option<usize> {
		let mut best: Option<(usize, Layer, u32)> = None;
	
        for (i, w) in self.windows.iter().enumerate() {
            if x < w.x || x >= w.x + w.w || y < w.y || y >= w.y + w.h {
                continue;
            }
			let key = (w.layer, w.stack);
			let take = match best {
				None => true,
				Some((_, layer, stack)) => key > (layer, stack),
			};
			if take {
				best = Some((i, w.layer, w.stack));
			}
        }
		best.map(|(i,_,_)| i)
	}
	
	fn in_title_bar(&self, id:u32, x:i32, y: i32) -> bool {
		match self.window_ref(id) {
			Some(w) => y >= w.y && y < w.y + TITLE_BAR_H && x >= w.x && x < w.x + w.w,
			None => false,
		}
	}

	fn on_close_btn(&mut self, id:u32, x:i32, y: i32) -> bool {
		let Some(w) = self.window_mut(id) else { return false; };
		w.close_btn.set_pos(
			w.x + w.w - w.close_btn.w(),
			w.y + (TITLE_BAR_H - w.close_btn.h()) / 2,
		);
		let b = &w.close_btn;
		b.w() > 0
			&& b.h() > 0
			&& x >= b.x()
			&& x < b.x() + b.w()
			&& y >= b.y()
			&& y < b.y() + b.h()
	}

	pub fn destroy_client<F>(&mut self, client: ClientId, mut reply: F)
	where 
		F: FnMut(ClientId, WmEvent),
	{
		let ids: Vec<u32> = self
			.windows
			.iter()
			.filter(|w| w.owner == client)
			.map(|w| w.id)
			.collect();
		for id in ids {
			let Some(win) = self.window_ref(id) else {continue};
			if let Some(desk) = self.desk_client && win.surface_type == SurfaceType::Normal {
				reply(desk, WmEvent::WindowUnmapped { id })
			}
			self.destroy_window(id, &mut reply);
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
		canvas.write_rect(old_cx, old_cy, self.cursor_w, self.cursor_h, &self.under_cursor);

		let mut extra = Vec::new();
		let mut blurred = Vec::new();

		let mut ordered_ref: Vec<&ManagedWindow> = self.windows.iter().collect();
		ordered_ref.sort_unstable_by_key(|w| (w.layer, w.stack));

		for win in &ordered_ref {
			if win.dirty {
				if win.surface_type == SurfaceType::Normal {
					extra.push(shadow_extent(win.x, win.y, win.w, win.h));
				} else {
					extra.push((win.x, win.y, win.w, win.h));
				}
			}
			if win.blur_radius > 0 {
				blurred.push((win.x, win.y, win.w, win.h));
			}
		}
		for &(x,y,w,h) in &extra {
			self.mark_damage(x, y, w, h);
		}

		for &(x,y,w,h) in &blurred {
			if rect_overlap(x, y, w, h, self.damage_x, self.damage_y, self.damage_w, self.damage_h) {
				self.mark_damage(x, y, w, h);
			}
		}

		let dx = self.damage_x;
		let dy = self.damage_y;
		let dw = self.damage_w;
		let dh = self.damage_h;
		self.damage_w = 0;
		self.damage_h = 0;

		let mut x = dx;
		let mut y = dy;
		let mut right = dx + dw;
		let mut bottom = dy + dh;

		let ids: Vec<u32> = {
			let mut ordered: Vec<&ManagedWindow> = self.windows.iter().collect();
			ordered.sort_unstable_by_key(|w| (w.layer, w.stack));
			ordered.iter().map(|w| w.id).collect()
		};
		for id in ids {
			let Some(idx) = self.windows.iter().position(|w| w.id == id) else { continue; };
			let (wx, wy, ww, wh) = {
				let win = &self.windows[idx];
				(win.x, win.y, win.w, win.h)
			};
			let (ox, oy, ow, oh) = if self.windows[idx].surface_type == SurfaceType::Normal {
				shadow_extent(wx, wy, ww, wh)
			} else {
				(wx, wy, ww, wh)
			};

			if !rect_overlap(ox, oy, ow, oh, dx, dy, dw, dh) {
				continue;
			}
			if self.covered_by_higher(idx) {
				self.windows[idx].dirty = false;
				continue;
			}
			let mut scratch = core::mem::take(&mut self.blur_scratch);
			let mut shadow_mask = core::mem::take(&mut self.shadow_mask);

			Self::draw_window(canvas, &mut self.windows[idx], Some((dx, dy, dw, dh)), &mut scratch, &mut shadow_mask);
			self.blur_scratch = scratch;
			self.shadow_mask = shadow_mask;
		}

		self.place_cursor(canvas);

		let cw = self.cursor_w as i32;
		let ch = self.cursor_h as i32;
		x = x.min(old_cx).min(self.under_x);
		y = y.min(old_cy).min(self.under_y);
		right = right.max(old_cx + cw).max(self.under_x + cw);
		bottom = bottom.max(old_cy + ch).max(self.under_y + ch);

		(x,y,right-x, bottom-y)
	}

	fn paint_front(win: &mut ManagedWindow) {
		let cw = win.w.max(0) as usize;
		let tb_h = if win.surface_type == SurfaceType::Normal { TITLE_BAR_H} else {0};
		let ch = (win.h - tb_h).max(0) as usize;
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
					draw_line_op(&mut client, 0, -tb_h, &op);
				},
				DrawOp::Blit { x, y, w, pixels } => {
					for i in 0..*w {
						client.put(*x + i as i32, *y, pixels[i as usize]);
					}
				}
				DrawOp::Plot { x, y, color } => {
					client.put(*x, *y, *color);
				},
			}
		}
		win.pixels = client.into_buf();
	}

	pub fn push_window(&mut self, win: ManagedWindow) {
		self.windows.push(win);
	}

	fn bottom_reserved(&self) -> i32 {
		self.windows.iter()
			.filter(|w| w.surface_type == SurfaceType::Panel)
			.filter(|w| w.y < self.screen_h && w.y + w.h >= self.screen_h)
			.map(|w| self.screen_h - w.y)
			.max()
			.unwrap_or(0)
	}

	fn update_close_hover(&mut self, cx: i32, cy: i32) {
		let hit = self.hit_test(cx, cy).map(|i| self.windows[i].id);
		for win in &mut self.windows {
			if !win.has_titlebar {
				continue;
			}
			win.close_btn.set_pos(
				win.x + win.w - win.close_btn.w(),
				win.y + (TITLE_BAR_H - win.close_btn.h()) / 2
			);
			let hovered = hit == Some(win.id)
				&& win.close_btn.w() > 0 
				&& win.close_btn.h() > 0 
				&& cx >= win.close_btn.x()
				&& cx < win.close_btn.x() + win.close_btn.w()
				&& cy >= win.close_btn.y()
				&& cy < win.close_btn.y() + win.close_btn.h();
			if hovered != win.close_btn_hovered {
				win.close_btn_hovered = hovered;
				win.dirty = true;
			}
		}
	}

	fn covered_by_higher(&self, idx: usize) -> bool {
		let win = &self.windows[idx];
		if win.surface_type != SurfaceType::Normal || win.has_alpha {
			return false;
		}
		let x = win.x;
		let y = win.y;
		let w = win.w + SHADOW_OFF + SHADOW_BLUR;
		let h = win.h + SHADOW_OFF + SHADOW_BLUR;
		self.windows.iter().any(|other| {
			other.id != win.id
				&& other.surface_type == SurfaceType::Normal
				&& !other.has_alpha
				&& (other.layer, other.stack) > (win.layer, win.stack)
				&& rect_contains(
					other.x, other.y,
					other.w + SHADOW_OFF + SHADOW_BLUR,
					other.h + SHADOW_OFF + SHADOW_BLUR,
					x, y, w, h
				)
		})
	}

}

fn decode_fixed_str(bytes: &[u8]) -> String {
	let s = core::str::from_utf8(bytes).unwrap_or("");
	String::from(s)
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

fn rect_contains(ox: i32, oy: i32, ow: i32, oh: i32, ix: i32, iy: i32, iw: i32, ih: i32) -> bool {
	ox <= ix && oy <= iy && ox + ow >= ix + iw && oy + oh >= iy + ih
}

fn clip_rect(x: i32, y: i32, w: i32, h: i32, cx: i32, cy: i32, cw: i32, ch: i32) -> Option<(i32, i32, i32, i32)> {
	let x0 = x.max(cx);
	let y0 = y.max(cy);
	let x1 = (x + w).min(cx + cw);
	let y1 = (y + h).min(cy + ch);
	if x0 >= x1 || y0 >= y1 {
		None
	} else {
		Some((x0, y0, x1 - x0, y1 - y0))
	}
}

fn shadow_extent(x: i32, y: i32, w: i32, h: i32) -> (i32, i32, i32, i32) {
	let pad = SHADOW_BLUR;
	(
		x + SHADOW_OFF - pad,
		y + SHADOW_OFF - pad,
		w + pad * 2,
		h + pad * 2,
	)
}