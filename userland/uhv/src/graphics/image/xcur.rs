use alloc::vec::Vec;

use crate::{VfsFileOpenflags, graphics::image::{ChunkReader, FdGuard, Image, ImageError}};

const XCURSOR_MAGIC: u32 = 0x72756358;
const XCURSOR_IMAGE_TYPE: u32 = 0xFFFD0002;
const MAX_TOC: u32 = 64;
const MAX_DIM: u32 = 64;

pub struct Xcursor {
	pub image: Image,
	pub xhot: i32,
	pub yhot: i32,
}

struct Toc {
	kind: u32,
	subtype: u32,
	position: u32,
}

pub fn load_xcursor(path: &str, nominal: u32) -> Result<Xcursor, ImageError> {
	let flags = VfsFileOpenflags::O_RDONLY.bits() as u64;
	let mut file = FdGuard::open(path, flags).map_err(ImageError::Io)?;

	let magic = file.read_u32()?;
	let header_len = file.read_u32()?;
	let version = file.read_u32()?;
	let ntoc = file.read_u32()?;
	if magic != XCURSOR_MAGIC || header_len < 16 || (version >> 16) != 1 {
		return Err(ImageError::Unsupported);
	}
	file.seek_to(header_len as u64).map_err(ImageError::Io)?;
	let mut tocs = Vec::with_capacity(ntoc as usize);
	for _ in 0..ntoc {
		tocs.push(Toc {
			kind: file.read_u32()?,
			subtype: file.read_u32()?,
			position: file.read_u32()?,
		});
	}

	let size = pick_size(&tocs, nominal).ok_or(ImageError::Invalid)?;
	let toc = tocs.iter().find(|t| t.kind == XCURSOR_IMAGE_TYPE && t.subtype == size)
		.ok_or(ImageError::Invalid)?;
	file.seek_to(toc.position as u64).map_err(ImageError::Io)?;

	let chunk_header = file.read_u32()?;
	let chunk_type = file.read_u32()?;
	let chunk_subtype = file.read_u32()?;
	let _chunk_version = file.read_u32()?;
	let width = file.read_u32()?;
	let height = file.read_u32()?;
	let xhot = file.read_u32()?;
	let yhot = file.read_u32()?;
	let _delay = file.read_u32()?;
	if chunk_header != 36 || chunk_type != XCURSOR_IMAGE_TYPE || chunk_subtype != size {
		return Err(ImageError::Unsupported);
	}
	if width == 0 || height == 0 || width > MAX_DIM || height > MAX_DIM {
		return Err(ImageError::Unsupported);
	}
	if xhot >= width || yhot >= height {
		return Err(ImageError::Invalid);
	}

	let count = (width as usize).checked_mul(height as usize).ok_or(ImageError::Overflow)?;
	let mut pixels = Vec::with_capacity(count);
	for _ in 0..count {
		pixels.push(file.read_u32()?);
	}
	let image = Image::from_pixels(width as i32, height as i32, pixels)?;
	Ok(Xcursor { image, xhot: xhot as i32, yhot: yhot as i32 })
}

fn pick_size(tocs: &Vec<Toc>, nominal: u32) -> Option<u32> {
	let mut best_fit: Option<u32> = None;
	let mut largest: Option<u32> = None;

	for toc in tocs {
		if toc.kind != XCURSOR_IMAGE_TYPE {
			continue;
		}
		match largest {
			Some(n) if toc.subtype <= n => {}
			_ => largest = Some(toc.subtype),
		}
		if toc.subtype >= nominal {
			match best_fit {
				Some(n) if toc.subtype >= n => {}
				_ => best_fit = Some(toc.subtype),
			}
		}
	}
	best_fit.or(largest)
}