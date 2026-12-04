use alloc::{collections::{BTreeMap, VecDeque}, sync::Arc, vec::Vec};
use spin::Mutex;

use crate::{errno::KernelErrors, scheduler::process::ProcessId, vfs::InodeId};
const MAX_PTYS: u32 = 4096;


#[derive(Debug)]
pub struct Winsize {
	pub rows: u16,
	pub cols: u16,
	pub xpixel: u16,
	pub ypixel: u16,
}

impl Winsize {
	pub const fn new() -> Self {
		Self { rows: 24, cols: 80, xpixel: 0, ypixel: 0 }
	}
}
#[derive(Debug)]
pub struct LineDiscipline {
	pub raw: bool,
	pub input: VecDeque<u8>,
	pub completed: VecDeque<u8>,
	pub pgrp: Option<u32>
}

impl LineDiscipline {
	pub const fn new() -> Self {
		Self { raw: true, input: VecDeque::new(), completed: VecDeque::new(), pgrp: None }
	}
}
#[derive(Debug)]
pub struct Pty {
	pub index: u32,
	pub master_to_slave: Mutex<VecDeque<u8>>,
	pub slave_to_master: Mutex<VecDeque<u8>>,
	pub ldisc: Mutex<LineDiscipline>,
	pub master_open: Mutex<bool>,
	pub slave_open: Mutex<bool>,
	pub winsize: Mutex<Winsize>,
}

impl Pty {
	fn new(index: u32) -> Self {
		Self {
			index,
			master_to_slave: Mutex::new(VecDeque::new()),
			slave_to_master: Mutex::new(VecDeque::new()),
			ldisc: Mutex::new(LineDiscipline::new()),
			master_open: Mutex::new(true),
			slave_open: Mutex::new(false),
			winsize: Mutex::new(Winsize::new()),
		}
	}
}

pub struct PtyRegistry {
	ptys: Mutex<BTreeMap<u32, Arc<Pty>>>,
}

impl PtyRegistry {

	pub const fn new() -> Self {
		Self { ptys: Mutex::new(BTreeMap::new())}
	}

	pub fn allocate(&self) -> Result<Arc<Pty>, KernelErrors> {
		let mut ptys = self.ptys.lock();
		let mut index = 0;
		while ptys.contains_key(&index) {
			index += 1;
			if index > MAX_PTYS { return Err(KernelErrors::ENOSPC); }
		}
		let pty = Arc::new(Pty::new(index));
		ptys.insert(index, pty.clone());
		Ok(pty)
	}
	pub fn get(&self, index: u32) -> Option<Arc<Pty>> {
		self.ptys.lock().get(&index).cloned()
	}

	pub fn free(&self, index: u32) {
		self.ptys.lock().remove(&index);
	}

	pub fn list(&self) -> Vec<u32> {
		self.ptys.lock().keys().copied().collect()
	}
}

pub static PTY_REGISTRY: spin::Once<PtyRegistry> = spin::Once::new();

pub fn pty_registry() -> &'static PtyRegistry {
	PTY_REGISTRY.call_once(PtyRegistry::new)
}
