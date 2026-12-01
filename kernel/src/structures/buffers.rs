use core::mem::MaybeUninit;

use crate::errno::KernelErrors;


#[derive(Debug)]
pub struct CircularBuffer<T, const N:usize> {
	buffer: [MaybeUninit<T>; N],
	head: usize,
	tail: usize,
	size: usize,
}

impl<T, const N:usize> CircularBuffer<T, N>
{
	pub const fn new() -> Self {
		Self {
			buffer:[const { MaybeUninit::uninit() }; N],
			head: 0,
			tail: 0,
			size: 0,
		}
	}

	pub fn push(&mut self, val: T) -> Result<(), KernelErrors> {
		if self.is_full() {
			return Err(KernelErrors::EAGAIN);
		}
		self.buffer[self.tail].write(val);
		self.tail = (self.tail + 1) % N;
		self.size += 1;
		return Ok(());
	}

	pub fn pop(&mut self) -> Result<T, KernelErrors> {
		if self.is_empty() {
			return Err(KernelErrors::EAGAIN);
		}
		let val = unsafe { self.buffer[self.head].assume_init_read() };
		self.head = (self.head + 1) % N;
		self.size -= 1;
		return Ok(val);
	}

	pub fn peek(&self) -> Result<&T, KernelErrors> {
		if self.is_empty() {
			return Err(KernelErrors::EAGAIN);
		}
		Ok(unsafe { self.buffer[self.head].assume_init_ref()})
	}

	pub fn buffer_len(&self) -> usize {
		self.size
	}

	pub fn is_empty(&self) -> bool {
		self.size == 0
	}

	pub fn is_full(&self) -> bool {
		self.size == N
	}
}

impl<T, const N: usize> Drop for CircularBuffer<T, N> {
	fn drop(&mut self) {
		if core::mem::needs_drop::<T>(){
			while self.size > 0 {
				unsafe { self.buffer[self.head].assume_init_drop() }
				self.head = (self.head + 1) % N;
				self.size -= 1;
			}
		}
	}
}