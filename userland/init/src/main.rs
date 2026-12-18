#![no_std]
#![no_main]
use uhv::{ioctl::WM_IOCTL_IS_READY, *};

#[unsafe(no_mangle)]
extern "Rust" fn main(_: isize, _: *const *const u8) -> i32 {
	println!("running init");
	let wm_pid = fork();
	if wm_pid == 0 {
		let r = execve(b"/bin/hvwm\0", core::ptr::null(), core::ptr::null());
		if r < 0 {
			println!("init: execve(/bin/hvwm) failed: {}\n", errno_to_str(r));
			exit(1);
		}
	}
	if wm_pid < 0 {
		println!("init: fork for /bin/hvwm failed: {}\n", errno_to_str(wm_pid));
	}
	if wm_pid > 0 { wait_for_wm_ready(); }

	let desk_pid = fork();
	if desk_pid == 0 {
		let r = execve(b"/bin/hvdesk", core::ptr::null(), core::ptr::null());
		if r < 0 {
			println!("init: execve(/bin/hvdesk) failed: {}\n", errno_to_str(r));
			exit(1);
		}
	}

	loop {
		unsafe { core::arch::asm!("pause", options(nomem, nostack)) };
	}
}


fn wait_for_wm_ready() -> bool {
	const MAX_TRIES: u32 = 200;
	for _ in 0..MAX_TRIES {
		let fd = open(b"/dev/wm\0", (VfsFileOpenflags::O_RDWR | VfsFileOpenflags::O_NONBLOCK).bits() as u64);
		if fd >= 0 {
			let ready = ioctl(fd, WM_IOCTL_IS_READY, 0, &mut []) >= 0;
			let _ = close(fd);
			if ready {return true;}
		}
		nanosleep(0, 50_000_000);
	}
	println!("Timeout while starting WM");
	false
}