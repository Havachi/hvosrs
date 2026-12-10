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
const WIN_H: i32 = FONTY * (ROWS + 2) + PADY * 2;

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EditorMode {
	Normal,
	Insert,
	Visual,
	Command
}

pub struct TextEditor {
	pub win_id: WindowId,
	pub fd: i64,
	pub wm: WmConnection,
	pub buffer: Vec<u8>,
	pub cursor_b: u64,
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
				// retry and create the file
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
			cursor_b: if !&buf.is_empty() { (buf.len()-1) as u64} else {0} ,
			buffer:buf,
			state: EditorMode::Normal,
			cmd_buf: Vec::new(),
			cmd_buf_cursor: 0,
			show_error: false,
			error: String::new(),
			exit_requested: false,
			dirty: true,
		})
	}
	

	pub fn handle_key(&mut self, ch:u32, pressed: bool) -> Result<(), i64> {
        if !pressed { return Ok(()); }
        let c = match char::from_u32(ch) { Some(c) => c, None => return Ok(()) };
        let byte = c as u8;
		match byte {
			//Enter
            b'\n' => {
				match self.state {
					EditorMode::Insert => {
						self.buffer.insert(self.cursor_b as usize, b'\n');
						self.cursor_b += 1;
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
			//Backspace | Delete
            0x08 | 0x7f => {
				match self.state {
					EditorMode::Insert => {
						if self.cursor_b > 0 {
							self.buffer.remove((self.cursor_b - 1) as usize);
							self.cursor_b = self.cursor_b.saturating_sub(1);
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
			//Tab
			b'\t' => {
				if self.state == EditorMode::Insert {
					let rem = 4 - ((self.cursor_b % 4) as usize);
					for _ in 0..rem {
						self.buffer.insert(self.cursor_b as usize, b' ');
						self.cursor_b += 1;
					}
				}
			}
			//Any printable ascii
			0x20..=0x7e => {
				match self.state {
					EditorMode::Normal => {
						if byte == b'i' {
							self.show_error = false;
							self.state = EditorMode::Insert;
						} else if byte == b':' {
							self.cmd_buf.clear();
							self.show_error = false;
							self.state = EditorMode::Command;
							self.cmd_buf.push(byte);
							self.cmd_buf_cursor = 1;
						} else if byte == b'v' {
							self.show_error = false;
							self.state = EditorMode::Visual;
						}
					},
					EditorMode::Insert => {
						self.buffer.insert(self.cursor_b as usize, byte);
						self.cursor_b += 1;
					}
					EditorMode::Command => {
						self.cmd_buf.insert(self.cmd_buf_cursor as usize, byte);
						self.cmd_buf_cursor += 1;
					}
					_ => {

					}
				}
			}
			//ESC
			0x1B => {
				self.state = EditorMode::Normal
			}
            _ => {}
        }
		self.dirty = true;
		Ok(())
	}

	pub fn redraw(&mut self) -> Result<(), i64> {
		let mut y = 0;

		self.wm.fill_rect(self.win_id, 0, 0, WIN_W, WIN_H-16, 0x696969)?;

		let wrapped_lines = self.buffer
			.split(|&b| b == b'\n')
			.map(|line| line.strip_suffix(b"\r").unwrap_or(line))
			.flat_map(|line| {
				line.chunks(80)
				.chain(core::iter::once(b"".as_slice()))
				.take(line.len().div_ceil(80).max(1))
			});
		for line in wrapped_lines {
			if !line.is_empty() {
				self.wm.draw_text(self.win_id, PADX, FONTY * y + PADY, line, Color::black().as_u32(), 1)?;
			}
			y += 1;
			if y >= ROWS {
				break;
			}
		}
		if self.show_error {
			self.wm.draw_text_withbg(self.win_id, PADX, FONTY * ROWS, self.error.as_bytes(), Color::white().as_u32(), Color::red().as_u32(), 1)?;
		} else {
			if self.state != EditorMode::Command {
				let mode_text = match self.state {
					EditorMode::Normal => "-- NORMAL --",
					EditorMode::Insert => "-- INSERT --",
					EditorMode::Visual => "-- VISUAL --",
					EditorMode::Command => unreachable!()
				};
				self.wm.draw_text(self.win_id, PADX, FONTY * ROWS, mode_text.as_bytes(), Color::black().as_u32(), 1)?;
			} else {
				self.wm.draw_text(self.win_id, PADX, FONTY * ROWS, &self.cmd_buf, Color::black().as_u32(), 1)?;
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
		println!("flushbuffer");
		let tmp = dup(self.fd);
		if tmp < 0 {
			self.error = format!("system error {}", errno_to_str(tmp));
			self.show_error = true;
			return Err(tmp);
		}
		println!("dup ok, fd = {tmp}");

		let ret = lseek(tmp, 0, 0);
		if ret < 0 {
			self.error = format!("system error {}", errno_to_str(ret));
			self.show_error = true;
			return Err(ret);
		}
		println!("seek ok");

		let ret = ftruncate(self.fd, 0);
		if ret < 0 {
			self.error = format!("system error {}", errno_to_str(ret));
			self.show_error = true;
			return Err(ret);
		}
		println!("trunk ok");
		let ret = write(tmp, &self.buffer);
		if ret < 0 {
			self.error = format!("system error {}", errno_to_str(ret));
			self.show_error = true;
			return Err(ret);
		}
		println!("write ok");

		close(tmp);
		println!("flush ok");

		return Ok(self.buffer.len());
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
	return Ok(buf);
}
