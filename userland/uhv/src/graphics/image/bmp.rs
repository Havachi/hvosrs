use alloc::vec::Vec;

use crate::graphics::image::ChunkReader;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BmpError {
	Io(i64),
	InvalidSignature,
	UnsupportedHeaderSize,
    UnsupportedCompression,
    UnsupportedBitCount,
    InvalidDimensions,
    UnexpectedEof,
    BufferTooSmall,
    Overflow,
}

#[derive(Debug, Clone, Copy)]
pub struct BmpInfo {
	pub width: i32,
	pub height: i32,
	pub top_down: bool,
	pub bpp: u16,
	pub pixel_offset: u32,
	pub row_stride: usize,
}

pub struct BmpDecoder<R: ChunkReader> {
	reader: R,
	chunk_buf: Vec<u8>,
	chunk_pos: usize,
	chunk_len: usize,
	bytes_consumed: u64,
	pub info: BmpInfo,
	row_bytes: Vec<u8>,
}

impl<R: ChunkReader> BmpDecoder<R> {
	pub fn new(reader: R, chunk_buf: Vec<u8>) -> Result<Self, BmpError> {
		if chunk_buf.is_empty() {
			return Err(BmpError::BufferTooSmall);
		}

		let mut dec = Self {
			reader,
			chunk_buf,
			chunk_pos: 0,
			chunk_len: 0,
			bytes_consumed: 0,
			row_bytes: Vec::new(),
			info: BmpInfo {
				width: 0,
				height: 0,
				top_down: false,
				bpp: 0,
				pixel_offset: 0,
				row_stride: 0,
			},
		};

		let mut hdr = [0u8; 54];
		dec.read_exact(&mut hdr)?;

		if &hdr[0..2] != b"BM" {
			return Err(BmpError::InvalidSignature);
		}

		let pixel_offset = u32::from_le_bytes([hdr[10], hdr[11], hdr[12], hdr[13]]);
		let dib_size = u32::from_le_bytes([hdr[14], hdr[15], hdr[16], hdr[17]]);
		if dib_size < 40 {
			return Err(BmpError::UnsupportedHeaderSize);
		}

		let width = i32::from_le_bytes([hdr[18], hdr[19], hdr[20], hdr[21]]);
        let raw_height = i32::from_le_bytes([hdr[22], hdr[23], hdr[24], hdr[25]]);
        let bpp = u16::from_le_bytes([hdr[28], hdr[29]]);
        let compression = u32::from_le_bytes([hdr[30], hdr[31], hdr[32], hdr[33]]);

		if compression != 0 {
			return Err(BmpError::UnsupportedCompression);
		}
		if bpp != 24 && bpp != 32 {
			return Err(BmpError::UnsupportedBitCount);
		}
		if width <= 0 || raw_height == 0 || raw_height == i32::MIN {
			return Err(BmpError::InvalidDimensions);
		}
		let top_down = raw_height < 0;
		let height = raw_height.abs();

		let bytes_per_pixel = (bpp / 8) as usize;
		let raw_row_bytes = (width as usize)
			.checked_mul(bytes_per_pixel)
			.ok_or(BmpError::Overflow)?;
		let row_stride = raw_row_bytes
			.checked_add(3)
			.ok_or(BmpError::Overflow)? & !3;
		dec.info = BmpInfo {
			width,
			height,
			top_down,
			bpp,
			pixel_offset,
			row_stride,
		};
		dec.row_bytes = alloc::vec![0u8; row_stride];

		let target_offset = pixel_offset as u64;
		if target_offset < dec.bytes_consumed {
			return Err(BmpError::InvalidSignature);
		}
		dec.skip_exact(target_offset - dec.bytes_consumed)?;
		Ok(dec)
	}

	pub fn read_logical_row(&mut self, logical_y: usize, out_row: &mut [u32]) -> Result<(), BmpError> {
		let w = self.info.width as usize;
		let h = self.info.height as usize;
		if logical_y >= h {
			return Err(BmpError::InvalidDimensions);
		}
		if out_row.len() < w {
			return Err(BmpError::BufferTooSmall);
		}

		let file_row = if self.info.top_down {
			logical_y
		} else {
			h - 1 - logical_y
		};

		let expected_offset = (self.info.pixel_offset as u64)
			.checked_add(
				(file_row as u64)
					.checked_mul(self.info.row_stride as u64)
					.ok_or(BmpError::Overflow)?,
			)
			.ok_or(BmpError::Overflow)?;

		if expected_offset != self.bytes_consumed {
			if expected_offset < self.bytes_consumed {
				self.reader.seek_to(expected_offset).map_err(BmpError::Io)?;
				self.chunk_pos = 0;
				self.chunk_len = 0;
				self.bytes_consumed = expected_offset;
			} else {
				self.skip_exact(expected_offset - self.bytes_consumed)?;
			}
		}
		let bpp = self.info.bpp;
		self.read_row_bytes()?;

		match bpp {
			24 => {
				for x in 0..w {
					let i = x * 3;
					let b = self.row_bytes[i] as u32;
					let g = self.row_bytes[i + 1] as u32;
					let r = self.row_bytes[i + 2] as u32;
					out_row[x] = (r << 16) | (g << 8) | b;
				}
			}
			32 => {
				for x in 0..w {
					let i = x * 4;
					let b = self.row_bytes[i] as u32;
					let g = self.row_bytes[i + 1] as u32;
					let r = self.row_bytes[i + 2] as u32;
					let a = self.row_bytes[i + 3] as u32;
					let a = if a == 255 { 0 } else { a };
					out_row[x] = (a << 24) | (r << 16) | (g << 8) | b;
				}
			}
			_ => return Err(BmpError::UnsupportedBitCount),
		}

		Ok(())
	}


	fn read_row_bytes(&mut self) -> Result<(), BmpError> {
		let mut written = 0;
		let len = self.row_bytes.len();
		while written < len {
			if self.chunk_pos == self.chunk_len && !self.refill()? {
				return Err(BmpError::UnexpectedEof);
			}
			let avail = self.chunk_len - self.chunk_pos;
			let take = avail.min(len - written);
			self.row_bytes[written..written + take]
				.copy_from_slice(&self.chunk_buf[self.chunk_pos..self.chunk_pos + take]);
			self.chunk_pos += take;
			written += take;
			self.bytes_consumed += take as u64;
		}
		Ok(())
	}

	fn refill(&mut self) -> Result<bool, BmpError> {
		self.chunk_pos = 0;
		self.chunk_len = 0;
		loop {
			let n = self.reader.read_chunk(&mut self.chunk_buf).map_err(BmpError::Io)?;
			if n == 0 {
				return Ok(false);
			}
			self.chunk_len = n;
			return Ok(true);
		}
	}

	fn read_exact(&mut self, dst: &mut [u8]) -> Result<(), BmpError> {
		let mut written = 0;
		while written < dst.len() {
			if self.chunk_pos == self.chunk_len && !self.refill()? {
				return Err(BmpError::UnexpectedEof);
			}
			let avail = self.chunk_len - self.chunk_pos;
			let take = avail.min(dst.len() - written);
			dst[written..written + take]
				.copy_from_slice(&self.chunk_buf[self.chunk_pos..self.chunk_pos + take]);
			self.chunk_pos += take;
			written += take;
			self.bytes_consumed += take as u64;
		}
		Ok(())
	}

	fn skip_exact(&mut self, mut count: u64) -> Result<(), BmpError> {
		while count > 0 {
			if self.chunk_pos == self.chunk_len && !self.refill()? {
				return Err(BmpError::UnexpectedEof);
			}
			let avail = (self.chunk_len - self.chunk_pos) as u64;
			let take = avail.min(count) as usize;
			self.chunk_pos += take;
			count -= take as u64;
			self.bytes_consumed += take as u64;
		}
		Ok(())
	}
}