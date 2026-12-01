use spin::Mutex;



static ERRNO: Mutex<i64> = Mutex::new(0);


pub fn set_errno(value: i64) {
	*ERRNO.lock() = value
}

pub fn errno() -> i64 {
	*ERRNO.lock()
}

#[non_exhaustive]
#[repr(u64)]
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum KernelErrors {
	///Operation not permitted
	EPERM = 1,
	///No such file or directory
	ENOENT = 2,
	///No such process
	ESRCH = 3,
	///Interrupted system call
	EINTR = 4,
	///Input/output error
	EIO = 5,
	///Bad file descriptor
	EBADF = 9,
	///No child processes
	ECHILD = 10,
	///Resource temporarily unavailable
	EAGAIN = 11,
	///Cannot allocate memory
	ENOMEM = 12,
	///Permission Denied
	EACCESS = 13,
	///Bad address
	EFAULT = 14,
	///Block device required
	ENOTBLK = 15,
	///Ressource or device busy
	EBUSY = 16,
	///File Exist
	EEXIST = 17,
	///No such device
	ENODEV = 19,
	///Not a directory
	ENOTDIR = 20,
	///Is a directory
	EISDIR = 21,
	///Invalid argument
	EINVAL = 22,
	///File table overflow 
	ENFILE = 23,
	///Too many open files
	EMFILE = 24,
	///Inappropriate ioctl for device
	ENOTTY= 25,
	///File too large
	EFBIG = 27,
	///No space left on device
	ENOSPC = 28,
	///Broken pipe
	EPIPE = 32,
	///Function not implemented
	ENOSYS = 38,
	///Timer expired
	ETIME = 62,
	///Connection timed out
	ETIMEDOUT = 110,
}

impl KernelErrors {
	pub fn to_neg_errno(self) -> i64 {
		-(self as u64 as i64)
	}
}