use std::ffi::{c_int, c_void};
use std::io::{Result, Error};
use std::net::TcpStream;
use std::os::fd::AsRawFd;

// https://github.com/rust-lang/libc/blob/main/src/unix/linux_like/mod.rs

// never packed: an align-1 union would pull the struct down to 12 bytes on aarch64 too
#[repr(C)]
pub union epoll_data {
	pub ptr: *mut c_void,
	pub fd: c_int,
	pub u32: u32,
	pub u64: u64,
}

// https://github.com/torvalds/linux/blob/master/include/uapi/linux/eventpoll.h
// packed on x86_64 only: 12 bytes there, 16 on aarch64 where data is 8-aligned
#[repr(C)]
#[cfg_attr(target_arch = "x86_64", repr(packed))]
pub struct epoll_event {
	pub events: u32,
	pub data: epoll_data,
}


// https://github.com/rust-lang/libc/blob/main/src/unix/linux_like/linux/mod.rs
// https://github.com/rust-lang/libc/blob/main/src/unix/mod.rs

unsafe extern "C" {
	// https://man7.org/linux/man-pages/man2/epoll_create.2.html
	// epoll_create1() returns a file descriptor referring to the new epoll instance
	// it is epoll_create() without the obsolete size argument, plus flags
	pub fn epoll_create1(flags: c_int) -> c_int;

	// https://man7.org/linux/man-pages/man2/epoll_wait.2.html
	// specifying a timeout of -1 causes epoll_wait() to block indefinitely
	// returns the number of file descriptors ready for the requested I/O operation
    	pub fn epoll_wait(epfd: c_int, events: *mut epoll_event, maxevents: c_int, timeout: c_int) -> c_int;

	// https://man7.org/linux/man-pages/man2/epoll_ctl.2.html
	// epoll_ctl() returns zero
	pub fn epoll_ctl(epfd: c_int, op: c_int, fd: c_int, event: *mut epoll_event) -> c_int;

	pub fn close(fd: c_int) -> c_int;
}

pub const EPOLL_CLOEXEC: i32 = 0x80000;	// O_CLOEXEC: close the epfd on exec, like every fd std opens
pub const EPOLL_CTL_ADD: i32 = 1;
pub const EPOLLIN: u32 = 0x1;
pub const EPOLLET: u32 = 1 << 31;

// https://github.com/tokio-rs/mio/blob/master/src/poll.rs

pub struct Poll {
	registry: Registry,
}

pub struct Registry {
	fd: c_int,
}

impl Poll {
	pub fn registry(&self) -> &Registry {
		&self.registry
	}

	pub fn new() -> Result<Self> {
		println!("creating new epoll");
		let fd = unsafe { epoll_create1(EPOLL_CLOEXEC) };
		if fd < 0 {
			return Err(Error::last_os_error());
		}
		Ok(Self {
			registry: Registry { fd },
		})
	}

	pub fn poll(&mut self, events: &mut Vec<epoll_event>, timeout: Option<i32>) -> Result<()> {
		println!("polling epfd");
		let epfd = self.registry.fd;
		let timeout = timeout.unwrap_or(-1);
		let capacity = events.capacity() as c_int;
		let len = unsafe { epoll_wait(epfd, events.as_mut_ptr(), capacity, timeout) };
		// read errno first: println! makes syscalls too and may overwrite it
		if len < 0 {
			return Err(Error::last_os_error());
		}
		println!("got {len} after waiting epoll");
		unsafe { events.set_len(len as usize) };
		Ok(())
	}
}

impl Registry {
	pub fn register(&self, source: &TcpStream, token: usize, events: u32) -> Result<()> {
		println!("registering source");
		let mut event = epoll_event {
			events,
			data: epoll_data { u64: token as u64 },
		};
		// https://man7.org/linux/man-pages/man2/epoll_ctl.2.html
		let response = unsafe {
			epoll_ctl(
				self.fd,
				EPOLL_CTL_ADD,		// add an entry to the interest list of the epoll file descriptor, epfd
				source.as_raw_fd(),
				&mut event,
			)
		};
		if response < 0 {
			return Err(Error::last_os_error());
		}
		Ok(())
	}
}

impl Drop for Registry {
	fn drop(&mut self) {
		let response = unsafe { close(self.fd) };
		if response < 0 {
			let error = Error::last_os_error();
			println!("ERROR: {error:?}");
		}
	}
}
