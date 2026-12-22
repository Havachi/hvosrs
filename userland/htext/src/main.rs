#![no_std]
#![no_main]
extern crate alloc;
use alloc::{format, string::String, vec::Vec, vec};
use uhv::{graphics::Color, protocol::WmEvent, *};

const COLS: i32 = 80;
const ROWS: i32 = 37;
const PADX: i32 = 8;
const PADY: i32 = 9;
const FONTX: i32 = 8;
const FONTY: i32 = 9;
const WIN_W: i32 = FONTX*COLS + PADX*2;
const WIN_H: i32 = FONTY * (ROWS + 2) + PADY * 2 + 8;

const KEY_UP: u8 = b'A' | 0x80;
const KEY_DOWN: u8 = b'B' | 0x80;
const KEY_RIGHT: u8 = b'C' | 0x80;
const KEY_LEFT: u8 = b'D' | 0x80;

const SELECT_COLOR: u32 = 0x333333;

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EditorMode {
	Normal,
	Insert,
	Visual,
	Command
}

struct Row {
	index: i32,
	origin: usize,
	len: usize,
	gap: Option<usize>,
}

pub struct TextEditor {
	pub win_id: WindowId,
	pub fd: i64,
	pub wm: WmConnection,
	pub buffer: Vec<u8>,
	pub cursor_b: u64,
	pub goal_col: i32,
	pub top_row: i32,
	pub anchor: u64,
	pub pending_d: bool,
	pub state: EditorMode,
	pub cmd_buf: Vec<u8>,
	pub cmd_buf_cursor: u64,
	pub show_error: bool,
	pub error: String,
	pub exit_requested: bool,
	pub dirty: bool,
}

impl TextEditor {
	pub fn new(path: &str) -> Result<Self, i64> {
		let mut file_fd = open(path.as_bytes(), VfsFileOpenflags::O_RDWR.bits() as u64);
		if file_fd < 0 {
			if file_fd == -2 {
				file_fd = open(path.as_bytes(), (VfsFileOpenflags::O_RDWR | VfsFileOpenflags::O_CREAT).bits() as u64);
				if file_fd < 0 {
					eprint!("Failed to create file {}: {}\n", path, errno_to_str(file_fd));
					return Err(file_fd);
				}
			} else {
				eprint!("error while opening file {}:{}\n", path, errno_to_str(file_fd));
				return Err(file_fd);
			}
		};
		let mut wm = WmConnection::connect()?;
		let window_title = format!("htext - {path}\0");
		let win_id = wm.create_window(50, 50, WIN_W, WIN_H, window_title.as_bytes())?;
		let mut file_stat = Stat {
			..Default::default()
		};
		let statbuf = &mut file_stat as *mut Stat as *mut u8;
		let stat_ret = fstat(file_fd, unsafe { core::slice::from_raw_parts_mut(statbuf, size_of::<Stat>()) });
		if stat_ret < 0 {
			return Err(stat_ret);
		}

		let fsz = file_stat.st_size;
		if fsz < 0 {
			return Err(fsz);
		}

		let buf = copy_file_content(file_fd, fsz as usize)?;
		Ok(Self {
			win_id,
			fd: file_fd,
			wm,
			cursor_b: 0,
			goal_col: 0,
			top_row: 0,
			anchor: 0,
			pending_d: false,
			buffer: buf,
			state: EditorMode::Normal,
			cmd_buf: Vec::new(),
			cmd_buf_cursor: 0,
			show_error: false,
			error: String::new(),
			exit_requested: false,
			dirty: true,
		})
	}

	pub fn handle_key(&mut self, ch: u32, pressed: bool) -> Result<(), i64> {
		if !pressed { return Ok(()); }
		let Ok(byte) = u8::try_from(ch) else { return Ok(()); };

		if self.state == EditorMode::Command && (is_arrow(byte) || is_hjkl(byte)) {
			return Ok(());
		}

		if self.state == EditorMode::Normal && self.pending_d {
			self.pending_d = false;
			if byte == b'd' {
				self.delete_line();
				self.dirty = true;
				return Ok(());
			}
		}

		let move_text = is_arrow(byte) || (is_hjkl(byte) && self.state != EditorMode::Insert);
		if move_text && self.state != EditorMode::Command {
			self.move_cursor(byte);
			self.dirty = true;
			return Ok(());
		}

		match byte {
			b'\n' => {
				match self.state {
					EditorMode::Insert => {
						self.buffer.insert(self.cursor_b as usize, b'\n');
						self.cursor_b += 1;
						self.note_col();
					}
					EditorMode::Command => {
						match self.exec_cmd() {
							Ok(_) => {},
							Err(_) => {
								self.show_error = true;
								self.cmd_buf.clear();
							}
						}
						self.cmd_buf.clear();
						self.state = EditorMode::Normal;
					}
					_ => {}
				}
			}
			0x08 | 0x7f => {
				match self.state {
					EditorMode::Insert => {
						if self.cursor_b > 0 {
							self.buffer.remove((self.cursor_b - 1) as usize);
							self.cursor_b = self.cursor_b.saturating_sub(1);
							self.note_col();
						}
					}
					EditorMode::Command => {
						if self.cmd_buf_cursor > 0 {
							self.cmd_buf.remove((self.cmd_buf_cursor - 1) as usize);
							self.cmd_buf_cursor = self.cmd_buf_cursor.saturating_sub(1);
						}
					}
					_ => {}
				}
			}
			b'\t' => {
				if self.state == EditorMode::Insert {
					let rem = 4 - ((self.cursor_b % 4) as usize);
					for _ in 0..rem {
						self.buffer.insert(self.cursor_b as usize, b' ');
						self.cursor_b += 1;
					}
					self.note_col();
				}
			}
			0x20..=0x7e => {
				match self.state {
					EditorMode::Normal => self.normal_key(byte),
					EditorMode::Insert => {
						self.buffer.insert(self.cursor_b as usize, byte);
						self.cursor_b += 1;
						self.note_col();
					}
					EditorMode::Command => {
						self.cmd_buf.insert(self.cmd_buf_cursor as usize, byte);
						self.cmd_buf_cursor += 1;
					}
					EditorMode::Visual => {
						if byte == b'd' || byte == b'x' {
							self.delete_selection();
						}
					}
				}
			}
			0x1B => {
				self.pending_d = false;
				self.state = EditorMode::Normal;
			}
			_ => {}
		}
		self.dirty = true;
		Ok(())
	}

	fn normal_key(&mut self, byte: u8) {
		self.show_error = false;
		match byte {
			b'i' => {
				self.state = EditorMode::Insert;
			}
			b':' => {
				self.cmd_buf.clear();
				self.state = EditorMode::Command;
				self.cmd_buf.push(byte);
				self.cmd_buf_cursor = 1;
			}
			b'v' => {
				self.anchor = self.cursor_b;
				self.state = EditorMode::Visual;
			}
			b'x' => self.delete_byte(),
			b'd' => self.pending_d = true,
			b'o' => self.open_below(),
			b'O' => self.open_above(),
			_ => {}
		}
	}

	fn move_cursor(&mut self, key: u8) {
		let rows = buffer_rows(&self.buffer);
		let (col, row) = cell_of(&rows, self.cursor_b as usize);
		match key {
			KEY_LEFT | b'h' => {
				if self.cursor_b > 0 {
					self.cursor_b -= 1;
				}
				self.note_col();
			}
			KEY_RIGHT | b'l' => {
				if (self.cursor_b as usize) < self.buffer.len() {
					self.cursor_b += 1;
				}
				self.note_col();
			}
			KEY_UP | b'k' => {
				if row > 0 {
					if let Some(index) = index_at(&rows, row - 1, self.goal_col) {
						self.cursor_b = index as u64;
					}
				}
				self.ensure_visible();
			}
			KEY_DOWN | b'j' => {
				if let Some(index) = index_at(&rows, row + 1, self.goal_col) {
					self.cursor_b = index as u64;
				}
				self.ensure_visible();
			}
			_ => {
				let _ = col;
			}
		}
	}

	fn note_col(&mut self) {
		let rows = buffer_rows(&self.buffer);
		self.goal_col = cell_of(&rows, self.cursor_b as usize).0;
		self.clamp_view(&rows);
	}

	fn ensure_visible(&mut self) {
		let rows = buffer_rows(&self.buffer);
		self.clamp_view(&rows);
	}

	fn clamp_view(&mut self, rows: &[Row]) {
		let (_, row) = cell_of(rows, self.cursor_b as usize);
		if row < self.top_row {
			self.top_row = row;
		} else if row >= self.top_row + ROWS {
			self.top_row = row - ROWS + 1;
		}
	}

	fn delete_byte(&mut self) {
		let index = self.cursor_b as usize;
		if index < self.buffer.len() {
			self.buffer.remove(index);
			if self.cursor_b as usize > self.buffer.len() {
				self.cursor_b = self.buffer.len() as u64;
			}
			self.note_col();
		}
	}

	fn delete_line(&mut self) {
		let index = (self.cursor_b as usize).min(self.buffer.len());
		let (mut start, end) = logical_line_bounds(&self.buffer, index);
		if start == end && start > 0 {
			start -= 1;
		}
		if start < end {
			self.buffer.drain(start..end);
		}
		self.cursor_b = start.min(self.buffer.len()) as u64;
		self.goal_col = 0;
		self.ensure_visible();
	}

	fn delete_selection(&mut self) {
		let lo = (self.anchor.min(self.cursor_b) as usize).min(self.buffer.len());
		let hi_index = self.anchor.max(self.cursor_b);
		let end = if hi_index < self.buffer.len() as u64 {
			(hi_index as usize) + 1
		} else {
			hi_index as usize
		};
		let end = end.min(self.buffer.len());
		if lo < end {
			self.buffer.drain(lo..end);
		}
		self.cursor_b = lo.min(self.buffer.len()) as u64;
		self.state = EditorMode::Normal;
		self.goal_col = 0;
		self.ensure_visible();
	}

	fn open_below(&mut self) {
		let index = (self.cursor_b as usize).min(self.buffer.len());
		let (_, end) = logical_line_bounds(&self.buffer, index);
		let at_end = end == self.buffer.len();
		self.buffer.insert(end, b'\n');
		self.cursor_b = if at_end { (end + 1) as u64 } else { end as u64 };
		self.state = EditorMode::Insert;
		self.goal_col = 0;
		self.ensure_visible();
	}

	fn open_above(&mut self) {
		let index = (self.cursor_b as usize).min(self.buffer.len());
		let (start, _) = logical_line_bounds(&self.buffer, index);
		self.buffer.insert(start, b'\n');
		self.cursor_b = start as u64;
		self.state = EditorMode::Insert;
		self.goal_col = 0;
		self.ensure_visible();
	}

	pub fn redraw(&mut self) -> Result<(), i64> {
		self.wm.fill_rect(self.win_id, 0, 0, WIN_W, WIN_H - 24, 0x696969)?;
		let rows = buffer_rows(&self.buffer);
		let (cur_col, cur_row) = cell_of(&rows, self.cursor_b as usize);
		let sel = selection(self);

		for row in &rows {
			if row.index < self.top_row {
				continue;
			}
			let screen = row.index - self.top_row;
			if screen >= ROWS {
				break;
			}
			let py = FONTY * screen + PADY;
			if row.len > 0 {
				let slice = &self.buffer[row.origin..row.origin + row.len];
				self.wm.draw_text(self.win_id, PADX, py, slice, Color::black().as_u32(), 1)?;
			}
			if let Some((lo, hi)) = sel {
				self.paint_selection(row, py, lo, hi)?;
			}
		}

		if cur_row >= self.top_row && cur_row < self.top_row + ROWS {
			let x = PADX + cur_col * FONTX;
			let y = FONTY * (cur_row - self.top_row) + PADY;
			self.wm.fill_rect(self.win_id, x, y, FONTX, FONTY, 0)?;
			let index = self.cursor_b as usize;
			if index < self.buffer.len() {
				let byte = self.buffer[index];
				if (0x20..0x7f).contains(&byte) {
					self.wm.draw_text(self.win_id, x, y, &[byte], 0xFFFFFF, 1)?;
				}
			}
		}

		let status_y = PADY + ROWS * FONTY;
		if self.show_error {
			self.wm.draw_text_withbg(self.win_id, PADX, status_y, self.error.as_bytes(), Color::white().as_u32(), Color::red().as_u32(), 1)?;
		} else if self.state == EditorMode::Command {
			self.wm.draw_text(self.win_id, PADX, status_y, &self.cmd_buf, Color::black().as_u32(), 1)?;
		} else {
			let mode = match self.state {
				EditorMode::Normal => "NORMAL",
				EditorMode::Insert => "INSERT",
				EditorMode::Visual => "VISUAL",
				EditorMode::Command => "COMMAND",
			};
			let text = format!("-- {mode} --  {}:{}", cur_row + 1, cur_col + 1);
			self.wm.draw_text(self.win_id, PADX, status_y, text.as_bytes(), Color::black().as_u32(), 1)?;
		}
		Ok(())
	}

	fn paint_selection(&mut self, row: &Row, py: i32, lo: usize, hi: usize) -> Result<(), i64> {
		let start = row.origin.max(lo);
		let end = (row.origin + row.len).min(hi);
		if start < end {
			for (k, byte) in self.buffer[start..end].iter().copied().enumerate() {
				let col = (start - row.origin) + k;
				let px = PADX + col as i32 * FONTX;
				self.wm.fill_rect(self.win_id, px, py, FONTX, FONTY, SELECT_COLOR)?;
				if (0x20..0x7f).contains(&byte) {
					self.wm.draw_text(self.win_id, px, py, &[byte], 0xFFFFFF, 1)?;
				}
			}
		}
		if let Some(gap) = row.gap {
			if gap >= lo && gap < hi {
				let px = PADX + row.len as i32 * FONTX;
				self.wm.fill_rect(self.win_id, px, py, FONTX, FONTY, SELECT_COLOR)?;
			}
		}
		Ok(())
	}

	fn exec_cmd(&mut self) -> Result<(), i64> {
		match self.cmd_buf.as_slice() {
			b":q" => {
				self.exit_requested = true;
				return Ok(());
			}
			b":w" => {
				self.flush_buffer()?;
				return Ok(());
			}
			b":wq" => {
				self.flush_buffer()?;
				self.exit_requested = true;
				return Ok(());
			}
			_ => {
				self.error = String::from(format!("Not an editor command: {}", core::str::from_utf8(&self.cmd_buf).unwrap_or("default")));
				return Err(-1);
			}
		}
	}

	fn flush_buffer(&mut self) -> Result<usize, i64> {
		let tmp = dup(self.fd);
		if tmp < 0 {
			self.error = format!("system error {}", errno_to_str(tmp));
			self.show_error = true;
			return Err(tmp);
		}

		let ret = lseek(tmp, 0, 0);
		if ret < 0 {
			self.error = format!("system error {}", errno_to_str(ret));
			self.show_error = true;
			return Err(ret);
		}

		let ret = ftruncate(self.fd, 0);
		if ret < 0 {
			self.error = format!("system error {}", errno_to_str(ret));
			self.show_error = true;
			return Err(ret);
		}
		let ret = write(tmp, &self.buffer);
		if ret < 0 {
			self.error = format!("system error {}", errno_to_str(ret));
			self.show_error = true;
			return Err(ret);
		}

		close(tmp);
		Ok(self.buffer.len())
	}
}

fn is_arrow(byte: u8) -> bool {
	matches!(byte, KEY_UP | KEY_DOWN | KEY_LEFT | KEY_RIGHT)
}

fn is_hjkl(byte: u8) -> bool {
	matches!(byte, b'h' | b'j' | b'k' | b'l')
}

fn selection(editor: &TextEditor) -> Option<(usize, usize)> {
	if editor.state != EditorMode::Visual {
		return None;
	}
	let lo = (editor.anchor.min(editor.cursor_b) as usize).min(editor.buffer.len());
	let hi_index = editor.anchor.max(editor.cursor_b);
	let end = if hi_index < editor.buffer.len() as u64 {
		(hi_index as usize) + 1
	} else {
		hi_index as usize
	};
	Some((lo, end.min(editor.buffer.len())))
}

fn logical_line_bounds(buf: &[u8], index: usize) -> (usize, usize) {
	let index = index.min(buf.len());
	let start = buf[..index].iter().rposition(|&b| b == b'\n').map(|p| p + 1).unwrap_or(0);
	let end = buf[index..].iter().position(|&b| b == b'\n').map(|p| index + p + 1).unwrap_or(buf.len());
	(start, end)
}

fn buffer_rows(buf: &[u8]) -> Vec<Row> {
	let mut out = Vec::new();
	if buf.is_empty() {
		out.push(Row { index: 0, origin: 0, len: 0, gap: Some(0) });
		return out;
	}
	let mut i = 0usize;
	let mut row_i = 0i32;
	loop {
		let line_start = i;
		while i < buf.len() && buf[i] != b'\n' {
			i += 1;
		}
		let line_end = i;
		let has_nl = i < buf.len();
		let display_end = if line_end > line_start && buf[line_end - 1] == b'\r' {
			line_end - 1
		} else {
			line_end
		};
		let display_len = display_end - line_start;
		let n = display_len.div_ceil(COLS as usize).max(1);
		for r in 0..n {
			let origin = line_start + r * COLS as usize;
			let len = if r + 1 == n {
				display_len - r * COLS as usize
			} else {
				COLS as usize
			};
			let gap = if r + 1 == n {
				Some(if has_nl { line_end } else { display_end })
			} else {
				None
			};
			out.push(Row { index: row_i, origin, len, gap });
			row_i += 1;
		}
		if has_nl {
			i += 1;
			if i == buf.len() {
				out.push(Row { index: row_i, origin: i, len: 0, gap: Some(i) });
			}
		} else {
			break;
		}
	}
	out
}

fn cell_of(rows: &[Row], index: usize) -> (i32, i32) {
	for row in rows {
		if row.len > 0 && index >= row.origin && index < row.origin + row.len {
			return ((index - row.origin) as i32, row.index);
		}
		if let Some(gap) = row.gap {
			if index >= row.origin + row.len && index <= gap {
				return (row.len as i32, row.index);
			}
		}
	}
	if let Some(last) = rows.last() {
		return (last.len as i32, last.index);
	}
	(0, 0)
}

fn index_at(rows: &[Row], row: i32, col: i32) -> Option<usize> {
	let row = rows.iter().find(|r| r.index == row)?;
	let max_col = if row.gap.is_some() {
		row.len as i32
	} else if row.len == 0 {
		0
	} else {
		row.len as i32 - 1
	};
	let col = col.clamp(0, max_col);
	if row.gap.is_some() && col == row.len as i32 {
		row.gap
	} else {
		Some(row.origin + col as usize)
	}
}

impl Drop for TextEditor {
	fn drop(&mut self) {
		close(self.fd);
		let _ = self.wm.destroy_window(self.win_id);
	}
}

#[unsafe(no_mangle)]
extern "Rust" fn main(argc: isize, _argv: *const *const u8) -> i32 {
	let mut args = uhv::args::args_lossy_skip_invalid().skip(1).peekable();
	let path = if argc < 2 {
		"/tmp/0"
	} else {
		args.next().unwrap_or("/tmp/0")
	};

	let Ok(mut text_editor) = TextEditor::new(path) else { return -1; };

	loop {
		loop {
			match text_editor.wm.poll_event() {
				Ok(Some(WmEvent::Key { code, pressed })) => {
					if let Err(err) = text_editor.handle_key(code, pressed) {
						return err as i32;
					}
				}
				Ok(Some(WmEvent::CloseRequested { .. })) => {
					let _ = text_editor.wm.destroy_window(text_editor.win_id);
					return 0;
				}
				Ok(Some(_)) | Ok(None) => break,
				Err(_) => {
					let _ = text_editor.wm.destroy_window(text_editor.win_id);
					return 0;
				}
			}
		}
		if text_editor.dirty {
			if let Err(err) = text_editor.redraw() {
				return err as i32;
			}
			if let Err(err) = text_editor.wm.present(text_editor.win_id) {
				return err as i32;
			}
			text_editor.dirty = false;
		}
		if text_editor.exit_requested {
			break;
		}
		nanosleep(0, 4_000_000);
	}
	0
}

fn copy_file_content(fd: i64, file_size: usize) -> Result<Vec<u8>, i64> {
	if fd < 0 {
		return Err(fd);
	}
	if file_size == 0 {
		return Ok(Vec::new());
	}
	let mut buf = vec![0u8; file_size];
	let tmp = dup(fd);
	if tmp < 0 {
		return Err(tmp);
	}
	let ret = lseek(tmp, 0, 0);
	if ret < 0 {
		close(tmp);
		return Err(ret);
	}

	let ret = read(tmp, &mut buf);
	if ret < 0 {
		close(tmp);
		return Err(ret);
	}

	close(tmp);
	Ok(buf)
}
