use alloc::boxed::Box;
use alloc::vec::Vec;
use core::alloc::Layout;

use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::{
	decompress, inflate_flags, DecompressorOxide, TINFL_LZ_DICT_SIZE,
};

use crate::graphics::image::{ChunkReader, ImageError};

const PNG_MAGIC: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

#[derive(Clone, Copy)]
enum PngFormat {
	Gray,
	Rgb,
	Indexed,
	GrayAlpha,
	Rgba,
}

enum Trns {
	None,
	Gray(u8),
	Rgb(u8, u8, u8),
	Palette(Vec<u8>),
}

struct Inflate {
	decomp: Box<DecompressorOxide>,
	dict: Vec<u8>,
	dict_ofs: usize,
	dict_avail: usize,
	finished: bool,
}

impl Inflate {
	fn new() -> Self {
		Self {
			decomp: boxed_decomp(),
			dict: alloc::vec![0u8; TINFL_LZ_DICT_SIZE],
			dict_ofs: 0,
			dict_avail: 0,
			finished: false,
		}
	}

	fn reset(&mut self) {
		self.decomp.init();
		self.dict.fill(0);
		self.dict_ofs = 0;
		self.dict_avail = 0;
		self.finished = false;
	}
}

fn boxed_decomp() -> Box<DecompressorOxide> {
	let layout = Layout::new::<DecompressorOxide>();
	unsafe {
		let ptr = alloc::alloc::alloc_zeroed(layout) as *mut DecompressorOxide;
		if ptr.is_null() {
			alloc::alloc::handle_alloc_error(layout);
		}
		Box::from_raw(ptr)
	}
}

pub struct PngDecoder<R: ChunkReader> {
	reader: R,
	chunk_buf: Vec<u8>,
	chunk_pos: usize,
	chunk_len: usize,
	bytes_consumed: u64,
	width: i32,
	height: i32,
	format: PngFormat,
	bpp: usize,
	raw_len: usize,
	palette: Vec<u8>,
	trns: Trns,
	inflate: Inflate,
	in_buf: Vec<u8>,
	in_pos: usize,
	in_len: usize,
	idat_remaining: u32,
	idat_chunk_off: u64,
	need_crc: bool,
	seen_iend: bool,
	next_row: usize,
	scan: Vec<u8>,
	curr: Vec<u8>,
	prev: Vec<u8>,
}

impl<R: ChunkReader> PngDecoder<R> {
	pub fn new(reader: R, chunk_buf: Vec<u8>) -> Result<Self, ImageError> {
		if chunk_buf.is_empty() {
			return Err(ImageError::Invalid);
		}
		let mut dec = Self {
			reader,
			chunk_buf,
			chunk_pos: 0,
			chunk_len: 0,
			bytes_consumed: 0,
			width: 0,
			height: 0,
			format: PngFormat::Rgba,
			bpp: 4,
			raw_len: 0,
			palette: Vec::new(),
			trns: Trns::None,
			inflate: Inflate::new(),
			in_buf: alloc::vec![0u8; 4096],
			in_pos: 0,
			in_len: 0,
			idat_remaining: 0,
			idat_chunk_off: 0,
			need_crc: false,
			seen_iend: false,
			next_row: 0,
			scan: Vec::new(),
			curr: Vec::new(),
			prev: Vec::new(),
		};

		let mut magic = [0u8; 8];
		dec.read_exact(&mut magic)?;
		if magic != PNG_MAGIC {
			return Err(ImageError::Invalid);
		}

		let mut saw_ihdr = false;
		loop {
			let chunk_off = dec.bytes_consumed;
			let (ty, len) = dec.read_chunk_header()?;
			if &ty == b"IHDR" {
				if saw_ihdr || len != 13 {
					return Err(ImageError::Invalid);
				}
				let mut ihdr = [0u8; 13];
				dec.read_exact(&mut ihdr)?;
				dec.skip_exact(4)?;
				dec.parse_ihdr(&ihdr)?;
				saw_ihdr = true;
			} else if &ty == b"PLTE" {
				if !saw_ihdr || len == 0 || len > 768 || len % 3 != 0 {
					return Err(ImageError::Invalid);
				}
				dec.palette = dec.read_vec(len as usize)?;
				dec.skip_exact(4)?;
			} else if &ty == b"tRNS" {
				if !saw_ihdr || len > 256 {
					return Err(ImageError::Invalid);
				}
				let data = dec.read_vec(len as usize)?;
				dec.skip_exact(4)?;
				dec.trns = decode_trns(dec.format, &data)?;
			} else if &ty == b"IDAT" {
				if !saw_ihdr || len == 0 {
					return Err(ImageError::Invalid);
				}
				if matches!(dec.format, PngFormat::Indexed) && dec.palette.is_empty() {
					return Err(ImageError::Invalid);
				}
				dec.idat_chunk_off = chunk_off;
				dec.idat_remaining = len;
				dec.need_crc = true;
				break;
			} else if &ty == b"IEND" {
				return Err(ImageError::UnexpectedEof);
			} else {
				dec.skip_exact(len as u64 + 4)?;
			}
		}

		let raw_len = (dec.width as usize)
			.checked_mul(dec.bpp)
			.ok_or(ImageError::Overflow)?;
		dec.raw_len = raw_len;
		dec.scan = alloc::vec![0u8; raw_len + 1];
		dec.curr = alloc::vec![0u8; raw_len];
		dec.prev = alloc::vec![0u8; raw_len];
		Ok(dec)
	}

	pub fn width(&self) -> i32 {
		self.width
	}

	pub fn height(&self) -> i32 {
		self.height
	}

	pub fn read_row(&mut self, y: usize, out: &mut [u32]) -> Result<(), ImageError> {
		let h = self.height as usize;
		let w = self.width as usize;
		if y >= h || out.len() < w {
			return Err(ImageError::Invalid);
		}
		if y < self.next_row {
			self.reset_stream()?;
		}
		while self.next_row < y {
			self.decode_scanline(None)?;
			self.next_row += 1;
		}
		self.decode_scanline(Some(out))?;
		self.next_row += 1;
		Ok(())
	}

	fn reset_stream(&mut self) -> Result<(), ImageError> {
		self.reader.seek_to(self.idat_chunk_off).map_err(ImageError::Io)?;
		self.chunk_pos = 0;
		self.chunk_len = 0;
		self.bytes_consumed = self.idat_chunk_off;
		self.in_pos = 0;
		self.in_len = 0;
		self.idat_remaining = 0;
		self.need_crc = false;
		self.seen_iend = false;
		self.next_row = 0;
		self.prev.fill(0);
		self.inflate.reset();
		Ok(())
	}

	fn decode_scanline(&mut self, out: Option<&mut [u32]>) -> Result<(), ImageError> {
		let n = self.raw_len;
		self.inflate_exact(n + 1)?;
		let filter = self.scan[0];
		self.curr.copy_from_slice(&self.scan[1..n + 1]);
		unfilter(filter, self.bpp, &mut self.curr, &self.prev)?;
		if let Some(out) = out {
			expand_pixels(self.format, &self.trns, &self.palette, self.width as usize, &self.curr, out)?;
		}
		let n = self.raw_len;
		for i in 0..n {
			self.prev[i] = self.curr[i];
		}
		Ok(())
	}

	fn parse_ihdr(&mut self, ihdr: &[u8; 13]) -> Result<(), ImageError> {
		let width = u32::from_be_bytes([ihdr[0], ihdr[1], ihdr[2], ihdr[3]]);
		let height = u32::from_be_bytes([ihdr[4], ihdr[5], ihdr[6], ihdr[7]]);
		let bit_depth = ihdr[8];
		let color_type = ihdr[9];
		let compression = ihdr[10];
		let filter = ihdr[11];
		let interlace = ihdr[12];
		if compression != 0 || filter != 0 || interlace != 0 || bit_depth != 8 {
			return Err(ImageError::Unsupported);
		}
		if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32 {
			return Err(ImageError::Invalid);
		}
		let (format, bpp) = match color_type {
			0 => (PngFormat::Gray, 1),
			2 => (PngFormat::Rgb, 3),
			3 => (PngFormat::Indexed, 1),
			4 => (PngFormat::GrayAlpha, 2),
			6 => (PngFormat::Rgba, 4),
			_ => return Err(ImageError::Unsupported),
		};
		self.width = width as i32;
		self.height = height as i32;
		self.format = format;
		self.bpp = bpp;
		Ok(())
	}

	fn inflate_exact(&mut self, dst_len: usize) -> Result<(), ImageError> {
		let mut filled = 0;
		while filled < dst_len {
			if self.in_pos >= self.in_len {
				self.refill_idat()?;
			}
			let more_beyond = self.idat_remaining > 0 || !self.seen_iend;
			let in_from = self.in_pos;
			let in_to = self.in_len;
			let (consumed, written, done) = inflate_some(
				&mut self.inflate,
				&self.in_buf[in_from..in_to],
				&mut self.scan[filled..dst_len],
				more_beyond,
			)?;
			self.in_pos += consumed;
			filled += written;
			if consumed == 0 && written == 0 {
				if done || !more_beyond {
					return Err(ImageError::UnexpectedEof);
				}
				return Err(ImageError::Invalid);
			}
		}
		Ok(())
	}

	fn refill_idat(&mut self) -> Result<(), ImageError> {
		if self.in_pos < self.in_len || self.seen_iend {
			return Ok(());
		}
		if self.idat_remaining == 0 {
			if self.need_crc {
				self.skip_exact(4)?;
				self.need_crc = false;
			}
			loop {
				let (ty, len) = self.read_chunk_header()?;
				if &ty == b"IDAT" {
					if len == 0 {
						self.skip_exact(4)?;
						continue;
					}
					self.idat_remaining = len;
					self.need_crc = true;
					break;
				} else if &ty == b"IEND" {
					self.skip_exact(len as u64 + 4)?;
					self.seen_iend = true;
					self.in_pos = 0;
					self.in_len = 0;
					return Ok(());
				} else {
					self.skip_exact(len as u64 + 4)?;
				}
			}
		}
		let want = (self.idat_remaining as usize).min(self.in_buf.len());
		self.read_into_input(want)?;
		self.idat_remaining -= want as u32;
		Ok(())
	}

	fn read_into_input(&mut self, n: usize) -> Result<(), ImageError> {
		let mut written = 0;
		while written < n {
			if self.chunk_pos == self.chunk_len && !self.refill()? {
				return Err(ImageError::UnexpectedEof);
			}
			let avail = self.chunk_len - self.chunk_pos;
			let take = avail.min(n - written);
			let from = self.chunk_pos;
			self.in_buf[written..written + take]
				.copy_from_slice(&self.chunk_buf[from..from + take]);
			self.chunk_pos += take;
			written += take;
			self.bytes_consumed += take as u64;
		}
		self.in_pos = 0;
		self.in_len = n;
		Ok(())
	}

	fn read_chunk_header(&mut self) -> Result<([u8; 4], u32), ImageError> {
		let mut hdr = [0u8; 8];
		self.read_exact(&mut hdr)?;
		let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
		Ok(([hdr[4], hdr[5], hdr[6], hdr[7]], len))
	}

	fn read_vec(&mut self, len: usize) -> Result<Vec<u8>, ImageError> {
		let mut buf = alloc::vec![0u8; len];
		self.read_exact(&mut buf)?;
		Ok(buf)
	}

	fn refill(&mut self) -> Result<bool, ImageError> {
		self.chunk_pos = 0;
		self.chunk_len = 0;
		let n = self.reader.read_chunk(&mut self.chunk_buf).map_err(ImageError::Io)?;
		if n == 0 {
			return Ok(false);
		}
		self.chunk_len = n;
		Ok(true)
	}

	fn read_exact(&mut self, dst: &mut [u8]) -> Result<(), ImageError> {
		let mut written = 0;
		while written < dst.len() {
			if self.chunk_pos == self.chunk_len && !self.refill()? {
				return Err(ImageError::UnexpectedEof);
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

	fn skip_exact(&mut self, mut count: u64) -> Result<(), ImageError> {
		while count > 0 {
			if self.chunk_pos == self.chunk_len && !self.refill()? {
				return Err(ImageError::UnexpectedEof);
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

fn decode_trns(format: PngFormat, data: &[u8]) -> Result<Trns, ImageError> {
	match format {
		PngFormat::Gray => {
			if data.len() < 2 {
				return Err(ImageError::Invalid);
			}
			Ok(Trns::Gray(data[1]))
		}
		PngFormat::Rgb => {
			if data.len() < 6 {
				return Err(ImageError::Invalid);
			}
			Ok(Trns::Rgb(data[1], data[3], data[5]))
		}
		PngFormat::Indexed => Ok(Trns::Palette(data.to_vec())),
		PngFormat::GrayAlpha | PngFormat::Rgba => Ok(Trns::None),
	}
}

fn expand_pixels(
	format: PngFormat,
	trns: &Trns,
	palette: &[u8],
	w: usize,
	src: &[u8],
	out: &mut [u32],
) -> Result<(), ImageError> {
	match format {
		PngFormat::Gray => {
			for x in 0..w {
				let v = src[x];
				let a = match trns {
					Trns::Gray(t) if *t == v => 0,
					_ => 255,
				};
				out[x] = pack(v, v, v, a);
			}
		}
		PngFormat::Rgb => {
			for x in 0..w {
				let i = x * 3;
				let r = src[i];
				let g = src[i + 1];
				let b = src[i + 2];
				let a = match trns {
					Trns::Rgb(tr, tg, tb) if r == *tr && g == *tg && b == *tb => 0,
					_ => 255,
				};
				out[x] = pack(r, g, b, a);
			}
		}
		PngFormat::Rgba => {
			for x in 0..w {
				let i = x * 4;
				out[x] = pack(src[i], src[i + 1], src[i + 2], src[i + 3]);
			}
		}
		PngFormat::GrayAlpha => {
			for x in 0..w {
				let i = x * 2;
				out[x] = pack(src[i], src[i], src[i], src[i + 1]);
			}
		}
		PngFormat::Indexed => {
			for x in 0..w {
				let idx = src[x] as usize;
				let o = idx * 3;
				if o + 2 >= palette.len() {
					return Err(ImageError::Invalid);
				}
				let a = match trns {
					Trns::Palette(alphas) => alphas.get(idx).copied().unwrap_or(255),
					_ => 255,
				};
				out[x] = pack(palette[o], palette[o + 1], palette[o + 2], a);
			}
		}
	}
	Ok(())
}

fn pack(r: u8, g: u8, b: u8, a: u8) -> u32 {
	let a = if a == 255 { 0 } else { a as u32 };
	(a << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

fn unfilter(filter: u8, bpp: usize, cur: &mut [u8], prev: &[u8]) -> Result<(), ImageError> {
	match filter {
		0 => Ok(()),
		1 => {
			for x in 0..cur.len() {
				let left = if x >= bpp { cur[x - bpp] } else { 0 };
				cur[x] = cur[x].wrapping_add(left);
			}
			Ok(())
		}
		2 => {
			for x in 0..cur.len() {
				cur[x] = cur[x].wrapping_add(prev[x]);
			}
			Ok(())
		}
		3 => {
			for x in 0..cur.len() {
				let left = if x >= bpp { cur[x - bpp] } else { 0 };
				let up = prev[x];
				cur[x] = cur[x].wrapping_add(((left as u16 + up as u16) / 2) as u8);
			}
			Ok(())
		}
		4 => {
			for x in 0..cur.len() {
				let (left, up_left) = if x >= bpp {
					(cur[x - bpp], prev[x - bpp])
				} else {
					(0, 0)
				};
				cur[x] = cur[x].wrapping_add(paeth(left, prev[x], up_left));
			}
			Ok(())
		}
		_ => Err(ImageError::Invalid),
	}
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
	let a = a as i16;
	let b = b as i16;
	let c = c as i16;
	let p = a + b - c;
	let pa = (p - a).abs();
	let pb = (p - b).abs();
	let pc = (p - c).abs();
	if pa <= pb && pa <= pc {
		a as u8
	} else if pb <= pc {
		b as u8
	} else {
		c as u8
	}
}

fn inflate_some(
	inf: &mut Inflate,
	input: &[u8],
	output: &mut [u8],
	more_input: bool,
) -> Result<(usize, usize, bool), ImageError> {
	if inf.dict_avail != 0 {
		let written = push_dict(inf, output);
		let done = inf.finished && inf.dict_avail == 0;
		return Ok((0, written, done));
	}
	if output.is_empty() {
		return Ok((0, 0, inf.finished));
	}

	let mut flags = inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER
		| inflate_flags::TINFL_FLAG_COMPUTE_ADLER32;
	if more_input {
		flags |= inflate_flags::TINFL_FLAG_HAS_MORE_INPUT;
	}
	let (status, consumed, produced) = decompress(
		&mut inf.decomp,
		input,
		&mut inf.dict,
		inf.dict_ofs,
		flags,
	);
	if (status as i32) < 0 {
		return Err(ImageError::Invalid);
	}
	inf.dict_avail = produced;
	if status == TINFLStatus::Done {
		inf.finished = true;
	}
	let written = push_dict(inf, output);
	let done = inf.finished && inf.dict_avail == 0;
	Ok((consumed, written, done))
}

fn push_dict(inf: &mut Inflate, output: &mut [u8]) -> usize {
	let n = inf.dict_avail.min(output.len());
	let mut left = n;
	let mut out_i = 0;
	while left > 0 {
		let at = inf.dict_ofs;
		let chunk = left.min(inf.dict.len() - at);
		output[out_i..out_i + chunk].copy_from_slice(&inf.dict[at..at + chunk]);
		let next = at + chunk;
		inf.dict_ofs = if next == inf.dict.len() { 0 } else { next };
		left -= chunk;
		out_i += chunk;
	}
	inf.dict_avail -= n;
	n
}
