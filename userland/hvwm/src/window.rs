use alloc::{string::String, vec::Vec};
use uhv::{graphics::Rect, protocol::{Layer, SurfaceType}};

use crate::wm::{ClientId, DrawOp};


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
	pub pixels: Vec<u32>,
	pub has_frame: bool,
	pub has_titlebar: bool,
	pub surface_type: SurfaceType,
	pub layer: Layer,
}

impl ManagedWindow {
	pub fn new_root(screen_width: i32, screen_height: i32) -> Self {
		Self {
			id: 0,
			owner: 0,
			x: 0,
			y: 0,
			w: screen_width,
			h: screen_height,
			title: String::new(), 
			color: 0x0a0a0a,
			ops: Vec::new(),
			front: Vec::new(),
			dirty: false,
			close_btn: Rect::new(0, 0, 0, 0),
			pixels: Vec::new(),
			has_frame: false,
			has_titlebar: false,
			surface_type: SurfaceType::Desktop,
			layer: Layer::Desktop,
		}
	}
}
