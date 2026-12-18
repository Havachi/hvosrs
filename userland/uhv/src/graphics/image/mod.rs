use alloc::vec::Vec;
use spin::Mutex;

use crate::{SEEK_SET, VfsFileOpenflags, close, lseek, open, read};

pub mod bmp;
pub mod png;
pub mod xcur;
pub use xcur::{Xcursor, load_xcursor};

use bmp::{BmpDecoder, BmpError};
use png::PngDecoder;

const READ_CHUNK: usize = 4096;
const PNG_MAGIC: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageError {
	Io(i64),
	Invalid,
	Unsupported,
	UnexpectedEof,
	Overflow,
}

impl From<BmpError> for ImageError {
	fn from(err: BmpError) -> Self {
		match err {
			BmpError::Io(n) => ImageError::Io(n),
			BmpError::UnexpectedEof => ImageError::UnexpectedEof,
			BmpError::Overflow => ImageError::Overflow,
			BmpError::UnsupportedHeaderSize
			| BmpError::UnsupportedCompression
			| BmpError::UnsupportedBitCount => ImageError::Unsupported,
			BmpError::InvalidSignature
			| BmpError::InvalidDimensions
			| BmpError::BufferTooSmall => ImageError::Invalid,
		}
	}
}

enum ImageInner {
	Pixels(Vec<u32>),
	Bmp(BmpDecoder<FdGuard>),
	Png(PngDecoder<FdGuard>),
}

impl ImageInner {
	fn read_row(&mut self, width: i32, y: usize, out: &mut [u32]) -> Result<(), ImageError> {
		let w = width as usize;
		match self {
			ImageInner::Pixels(pixels) => {
				let start = y * w;
				let end = start + w;
				if end > pixels.len() {
					return Err(ImageError::Invalid);
				}
				out[..w].copy_from_slice(&pixels[start..end]);
				Ok(())
			}
			ImageInner::Bmp(dec) => dec.read_logical_row(y, out).map_err(ImageError::from),
			ImageInner::Png(dec) => dec.read_row(y, out),
		}
	}
}

pub struct Image {
	pub w: i32,
	pub h: i32,
	inner: Mutex<ImageInner>,
}

impl Image {
	pub fn empty() -> Self {
		Self {
			w: 0,
			h: 0,
			inner: Mutex::new(ImageInner::Pixels(Vec::new())),
		}
	}

	pub fn read_row(&self, y: usize, out: &mut [u32]) -> Result<(), ImageError> {
		if self.w <= 0 || self.h <= 0 || y >= self.h as usize || out.len() < self.w as usize {
			return Err(ImageError::Invalid);
		}
		self.inner.lock().read_row(self.w, y, out)
	}

	pub fn decoded(self) -> Result<Self, ImageError> {
		let w = self.w;
		let h = self.h;
		let mut inner = self.inner.into_inner();
		if matches!(inner, ImageInner::Pixels(_)) || w <= 0 || h <= 0 {
			return Ok(Self {
				w,
				h,
				inner: Mutex::new(inner),
			});
		}
		let iw = w as usize;
		let ih = h as usize;
		let total = iw.checked_mul(ih).ok_or(ImageError::Overflow)?;
		let mut pixels = alloc::vec![0u32; total];
		for y in 0..ih {
			let start = y * iw;
			inner.read_row(w, y, &mut pixels[start..start + iw])?;
		}
		Ok(Self {
			w,
			h,
			inner: Mutex::new(ImageInner::Pixels(pixels)),
		})
	}

	pub fn from_pixels(w: i32, h: i32, pixels: Vec<u32>) -> Result<Self, ImageError> {
		if w <= 0 || h <= 0 {
			return Err(ImageError::Invalid);
		}
		let total = (w as usize).checked_mul(h as usize).ok_or(ImageError::Overflow)?;
		if pixels.len() != total {
			return Err(ImageError::Invalid);
		}
		Ok(Self {
			w,
			h,
			inner: Mutex::new(ImageInner::Pixels(pixels)),
		})
	}
}

pub fn load_image(path: &str) -> Result<Image, ImageError> {
	let flags = VfsFileOpenflags::O_RDONLY.bits() as u64;
	let mut file = FdGuard::open(path, flags).map_err(ImageError::Io)?;
	let mut magic = [0u8; 8];
	let n = read_prefix(&mut file, &mut magic)?;
	file.seek_to(0).map_err(ImageError::Io)?;
	let chunk = alloc::vec![0u8; READ_CHUNK];
	if n >= 2 && magic[0] == b'B' && magic[1] == b'M' {
		let dec = BmpDecoder::new(file, chunk)?;
		let w = dec.info.width;
		let h = dec.info.height;
		return Ok(Image {
			w,
			h,
			inner: Mutex::new(ImageInner::Bmp(dec)),
		});
	}
	if n >= 8 && magic == PNG_MAGIC {
		let dec = PngDecoder::new(file, chunk)?;
		return Ok(Image {
			w: dec.width(),
			h: dec.height(),
			inner: Mutex::new(ImageInner::Png(dec)),
		});
	}
	Err(ImageError::Invalid)
}

fn read_prefix(file: &mut FdGuard, dst: &mut [u8]) -> Result<usize, ImageError> {
	let mut got = 0;
	while got < dst.len() {
		let n = file.read_chunk(&mut dst[got..]).map_err(ImageError::Io)?;
		if n == 0 {
			break;
		}
		got += n;
	}
	Ok(got)
}

pub trait ChunkReader {
	fn read_chunk(&mut self, dst: &mut [u8]) -> Result<usize, i64>;
	fn seek_to(&mut self, offset: u64) -> Result<(), i64>;
}

pub struct FdGuard {
	fd: i64,
}

impl FdGuard {
	pub fn open(path: &str, flags: u64) -> Result<Self, i64> {
		let raw_fd = open(path.as_bytes(), flags);
		if raw_fd < 0 {
			return Err(raw_fd);
		}
		Ok(Self { fd: raw_fd })
	}

	pub fn close(mut self) -> Result<(), i64> {
		let fd = core::mem::replace(&mut self.fd, -1);
		if fd >= 0 {
			close(fd);
		}
		Ok(())
	}

	pub fn read_u32(&mut self) -> Result<u32, ImageError> {
		let mut buf = [0u8; 4];
		let mut got = 0;
		while got < 4 {
			let n = self.read_chunk(&mut buf[got..]).map_err(ImageError::Io)?;
			if n == 0 {
				return Err(ImageError::UnexpectedEof);
			}
			got += n;
		}
		Ok(u32::from_le_bytes(buf))
	}
}

impl Drop for FdGuard {
	fn drop(&mut self) {
		if self.fd >= 0 {
			let _ = close(self.fd);
			self.fd = -1;
		}
	}
}

impl ChunkReader for FdGuard {
	fn read_chunk(&mut self, dst: &mut [u8]) -> Result<usize, i64> {
		if self.fd < 0 {
			return Err(-9);
		}
		if dst.is_empty() {
			return Ok(0);
		}
		let n = read(self.fd, dst);
		if n < 0 {
			return Err(n);
		}
		Ok(n as usize)
	}

	fn seek_to(&mut self, offset: u64) -> Result<(), i64> {
		if self.fd < 0 {
			return Err(-9);
		}
		let pos = lseek(self.fd, offset as i64, SEEK_SET);
		if pos < 0 {
			return Err(pos);
		}
		Ok(())
	}
}
