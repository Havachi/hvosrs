#![no_std]
#![no_main]

pub mod builtins;
use core::ptr::{null};

use builtins::*;

use alloc::{collections::BTreeMap, format, string::{String, ToString}, vec::Vec};
use uhv::{display::{FbFixScreenInfo, FbVarScreenInfo}, *};
extern crate alloc;

pub fn init(env: &mut Env) {
	env.history = Vec::new();
	env.prompt = String::from(format!("\x1b[92m-> \x1b[0m\x1b[94m{}\x1b[0m > ", String::from("/")));
	env.vars = BTreeMap::new();
	env.vars.insert(String::from("?"), ShellVar::Int(0));
	env.vars.insert(String::from("PATH"), ShellVar::Str(String::from("/bin")));
	env.vars.insert(String::from("PWD"), ShellVar::Str(String::from("/")));

}

#[unsafe(no_mangle)]
extern "Rust" fn main(_: isize, _: *const *const u8) -> i32 {
	let mut env = Env::default();
	init(&mut env);
	let mut line_buffer = Vec::with_capacity(1024);
	let mut cursor = 0usize;
	print!("{}", env.prompt);
	loop {
		let mut c = getchar();
		while c != b'\n' {
			if c == 0x1B {//Handle extended codes
				let bracket = getchar();
				let dir = getchar();
				if bracket == b'[' {
					if dir == b'D' && cursor > 0 {
						cursor -= 1;
						write(1, b"\x1b[D");
					} else if dir == b'C' && cursor < line_buffer.len() {
						cursor += 1;
						write(1, b"\x1b[C");
					}
				}
			
			} else if c == 0x08 { //Handle Backspace
				if cursor > 0 {
					line_buffer.remove(cursor - 1);
					cursor -= 1;
					write(1, b"\x1b[D");
					write(1, &line_buffer[cursor..]);
					write(1, b" ");
					move_left(line_buffer.len() - cursor + 1);
				}
			} else if c != b'\0' {//Handle any other characters
				if cursor < line_buffer.len() {
					line_buffer.insert(cursor, c);
				} else {
					line_buffer.push(c);
				}
				write(1, &line_buffer[cursor..]);
				move_left(line_buffer.len() - cursor - 1);
				cursor += 1;
			}
			c = getchar();
		}
		
		let line = str::from_utf8(&line_buffer).unwrap_or("");
		env.history.push(line.to_string());
		println!();
		let res = repl(&mut env, &line_buffer);

		match res {
			Ok(_) => {
				env.set_var("?".to_string(), ShellVar::Int(0));
			},
			Err(e) => {
				if e == 127 {
					
				} else {
					eprintln!("err: {}", errno_to_str(e));
				}
				env.set_var("?".to_string(), ShellVar::Int(e));
			},
		}
		print!("{}", env.prompt);
		line_buffer.clear();
		cursor = 0;
	}
}

fn repl(env: &mut Env, buf: &Vec<u8>) -> Result<(), i64> {
	if buf.len() == 0 {
		return Ok(());
	}
	let (_, args) = split_cmd(buf)?;
	let parsed = replace_vars(env, &args);
	let cmd = parsed[0].clone();

	match run_builtin(env, &parsed) {
		Some(res) => return res,
		None => {}
	}

	if parsed[0].contains('=') {
		return set_var(env, &parsed[0]);
	}

	//contains a pipe, so go in pipe mode
	if buf.contains(&b'|') {
		let mut pipeidx = 0;
		for i in 0..parsed.len() {
			if parsed[i] == "|".to_string(){
				pipeidx = i;
				break;
			}
		}
		if pipeidx == 0 || pipeidx + 1 >= parsed.len() {
			return Err(127);
		}

		let mut full_left_cmd = Vec::from(&parsed[..pipeidx]);
		let mut full_right_cmd = Vec::from(&parsed[pipeidx+1..]);
		full_left_cmd[0] = resolve_prog_path(env, &full_left_cmd[0])?;
		full_right_cmd[0] = resolve_prog_path(env, &full_right_cmd[0])?;

		let mut fds = [0i32; 2];
		let ret = pipe(&mut fds);
		if ret < 0 {
			return Err(ret);
		}
		let read_fd = fds[0] as i64;
		let write_fd = fds[1] as i64;

		let fret1 = fork();
		if fret1 == 0 {
			let dupret = dup2(write_fd as u64, 1);
			if dupret < 0 {
				eprintln!("error during dup: {}", errno_to_str(dupret));
				exit(1);
			}
			close(read_fd);
			close(write_fd);
			exec_program(env, &full_left_cmd[0], &full_left_cmd);
		} else if fret1 > 0 {
			let fret2 = fork();
			if fret2 == 0 {
				let dupret = dup2(read_fd as u64, 0);
				if dupret < 0 {
					eprintln!("error during dup: {}", errno_to_str(dupret));
					exit(1);
				}
				close(read_fd);
				close(write_fd);
				exec_program(env, &full_right_cmd[0], &full_right_cmd);
			}
			close(read_fd);
			close(write_fd);
			let _ = waitid(0, 0, 0, 0);
			let _ = waitid(0, 0, 0, 0);
			return Ok(());
		}
		eprintln!("shell: failed to fork");
		return Err(fret1);
	}

	let path = match  resolve_prog_path(env, &args[0]) {
		Ok(p) => p,
		Err(_) => {
			eprintln!("shell: command not found: {}", cmd);
			return Err(127);
		}
	};
	spawn(env, &path, &parsed)
}

fn resolve_prog_path(env: &Env, cmd: &String) -> Result<String, i64> {
	if cmd.contains("/") {
		let res = open(cmd.as_bytes(), 0);
		if res > 0 {
			close(res);
			return Ok(String::from(cmd.clone()));
		} else {
			return Err(127);
		}
	} else {
		if let ShellVar::Str(shellpath) = env.get_var(&"PATH".to_string()).ok_or(-1)? {
			for dirs_path in shellpath.split_terminator(':') {
				if dirs_path.is_empty() {
					continue;
				}
				let mut try_resolve_path = String::from(dirs_path);
				try_resolve_path.push('/');
				try_resolve_path.push_str(&cmd);
				let res = open(try_resolve_path.as_bytes(), 0);
				if res > 0 {
					close(res);
					return Ok(String::from(try_resolve_path));
				}
			}
			return Err(127);
		}
	}
	return Err(127);
}

fn spawn(env: &Env, path: &str, args: &Vec<String>) -> Result<(), i64> {
	let p = fork();
	if p == 0 {
		exec_program(env, path, args);
	} else if p > 0 {
		let _ = waitid(0, 0, 0, 0);
		return Ok(());
	} else {
		eprintln!("shell: failed to fork");
		exit(p as u32);
	}
}

/// Owned `execve` arguments. The pointer vectors alias `argv_bufs` and `env_bufs`,
/// so those buffers stay in this struct for the call.
struct ExecFrame {
	path: Vec<u8>,
	argv_bufs: Vec<Vec<u8>>,
	argv: Vec<*const u8>,
	env_bufs: Vec<Vec<u8>>,
	envp: Vec<*const u8>,
}

impl ExecFrame {
	fn new(env: &Env, path: &str, args: &[String]) -> Self {
		let mut path_buf = Vec::with_capacity(path.len() + 1);
		path_buf.extend_from_slice(path.as_bytes());
		path_buf.push(0);

		let mut argv_bufs = Vec::with_capacity(args.len());
		for arg in args {
			let mut buf = Vec::with_capacity(arg.len() + 1);
			buf.extend_from_slice(arg.as_bytes());
			buf.push(0);
			argv_bufs.push(buf);
		}
		let mut argv = Vec::with_capacity(args.len() + 1);
		for buf in &argv_bufs {
			argv.push(buf.as_ptr());
		}
		argv.push(null());

		let mut env_bufs = Vec::with_capacity(env.vars.len());
		for (name, value) in &env.vars {
			let mut buf = Vec::new();
			buf.extend_from_slice(name.as_bytes());
			buf.push(b'=');
			match value {
				ShellVar::Int(i) => buf.extend_from_slice(i.to_string().as_bytes()),
				ShellVar::Str(s) => buf.extend_from_slice(s.as_bytes()),
			}
			buf.push(0);
			env_bufs.push(buf);
		}
		let mut envp = Vec::with_capacity(env_bufs.len() + 1);
		for buf in &env_bufs {
			envp.push(buf.as_ptr());
		}
		envp.push(null());

		Self { path: path_buf, argv_bufs, argv, env_bufs, envp }
	}
}

fn exec_program(env: &Env, path: &str, args: &[String]) -> ! {
	let frame = ExecFrame::new(env, path, args);
	let ret = execve(frame.path.as_slice(), frame.argv.as_ptr(), frame.envp.as_ptr());
	eprintln!("shell: {}: {}", errno_to_str(ret), path);
	exit(ret as u32);
}

///Return None if the command was not found in the builtin command list
/// 
///Return Some(Ok) if the command was a builtin and return successfully
/// 
///Return Some(Err) if the command was a builtin and return an error
fn run_builtin(env: &mut Env, args: &Vec<String>) -> Option<Result<(), i64>> {
	let cmd = args[0].clone();

	let res = match cmd.as_str() {
		"cd" => cd(env, &args),
		"clear" => clear(),
		"echo" => echo(env, &args),
		"exec" => exec(&args),
		"exit" => exit(0),
		"help" => {
			if args.len() == 1 {
				help(&String::new())
			} else {
				help(&args[1])
			}
		},
		"history" => history(env),
		"mkdir" => mkdir_wrapper(&args),
		"mkfs" => mkfs(&args),
		"mount" => builtins::mount(&args),
		"now" => now(),
		"pwd" => pwd(env),
		"test" => test(),
		"event" => read_event(),
		_ => {
			return None;
		}
	};
	Some(res)
}

fn split_cmd(buf: &Vec<u8>) -> Result<(String, Vec<String>), i64>{

	let trim = buf.trim_ascii();
	let full = str::from_utf8(trim).map_err(|_| -22)?;
	let mut args = Vec::new();
	let mut cmd = String::new();

	for (i, sub) in full.split_terminator(" ").enumerate() {
		if i == 0 {
			cmd = String::from(sub)
		}
		args.push(String::from(sub));
	}
	Ok((cmd, args))
}

fn mkdir_wrapper(arg: &Vec<String>) -> Result<(), i64> {
	if arg.len() < 2 {
		return Err(-22);
	}
	let ret = mkdir(arg[1].as_str());
	if ret < 0 {
		return Err(ret);
	}
	Ok(())
}

#[derive(Debug, Default)]
pub struct Env {
	pub history: Vec<String>,
	pub prompt: String,
	pub vars: BTreeMap<String, ShellVar>,
}

impl Env {
	pub fn update(&mut self) {
		if let Some(ShellVar::Str(pwd)) = self.get_var(&"PWD".to_string()) {
			self.prompt = String::from(format!("\x1b[92m-> \x1b[0m\x1b[94m{}\x1b[0m > ", pwd));
		} else {
			self.prompt = String::from(format!("\x1b[92m-> \x1b[0m\x1b[94m\x1b[0m > ",));
		};
	}
	pub fn set_var(&mut self, var_name: String, var_value: ShellVar) {
		if let Some(var) = self.vars.get_mut(&var_name) {
			*var = var_value;
		}
	}
	pub fn get_var(&self, var_name: &String) -> Option<ShellVar> {
		if let Some(var) = self.vars.get(var_name) {
			return Some(var.clone());
		}
		None
	}
}

fn join_pwd(current: &str, arg: &str) -> String {
	let mut parts: alloc::vec::Vec<&str> = alloc::vec::Vec::new();
	if !arg.starts_with('/') {
		for p in current.split('/') {
			if !p.is_empty() { parts.push(p);}
		}
	}
	for p in arg.split('/') {
		match p {
			"" | "." => {}
			".." => { parts.pop(); }
			name => parts.push(name),
		}	
	} 
	if parts.is_empty() {
		return alloc::string::String::from("/");
	}
	let mut out = alloc::string::String::new();
	for p in parts {
		out.push('/');
		out.push_str(p);
	}
	out
}

#[derive(Debug, Clone)]
pub enum ShellVar {
	Int(i64),
	Str(String),
}
impl core::fmt::Display for ShellVar {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			ShellVar::Int(n) => write!(f, "{}", n),
			ShellVar::Str(s) => write!(f, "{}", s),
		}
	}
}

fn replace_vars(env: &Env, args: &Vec<String>) -> Vec<String> {
	args.iter().map(|arg| expand_string(env, arg)).collect()
}

fn expand_string(env: &Env, input: &str) -> String {
	let mut res= String::with_capacity(input.len());
	let mut chars = input.chars().peekable();

	while let Some(c) = chars.next() {
		if c == '$' {
			let mut var_name = String::new();

			while let Some(&next_c) = chars.peek() {
				if next_c.is_ascii_alphanumeric() || next_c == '_' {
					var_name.push(chars.next().unwrap());
				} else {
					break;
				}
			}
			if var_name.is_empty() {
				res.push('$');
			} else if let Some(val) = env.get_var(&var_name) {
				res.push_str(&val.to_string());
			}
		} else {
			res.push(c);
		}
	}
	res
}

//x=y
fn set_var(env: &mut Env, args: &String) -> Result<(), i64> {
	if args.contains("=") {
		if let Some((var, val_str)) = args.split_once('=') {
			let val = val_str
				.parse::<i64>()
				.map(ShellVar::Int)
				.unwrap_or_else(|_| ShellVar::Str(val_str.to_string()));
			//Update existing
			if env.vars.contains_key(&var.to_string()) {
				env.set_var(var.to_string(), val);
			} else { // Create new var
				env.vars.insert(var.to_string(), val);
			}
			return Ok(());
		}
	}
	// goes here if arg doesn't contain '='
	Err(-22)
}

fn move_left(n: usize) {
	if n == 0 {
		return;
	}
	let mut digits = [0u8; 10];
	let mut v = n;
	let mut i = digits.len();
	while v > 0 {
		i -= 1;
		digits[i] = b'0' + (v % 10) as u8;
		v /= 10;
	}
	let digits = &digits[i..];
	let mut seq = [0u8; 16];
	seq[0] = 0x1b;
	seq[1] = b'[';
	seq[2..2 + digits.len()].copy_from_slice(digits);
	let end = 2 + digits.len();
	seq[end] = b'D';
	write(1, &seq[..=end]);
}

fn read_event() -> Result<(), i64> {
	match read_key_event() {
		Ok(ev) => {
			println!("key={} pressed={}", ev.key, ev.pressed);
			Ok(())
		}
		Err(err) => {
			eprintln!("event: {}", errno_to_str(err));
			Err(err)
		}
	}
}

fn backdrop(y: u32, frame: u32) -> u32 {
	let t = y.wrapping_add(frame.wrapping_mul(2)) & 255;
	let wave = if t < 128 { t } else { 255 - t };
	let r = 8 + wave / 8;
	let g = 28 + wave / 2;
	let b = 56 + wave;
	(r << 16) | (g << 8) | b
}

unsafe fn fill_row(pixels: *mut u32, stride: usize, y: usize, width: usize, color: u32) {
	let row = unsafe { pixels.add(y * stride) };
	for x in 0..width {
		unsafe { *row.add(x) = color };
	}
}

fn fill_circle(
	pixels: *mut u32, stride: usize, width: i32, height: i32,
	cx: i32, cy: i32, radius: i32, color: u32,
) {
	let r2 = radius * radius;
	let y0 = (cy - radius).max(0);
	let y1 = (cy + radius).min(height - 1);
	let x_lo = (cx - radius).max(0);
	let x_hi = (cx + radius).min(width - 1);
	for y in y0..=y1 {
		let dy = y - cy;
		let row = unsafe { pixels.add(y as usize * stride) };
		for x in x_lo..=x_hi {
			let dx = x - cx;
			if dx * dx + dy * dy <= r2 {
				unsafe { *row.add(x as usize) = color };
			}
		}
	}
}

pub fn test() -> Result<(), i64> {

	let mut buf = [0u8; 4096];

	let event_fd = open(b"/dev/event0", VfsFileOpenflags::O_NONBLOCK.bits() as u64);
	let mouse_fd = open(b"/dev/mouse0", VfsFileOpenflags::O_NONBLOCK.bits() as u64);

	let open_flags = VfsFileOpenflags::O_RDWR | VfsFileOpenflags::O_NONBLOCK;
	let fd = open(b"/dev/fb0", open_flags.bits() as u64);
	if fd < 0 {
		eprintln!("Failed to open the framebuffer: {}", errno_to_str(fd));
		return Err(-1);
	}
	let ret = ioctl(fd as u64, FBIOGET_FSCREENINFO as u32, 0, &mut buf);
	if ret < 0 {
		eprintln!("Failed to ioctl the framebuffer: {}", errno_to_str(ret));
	}
	let fix = unsafe { FbFixScreenInfo::from_raw(&buf[0..size_of::<FbFixScreenInfo>()]) };

	let ret = ioctl(fd as u64, FBIOGET_VSCREENINFO as u32, 0, &mut buf[size_of::<FbFixScreenInfo>()..]);
	if ret < 0 {
		eprintln!("Failed to ioctl the framebuffer: {}", errno_to_str(ret));
	}
	let var = unsafe { FbVarScreenInfo::from_raw(&buf[size_of::<FbFixScreenInfo>()..size_of::<FbVarScreenInfo>()]) };

	let smemlen= fix.smem_len as u64;
	let prot = MmapProt::PROT_READ | MmapProt::PROT_WRITE;
	let flags = MmapFlags::MAP_SHARED;
	let mapped = mmap(0, smemlen, prot.bits() as u64, flags.bits() as u64, fd as u64, 0);
	if mapped < 0 {
		eprintln!("Failed to mmap: {}", errno_to_str(mapped));
	}
	
	let pixels = mapped as *mut u32;
	let width = var.xres as i32;
	let height = var.yres as i32;
	let stride = fix.line_length as usize / 4;
	let radius = 8;
	let mut frame: u32 = 0;
	let mut cursor_x = width / 2;
	let mut cursor_y = height / 2;

	let mut vel_x = 7i32;
	let mut vel_y = 5i32;

	let mut mouse_data = [0u8; 3];
	let cursor_colors: [u32; 3] = [0x00FF0000, 0x0000ff00, 0x0000ff];
	let mut curcolcur: usize = 0;
	loop {
		for y in 0..height {
			let color = backdrop(y as u32, frame);
			unsafe { fill_row(pixels, stride, y as usize, width as usize, color) };
		}

		while read(mouse_fd, &mut mouse_data) >= 0 {
			cursor_x += mouse_data[0] as i8 as i32;
			cursor_y -= mouse_data[1] as i8 as i32;
			cursor_x = cursor_x.clamp(0, width-1);
			cursor_y = cursor_y.clamp(0, height-1);
			if mouse_data[2] & 1 << 0 != 0{
				curcolcur = curcolcur.wrapping_add(1);
			}
			if mouse_data[2] & 1 << 1 != 0 {
				curcolcur = curcolcur.wrapping_sub(1);
			}
		}
		fill_circle(pixels, stride, width, height, cursor_x, cursor_y, radius, cursor_colors[curcolcur % 3]);

		nanosleep(0, 30_000_000);
		frame = frame.wrapping_add(1);
	}
	
	munmap(mapped as u64, smemlen);
	Ok(())
}