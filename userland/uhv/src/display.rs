

/* FB_TYPES */
///Packed Pixels
pub const FB_TYPE_PACKED_PIXELS: u32 =		0;
///Non interleaved planes 
pub const FB_TYPE_PLANES: u32 =				1;
///Interleaved planes   
pub const FB_TYPE_INTERLEAVED_PLANES: u32 =	2;
///Text/attributes  
pub const FB_TYPE_TEXT: u32 =				3;
///EGA/VGA planes   
pub const FB_TYPE_VGA_PLANES: u32 =			4;
///Type identified by a V4L2 FOURCC 
pub const FB_TYPE_FOURCC: u32 =				5;

/* FB_VISUALS */

///Monochr. 1=Black 0=White
pub const FB_VISUAL_MONO01: u32 =		0;
///Monochr. 1=White 0=Black
pub const FB_VISUAL_MONO10: u32 =		1;
///True color
pub const FB_VISUAL_TRUECOLOR: u32 =	2;
///Pseudo color (like atari)
pub const FB_VISUAL_PSEUDOCOLOR: u32 =	3;
///Direct color 
pub const FB_VISUAL_DIRECTCOLOR: u32 =	4;
///Pseudo color readonly 
pub const FB_VISUAL_STATIC_PSEUDOCOLOR: u32 =	5;
///Visual identified by a V4L2 FOURCC
pub const FB_VISUAL_FOURCC: u32 =		6;

/* FB_ACCEL */
///no hardware accelerator
pub const FB_ACCEL_NONE: u32 = 0;

/* FB_CAP */
pub const FB_CAP_FOURCC: u32 = 1;

/* FB_ACCTIVATE */
///Set values immediately (or vbl)
pub const FB_ACTIVATE_NOW: u32 = 0;
///activate on next open
pub const FB_ACTIVATE_NXTOPEN: u32 = 1;
///don't set, round up impossible
pub const FB_ACTIVATE_TEST: u32 =		2;
pub const FB_ACTIVATE_MASK: u32 =		15;
/* values */
///activate values on next vbl
pub const FB_ACTIVATE_VBL: u32 =		16;
///change colormap on vbl
pub const FB_CHANGE_CMAP_VBL: u32 =		32;
///change all VCs on this fb
pub const FB_ACTIVATE_ALL: u32 =		64;
///force apply even when no change
pub const FB_ACTIVATE_FORCE: u32 =		128;
///invalidate videomode
pub const FB_ACTIVATE_INV_MODE: u32 =	256;

/* FB_SYNC */
///horizontal sync high active
pub const FB_SYNC_HOR_HIGH_ACT: u32 =		1;
///vertical sync high active 
pub const FB_SYNC_VERT_HIGH_ACT: u32 =		2;
///external sync
pub const FB_SYNC_EXT: u32 =				4;
///composite sync high active
pub const FB_SYNC_COMP_HIGH_ACT: u32 =		8;
///broadcast video timings
pub const FB_SYNC_BROADCAST: u32 =			16;
///sync on green
pub const FB_SYNC_ON_GREEN: u32 =			32;

/* FB_VMODE */
///non interlaced
pub const FB_VMODE_NONINTERLACED: u32 =		0;
///interlaced
pub const FB_VMODE_INTERLACED: u32 =		1;
///double scan
pub const FB_VMODE_DOUBLE: u32 =			2;
///interlaced: top line first
pub const FB_VMODE_ODD_FLD_XPAN: u32 =		4;
pub const FB_VMODE_MASK: u32 =				255;
///ywrap instead of panning
pub const FB_VMODE_YWRAP: u32 =				256;
///smooth xpan possible (internally used)
pub const FB_VMODE_SMOOTH_XPAN: u32 =		512;
///don't update x/yoffset
pub const FB_VMODE_CONUPDATE: u32 =			512;

#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]

struct FbBitfield {
	///beginning of bitfield
	offset: u32,
	///length of bitfield
	length: u32,
	/// != 0 : Most significant bit is right
	msb_right: u32
}



#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]
pub struct FbVarScreenInfo {
	///visible resolution X
	pub xres: u32,
	///visible resolution Y
	pub yres: u32,

	///Virual resolution X
	xres_visual:u32,
	///Virual resolution Y
	yres_visual: u32,

	///offset from virtual to visible X
	xoffset: u32,
	///offset from virtual to visible Y
	yoffset: u32,

	///you know what it is
	pub bits_per_pixel: u32,
	/// 0=color, 1=grayscale, >1 = FOURCC
	grayscale: u32,
	//bitfield in fb mem if true color, else only length is significant
	red: FbBitfield,
	green: FbBitfield,
	blue: FbBitfield,
	///transparency
	transp: FbBitfield,
	///!= 0 Non standard pixel format
	nonstd: u32,
	///See FB_ACTIVATE consts
	activate: u32,
	///height of picture in mm
	height: u32,
	///width of picture in mm
	width: u32,
	///(OBSOLETE)
	accel_flags: u32,
	/* Timing: All values in pixclocks, except pixclock (of course) */
	///pixel clock in ps (pico second)
	pixclock: u32,
	///time from sync to picture
	left_margin: u32,
	///time from picture to sync
	right_margin: u32,
	///time from sync to picture
	upper_margin: u32,
	lower_margin: u32,
	///length of horizontal sync
	hsync_len: u32,
	///length of vertical sync
	vsync_len: u32,
	///See FB_SYNC_ consts
	sync: u32,
	///See FB_VMODE_ consts
	vmode: u32,
	///angle we rotate counter clockwise
	rotate: u32,
	///colorspace for FOURCC-based modes
	colorspace: u32,
	///Reserved
	reserved: [u32;4],
}

#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]
pub struct FbFixScreenInfo {
	///identifier
	pub id: [u8; 16],
	///Start of framebuffer mem
	/// (physical address)
	pub smem_start: u64,
	///Length of framebuffer mem
	pub smem_len: u32,
	///See FB_TYPE_ consts
	pub fb_type: u32,
	///Interleave for interleaved Planes
	pub fb_type_aux: u32,
	///See FbVisual
	pub visual: u32,
	///zero if no hardware panning
	pub xpanstep: u16,
	///zero if no hardware panning
	pub ypanstep: u16,
	///zero if no hardware ywrap
	pub ywrapstep: u16,
	///zero if no hardware ywrap
	pub line_length: u32,
	///Start of Memory Mapped I/O
	/// (physical address)
	pub mmio_start: u64,
	///Length of Memory Mapped I/O 
	pub mmio_len: u32, 
	///Indicate to driver which specific chip/card we have
	pub accel: u32,
	///See FB_CAP_ consts
	pub capabilities: u16,
	///Reserved for future compatibility
	reserved: [u16; 2]
}

impl FbFixScreenInfo {
	pub unsafe fn from_raw(raw: &[u8]) -> Self {
		let ptr = raw.as_ptr() as *const Self;
		unsafe { ptr.read_unaligned() }
	}
}

impl FbVarScreenInfo {
	pub unsafe fn from_raw(raw: &[u8]) -> Self {
		let ptr = raw.as_ptr() as *const Self;
		unsafe { ptr.read_unaligned() }
	}
}