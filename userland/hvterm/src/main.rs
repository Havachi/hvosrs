#![no_std]
#![no_main]
extern crate alloc;
use uhv::{graphics::Color, ioctl::{TIOCGPTN, TIOCSWINSZ}, protocol::WmEvent, *};

pub const BACKGROUND_COLOR: u32 = 0x0f0f0f;
pub const FOREGROUND_COLOR: u32 = 0xfcfcfa;


use alloc::{vec::Vec, vec};

use crate::{VfsFileOpenflags, WmConnection, open};

const COLS: usize = 100;
const ROWS: usize = 37;
const FONT_W: i32 = 8;
const FONT_H: i32 = 8;
const PAD: i32 = 4;

#[derive(Clone, Copy)]
struct Cell {
	ch: u8,
	fg: u32,
}

impl Cell {
	const fn blank() -> Self {
		Self { ch: b' ', fg: FOREGROUND_COLOR }
	}
}

enum AnsiState {
	Normal,
	Esc,
	Csi,
}

struct Terminal {
	wm: WmConnection,
	win: u32,
	master_fd: i64,
	grid: Vec<Vec<Cell>>,
	cursor_row: usize,
	cursor_col: usize,
	fg: u32,
	ansi: AnsiState,
	ansi_args: [u8; 16],
	ansi_arg_len: usize,
	dirty_rows: [bool; ROWS],
	need_clear: bool,
}

impl Terminal {
	fn new(wm:WmConnection, win: u32, master_fd: i64) -> Self {
		Self {
			wm, win, master_fd,
			grid: vec![vec![Cell::blank(); COLS]; ROWS],
			cursor_row: 0, cursor_col: 0,
			fg: FOREGROUND_COLOR,
			ansi: AnsiState::Normal,
			ansi_args: [0; 16],
			ansi_arg_len: 0,
			dirty_rows: [true; ROWS],
			need_clear: true,
		}
	}

    fn write_byte(&mut self, b: u8) {
		match self.ansi {
			AnsiState::Normal => {
				if b == 0x1b {
					self.ansi = AnsiState::Esc;
					self.ansi_arg_len = 0;
				} else {
					self.write_plain(b);
				}
			}
			AnsiState::Esc => {
				self.ansi = if b == b'[' { AnsiState::Csi } else { AnsiState::Normal };
			}
			AnsiState::Csi => {
				if (0x40..=0x7e).contains(&b) {
					self.execute_csi(b);
					self.ansi = AnsiState::Normal;
				} else if self.ansi_arg_len < self.ansi_args.len() {
					self.ansi_args[self.ansi_arg_len] = b;
					self.ansi_arg_len += 1;
				}
			}
		}
    }

	fn write_plain(&mut self, b: u8) {
        match b {
            b'\r' => { self.cursor_col = 0; }
            b'\n' => {
				self.mark_row(self.cursor_row);
				self.cursor_row += 1;
				self.mark_row(self.cursor_row);
				self.cursor_col = 0;
				self.scroll_if_needed();
			}
			b'\t' => {
				let stop = (self.cursor_col / 8 + 1) * 8;
				self.mark_row(self.cursor_row);
				self.cursor_col = stop.min(COLS - 1);
				self.mark_row(self.cursor_row);
			}
            0x08 => {
				if self.cursor_col > 0 {
					self.mark_row(self.cursor_row);
					self.cursor_col -= 1;
					self.mark_row(self.cursor_row);
				}
				self.set_cell(b' ');
			}
            0x20..=0x7e => {
                self.set_cell(b);
                self.cursor_col += 1;
                if self.cursor_col >= COLS {
					self.mark_row(self.cursor_row);
                    self.cursor_col = 0;
                    self.cursor_row += 1;
					self.mark_row(self.cursor_row);
                    self.scroll_if_needed();
                }
            }
            _ => {}
        }
	}

	fn execute_csi(&mut self, terminator: u8) {
		let mut args_buf = [0u8; 16];
		let len = self.ansi_arg_len;
		args_buf[..len].copy_from_slice(&self.ansi_args[..len]);
		let args = &args_buf[..len];
		match terminator {
			b'm' => self.apply_sgr(args),
			b'C' => {
				self.cursor_col = (self.cursor_col + csi_count(args)).min(COLS - 1);
			}
			b'D' => {
				self.cursor_col = self.cursor_col.saturating_sub(csi_count(args));
			}
			b'A' => {
				self.cursor_row = self.cursor_row.saturating_sub(csi_count(args));
			}
			b'B' => {
				self.cursor_row = (self.cursor_row + csi_count(args)).min(ROWS - 1);
			}
			b'H' => {
				let (row, col) = csi_cursor(args);
				self.cursor_row = row.min(ROWS - 1);
				self.cursor_col = col.min(COLS - 1);
			}
			b'J' => {
				for line in &mut self.grid {
					line.fill(Cell::blank());
				}
				self.mark_all();
				self.need_clear = true;
			}
			_ => {}
		}
	}

	fn apply_sgr(&mut self, args: &[u8]) {
		if args.is_empty() {
			self.apply_sgr_code(0);
			return;
		}
		let mut value: u16 = 0;
		let mut seen = false;
		for &b in args {
			if b == b';' {
				self.apply_sgr_code(if seen { value.min(255) as u8 } else { 0 });
				value = 0;
				seen = false;
			} else if b.is_ascii_digit() {
				seen = true;
				value = value.saturating_mul(10).saturating_add((b - b'0') as u16);
			}
		}
		self.apply_sgr_code(if seen { value.min(255) as u8 } else { 0 });
	}

	fn apply_sgr_code(&mut self, code: u8) {
		match code {
			0 | 39 => self.fg = FOREGROUND_COLOR,
			1 => {}
			30..=37 => self.fg = VGA[(code - 30) as usize],
			90..=97 => self.fg = VGA_BRIGHT[(code - 90) as usize],
			_ => {}
		}
	}

	fn set_cell(&mut self, ch: u8) {
        if self.cursor_row < ROWS && self.cursor_col < COLS {
            self.grid[self.cursor_row][self.cursor_col] = Cell { ch, fg: self.fg };
			self.mark_row(self.cursor_row);
        }
    }

    fn scroll_if_needed(&mut self) {
        while self.cursor_row >= ROWS {
            self.grid.remove(0);
            self.grid.push(vec![Cell::blank(); COLS]);
            self.cursor_row -= 1;
        }
		self.mark_all();
    }

    fn redraw(&mut self) -> Result<(), i64> {
		if self.need_clear {
			let w = COLS as i32 * FONT_W;
			let h = ROWS as i32 * FONT_H;
	        self.wm.fill_rect(self.win, 0, 0, w + 2*PAD, h+2*PAD, Color::from_u32(BACKGROUND_COLOR).with_alpha(0x0a))?;
			self.need_clear = false;
		}


		for row in 0..ROWS {
			if !self.dirty_rows[row] {
				continue;
			}
			let y = PAD + row as i32 * FONT_H;
			self.wm.fill_rect(self.win, PAD, y, COLS as i32 * FONT_W, FONT_H, Color::from_u32(BACKGROUND_COLOR).with_alpha(0x0a))?;
			let line = &self.grid[row];
			let end = line.iter().rposition(|c| c.ch != b' ').map(|i| i + 1).unwrap_or(0);
			let mut i = 0;
			while i < end {
				let color = line[i].fg;
				let start = i;
				i += 1;
				while i < end && line[i].fg == color {
					i += 1;
				}
				let mut bytes = [0u8; COLS];
				for (n,cell) in line[start..i].iter().enumerate() {
					bytes[n] = cell.ch;
				}
				self.wm.draw_text(
					self.win, 
					PAD + start as i32 * FONT_W, 
					y, 
					&bytes[..i - start], 
					color, 
				1
				)?;
			}
			if row == self.cursor_row {
				let cx = PAD + self.cursor_col as i32 * FONT_W;
				self.wm.fill_rect(self.win, cx, y, FONT_W, FONT_H, FOREGROUND_COLOR)?;
				let ch = self.grid[row][self.cursor_col].ch;
				if ch != b' ' {
					self.wm.draw_text(self.win, cx, y, &[ch], FOREGROUND_COLOR, 1)?;
				}
			}
			self.dirty_rows[row] = false;
		}
        self.wm.present(self.win)?;
        Ok(())
    }

    fn pump_pty(&mut self) -> Result<(), i64> {
        let mut buf = [0u8; 256];
        let mut got = false;
        loop {
            let n = read(self.master_fd, &mut buf);
            if n == 0 {
                return Err(0);
            }
            if n < 0 { break; }
            got = true;
            for &b in &buf[..n as usize] { self.write_byte(b); }
        }
        if got { self.redraw()?; }
        Ok(())
    }

    fn handle_key(&mut self, ch: u32, pressed: bool) -> Result<(), i64> {
        if !pressed { return Ok(()); }
        if (0xC1..=0xC4).contains(&ch) {
            write(self.master_fd, &[0x1b, b'[', (ch as u8) & 0x7F]);
            return Ok(());
        }
        let c = match char::from_u32(ch) { Some(c) => c, None => return Ok(()) };
        let byte = c as u8;
        match byte {
            b'\n' | b'\r' => { write(self.master_fd, &[b'\n']); }
            0x08 | 0x7f => { write(self.master_fd, &[0x08]); }
            b'\t' | 0x20..=0x7e => { write(self.master_fd, &[byte]); }
            _ => {}
        }
        Ok(())
    }

	fn mark_row(&mut self, row:usize) {
		if row < ROWS {
			self.dirty_rows[row] = true;
		}
	}

	fn mark_all(&mut self) {
		self.dirty_rows = [true; ROWS];
	}

}

const VGA: [u32; 8] = [
	0x262427, 0xff7272, 0xbcdf59, 0xffca58, 0x49cae4, 0xa093e2, 0xaee8f4, 0xfcfcfa,
];
const VGA_BRIGHT: [u32; 8] = [
	0x262427, 0xff666d, 0xb3e03a, 0xffc739, 0x00cde8, 0xa392e8, 0x9deaf6, 0xfcfcfa,
];

fn csi_count(args: &[u8]) -> usize {
	let mut n: usize = 0;
	let mut seen = false;
	for &b in args {
		if b.is_ascii_digit() {
			seen = true;
			n = n.saturating_mul(10).saturating_add((b - b'0') as usize);
		} else {
			break;
		}
	}
	if !seen || n == 0 { 1 } else { n }
}

fn csi_cursor(args: &[u8]) -> (usize, usize) {
	let mut row: usize = 1;
	let mut col: usize = 1;
	if let Some(idx) = args.iter().position(|b| *b == b';') {
		row = csi_count(&args[..idx]);
		col = csi_count(&args[idx + 1..]);
	} else if !args.is_empty() {
		row = csi_count(args);
	}
	(row.saturating_sub(1), col.saturating_sub(1))
}

pub struct TermArgs {
	command: Vec<u8>,
}

impl TermArgs {
	pub const fn empty() -> TermArgs {
		TermArgs{
			command: Vec::new(),
		}
	}
}

fn parse_args() -> TermArgs {
	let mut ag = TermArgs::empty();
	let mut arg = uhv::args::args_cstr();
	match arg.next() {
		Some(a) => match a.to_bytes() {
			b"-c" => {
				let cmd = arg.next().unwrap_or_default();
				ag.command = cmd.to_bytes().to_vec();
			}
			_ => {
			}
		},
		None => {}
	}
	ag
}

#[unsafe(no_mangle)]
extern "Rust" fn main(_: isize, _: *const *const u8) -> i32 {
    println!("term started");
	let master = open(
		b"/dev/ptmx\0",
		(VfsFileOpenflags::O_RDWR | VfsFileOpenflags::O_NONBLOCK).bits() as u64,
	);
	if master < 0 { return -1; }
    let mut idx_buf = [0u8;4];
    let rret = ioctl(master, TIOCGPTN, 0, &mut idx_buf);
    if  rret < 0 {
        return -1;
    }
    let index = u32::from_le_bytes(idx_buf);
    let mut ws_buf = [0u8; 8];
    ws_buf[0..2].copy_from_slice(&(ROWS as u16).to_le_bytes());
    ws_buf[2..4].copy_from_slice(&(ROWS as u16).to_le_bytes());
    ioctl(master, TIOCSWINSZ, 0, &mut ws_buf);
	let mut program = Vec::new();

	if let Some(prog) = uhv::args::args_cstr().nth(1) {
		program.extend_from_slice(prog.to_bytes());
		program.push(0);
	} else {
		program.extend_from_slice(b"/bin/shell");
		program.push(0);
	};
    let pid = fork();
    if pid == 0 {
        let slave_path = alloc::format!("/dev/pts/{}\0", index);
        let slave = open(slave_path.as_bytes(), VfsFileOpenflags::O_RDWR.bits() as u64);
        if slave < 0 { eprintln!("/dev/pts/{} not found", index);exit(1); }
        dup2(slave, 0);
        dup2(slave, 1);
        dup2(slave, 2);
        close(slave);
        close(master);
        execve(&program, ([program.as_ptr(), core::ptr::null::<u8>()]).as_ptr(), core::ptr::null());
        exit(1)
    }

    let Ok(mut wm)  = WmConnection::connect() else {
        return -1;
    };

    let Ok(win) = wm.create_window(20, 20,
        COLS as i32 * FONT_W + 2 * PAD, 
        (ROWS as i32 + 2) * FONT_H + 2 * PAD + 8,
        b"hvterm",
    ) else { return -1; };

    let mut term = Terminal::new(wm, win, master);

    if let Err(term_err) = term.redraw() {
        return term_err as i32;
    }


    loop {
        loop {
            match term.wm.poll_event() {
                Ok(Some(WmEvent::Key { code, pressed })) => {
                    if let Err(err) = term.handle_key(code, pressed) {
                        return err as i32;
                    }
                }
                Ok(Some(WmEvent::CloseRequested { .. })) => {
                    let _ = term.wm.destroy_window(win);
                    return 0;
                }
                Ok(Some(_)) | Ok(None) => break,
                Err(_) => {
                    let _ = term.wm.destroy_window(win);
                    return 0;
                }
            }
        }
        if let Err(err) = term.pump_pty() {
            let _ = term.wm.destroy_window(win);
            return err as i32;
        }
        
        nanosleep(0, 4_000_000);
    }
}