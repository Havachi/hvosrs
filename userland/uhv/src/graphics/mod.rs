mod font8x8;
pub mod image;
pub use font8x8::font_8x8_glyph;
use alloc::string::String;

pub const DEFAULT_OSPALETTE: OsColorPalette = OsColorPalette::default();

#[derive(Clone, Copy)]
pub struct Color {
	a: u8,
	r: u8,
	g: u8,
	b: u8,
}

impl Color {
	pub const fn new(r:u8,g:u8,b:u8) -> Self {
		Self { a:0xFF, r, g, b }
	}
	pub const fn from_u32(value: u32) -> Self {
		Self {
			a: ((value >> 24) & 0xFF) as u8,
			r: ((value >> 16) & 0xFF) as u8,
			g: ((value >> 8) & 0xFF) as u8,
			b: (value & 0xFF) as u8,
		}
	}
	pub const fn black() -> Self	{Self {a:0xFF,	r:0,	g:0,	b:0		}}
	pub const fn white() -> Self	{Self {a:0xFF,	r:0xff,	g:0xff,	b:0xff	}}
	pub const fn red() -> Self		{Self {a:0xFF,	r:0xff,	g:0,	b:0		}}
	pub const fn green() -> Self	{Self {a:0xFF,	r:0,	g:0xff,	b:0		}}
	pub const fn blue() -> Self		{Self {a:0xFF,	r:0,	g:0,	b:0xff	}}
	pub const fn fun() -> Self		{Self {a:0xFF,	r:146,	g:131,	b:156	}}

	pub const fn as_u32(&self) -> u32 {
		(self.r as u32) << 16 | (self.g as u32) << 8 | (self.b as u32)
	}
	pub const fn with_alpha(self, alpha: u8) -> u32 {
		((alpha as u32) << 24) | self.as_u32()
	}

	pub const fn as_u32_with_alpha(&self) -> u32 {
		(self.a as u32) << 24 | self.as_u32()
	}
	pub const fn with_alpha_color(self, alpha: u8) -> Self {
		Self { a: alpha, r: self.r, g: self.g, b: self.b }
	}
	const fn div100_round_u16(x: u16) -> u8 {
		((x + 50) / 100) as u8
	}

	pub const fn darken(&self, amount: u8) -> Self {
		let a = if amount > 100 { 100 } else { amount } as u16;
		let inv = 100 - a;
		Self {
			a: self.a,
			r: Self::div100_round_u16(self.r as u16 * inv),
			g: Self::div100_round_u16(self.g as u16 * inv),
			b: Self::div100_round_u16(self.b as u16 * inv),
		}
	}

	pub const fn lighten(&self, amount: u8) -> Self {
		let a = if amount > 100 { 100 } else { amount } as u16;
		Self {
			a: self.a,
			r: (self.r as u16 + ((255 - self.r as u16) * a) / 100) as u8,
			g: (self.g as u16 + ((255 - self.g as u16) * a) / 100) as u8,
			b: (self.b as u16 + ((255 - self.b as u16) * a) / 100) as u8,
		}
	}

	pub const fn blend(&self, target: Color, amount: u8) -> Self {
		let a = if amount > 100 { 100 } else { amount } as i32;
		Self {
			a: self.a,
			r: (self.r as i32 + ((target.r as i32 - self.r as i32) * a) / 100) as u8,
			g: (self.g as i32 + ((target.g as i32 - self.g as i32) * a) / 100) as u8,
			b: (self.b as i32 + ((target.b as i32 - self.b as i32) * a) / 100) as u8,
		}
	}

	pub const fn desaturate(&self, amount: u8) -> Self {
		let a = if amount > 100 { 100 } else { amount } as i32;
		let gray = (self.r as i32 * 30 + self.g as i32 * 59 + self.b as i32 * 11) / 100;
		Self {
			a: self.a,
			r: (gray + ((self.r as i32 - gray) * (100 - a)) / 100) as u8,
			g: (gray + ((self.g as i32 - gray) * (100 - a)) / 100) as u8,
			b: (gray + ((self.b as i32 - gray) * (100 - a)) / 100) as u8,
		}
	}

	pub const fn invert(&self) -> Self {
		Self {
			a: self.a,
			r: 255 - self.r,
			g: 255 - self.g,
			b: 255 - self.b,
		}
	}

	pub const fn contrast(&self, amount: u8) -> Self {
		let a = amount as i32;
		let r = 128 + ((self.r as i32 - 128) * (100 + a)) / 100;
		let g = 128 + ((self.g as i32 - 128) * (100 + a)) / 100;
		let b = 128 + ((self.b as i32 - 128) * (100 + a)) / 100;
		Self {
			a: self.a,
			r: if r < 0 { 0 } else if r > 255 { 255 } else { r as u8 },
			g: if g < 0 { 0 } else if g > 255 { 255 } else { g as u8 },
			b: if b < 0 { 0 } else if b > 255 { 255 } else { b as u8 },
		}
	}
}

///Used to store color for some aspect of the OS GUI
pub struct OsColorPalette {
	pub title_focused: Color,
	pub title_inactive: Color,
	pub title_text: Color,
	pub border_focused: Color,
	pub border_inactive: Color,
	pub close_hover: Color,
	pub shadow: Color,
	pub panel: Color,
	pub menu: Color,
	pub menu_row: Color,
	pub accent: Color,
}

impl OsColorPalette {
	const fn default() -> Self {
		Self {
			title_focused: Color::from_u32(0xFF2C3034),
			title_inactive: Color::from_u32(0xE61B1E20),
			title_text: Color::from_u32(0xFFEFF0F1),
			border_focused: Color::from_u32(0xFF3DAEE9),
			border_inactive: Color::from_u32(0xFF1B1E20),
			close_hover: Color::from_u32(0xFFDA4453),
			shadow: Color::from_u32(0x66000000),
			panel: Color::from_u32(0xE61B1E20),
			menu: Color::from_u32(0xE61B1E20),
			menu_row: Color::from_u32(0xFF31363B),
			accent: Color::from_u32(0xFF3DAEE9),
		}
	}
}

pub struct Rect {
	x: i32,
	y: i32,
	w: i32,
	h: i32,
}

impl Rect {
	pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
		Self {
			x,y,w,h
		}
	}

	pub fn x(&self) -> i32 { self.x }
	pub fn y(&self) -> i32 { self.y }
	pub fn h(&self) -> i32 { self.h }
	pub fn w(&self) -> i32 { self.w }
	pub fn contains(&self, x: i32, y: i32) -> bool {
		if
			(self.x..=self.x+self.w).contains(&x) &&
			(self.y..=self.y+self.h).contains(&y)
		{
			return true
		}
		false
	}

	pub fn move_rect(&mut self, dx: i32, dy: i32) {
		self.x += dx;
		self.y += dy;
	}

	pub fn resize(&mut self, dw: i32, dh: i32) {
		self.w += dw;
		self.h += dh;
	}

	pub fn set_pos(&mut self, x: i32, y: i32) {
		self.x = x;
		self.y = y;
	}

	pub fn set_size(&mut self, w: i32, h: i32) {
		self.w = w;
		self.h = h;
	}
}

pub struct Text {
	pub content: String,
	pub x: i32,
	pub y: i32,
	pub color: Color,
	pub bg_color: Option<Color>,
	pub scale: u32,
}

impl Text {
	pub fn new(content: String, x: i32, y: i32, color: Color) -> Self {
		Self { content, x, y, color, bg_color: None,  scale: 1}
	}

	pub fn with_scale(mut self, scale: u32) -> Self {
		self.scale = scale.max(1);
		self
	}

	pub fn with_bg_color(mut self, bg_color: Color) -> Self {
		self.bg_color = Some(bg_color);
		self
	}

	pub fn width_px(&self) -> i32 { 
		let scale = self.scale as i32;
		self.content.lines()
			.map(|l| l.chars().count() as i32 * 8 * scale)
			.max()
			.unwrap_or(0)
	}
	pub fn height_px(&self) -> i32 { 
		let lines = self.content.lines().count().max(1) as i32;
		lines * 8 * self.scale as i32
	}
}

pub struct Line {
	pub origin_x: i32,
	pub origin_y: i32,
	pub end_x: i32,
	pub end_y: i32,
	pub color: Color,
	pub width: u32,
}

impl Line {
	pub fn new(origin_x: i32, origin_y:i32, end_x:i32, end_y: i32) -> Self {
		Self { origin_x, origin_y, end_x, end_y, color: Color::black(), width:1 }
	}
	pub fn with_width(mut self, width: u32) -> Self {
		self.width = width;
		self
	}
	pub fn with_color(mut self, color: Color) -> Self {
		self.color = color;
		self
	}
}