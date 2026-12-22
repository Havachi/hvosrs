use alloc::{string::String, vec::Vec};
use uhv::{graphics::Rect, protocol::{Layer, SurfaceType}};

use crate::wm::{ClientId, DrawOp};


pub struct ManagedWindow {
	pub id: u32,
	pub stack: u32,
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
	pub has_alpha: bool,
	pub surface_type: SurfaceType,
	pub layer: Layer,
	pub blur_radius: usize,
	pub focused: bool,
	pub close_btn_hovered: bool,
}

impl ManagedWindow {
	pub fn as_rect(&self) -> Rect {
		Rect::new(self.x, self.y, self.w, self.h)
	}
}