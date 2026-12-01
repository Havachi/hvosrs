use crate::{close, open, read};

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct KeyEvent {
	pub key: u8,
	pub pressed: u8,
}

/// Block until the next key press or release from `/dev/event0`.
pub fn read_key_event() -> Result<KeyEvent, i64> {
	let fd = open(b"/dev/event0", 0);
	if fd < 0 {
		return Err(fd);
	}
	let mut buf = [0u8; 2];
	let n = read(fd, &mut buf);
	close(fd);
	if n < 0 {
		return Err(n);
	}
	if n != 2 {
		return Err(-22);
	}
	Ok(KeyEvent { key: buf[0], pressed: buf[1] })
}
