use spin::Mutex;
use x86_64::instructions::port::Port;

use crate::{errno::KernelErrors, structures::buffers::CircularBuffer};

pub static MOUSE_PACKET: Mutex<MouseIntPacket> = Mutex::new(MouseIntPacket { bytes: [0;3], got:0 });
pub static MOUSE_BUFFER: Mutex<CircularBuffer<MouseData, 64>> = Mutex::new(CircularBuffer::<MouseData, 64>::new());

pub const DATA_PORT: u16 = 0x60;
pub const STATUS_CMD_PORT: u16 = 0x64;

pub struct Ps2Controller{
	register: Port::<u8>,
	data: Port::<u8>,
}

impl Ps2Controller {
	pub fn new() -> Self {
		Self {
			register: Port::<u8>::new(STATUS_CMD_PORT),
			data: Port::<u8>::new(DATA_PORT),
		}
	}
	pub fn read_status(&mut self) -> u8 {
		unsafe { self.register.read() }
	}
	pub fn read_data(&mut self) -> u8 {
		self.poll_output_empty();
		unsafe { self.data.read()}
	}
	pub fn write_data(&mut self, data: u8) {
		self.poll_output_full();
		unsafe { self.data.write(data)}
	}

	pub fn send_command(&mut self, cmd: u8) {
		self.poll_input_ready();
		unsafe { self.register.write(cmd) }
	}

	fn poll_input_ready(&mut self) {
		while (self.read_status() & 2) != 0 {}
	}

	//Wait while output is empty
	fn poll_output_empty(&mut self) {
		while (self.read_status() & 1) == 0 {}
	}
	//Wait while output is full
	fn poll_output_full(&mut self) {
		while (self.read_status() & 1) != 0 {}
	}
	pub fn enable_first_port(&mut self) {
		self.send_command(0xAE);
	}
	pub fn enable_second_port(&mut self) {
		self.send_command(0xA8);
	}

	pub fn enable_reporting(&mut self) {
		self.send_command(0x20);
		let mut data = self.read_data();
		data |= 0x02;
		data &= !0x20;
		self.send_command(0x60);
		self.write_data(data);
		self.send_command(0xD4);
		self.write_data(0xF4);
		let _ = self.read_data();
	}
}

pub struct MouseIntPacket {
	bytes: [u8;3],
	got: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct MouseData {
	pub button: u8,
	pub dx: i8,
	pub dy: i8,
}

pub fn handle_mouse_byte(byte: u8) -> Option<MouseData> {
	let mut pkt = MOUSE_PACKET.lock();
	let got = pkt.got as usize;
	pkt.bytes[got] = byte;
	pkt.got += 1;
	if pkt.got < 3 {
		return None;
	}
	let button = pkt.bytes[0] & 0x07;
	let dx = pkt.bytes[1] as i8;
	let dy = pkt.bytes[2] as i8;
	pkt.got = 0;
	return Some(MouseData { button, dx, dy });
}

pub fn pop_mouse() -> Result<MouseData, KernelErrors> {
	MOUSE_BUFFER.lock().pop()
}

pub fn push_mouse(data: MouseData) -> Result<(), KernelErrors>{
	MOUSE_BUFFER.lock().push(data)
}