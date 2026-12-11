use std::ffi::{c_int, c_void};

// https://github.com/rust-lang/libc/blob/main/src/unix/linux_like/mod.rs

#[repr(C, packed)]
pub union epoll_data {
	pub ptr: *mut c_void,
	pub fd: c_int,
	pub u32: u32,
	pub u64: u64,
}

#[repr(C, packed)]
pub struct epoll_event {
	pub events: u32,
	pub data: epoll_data,
}


// https://github.com/rust-lang/libc/blob/main/src/unix/linux_like/linux/mod.rs
// https://github.com/rust-lang/libc/blob/main/src/unix/mod.rs

unsafe extern "C" {
	pub fn epoll_create(size: c_int) -> c_int;
	pub fn epoll_ctl(epfd: c_int, op: c_int, fd: c_int, event: *mut epoll_event) -> c_int;
    	pub fn epoll_wait(epfd: c_int, events: *mut epoll_event, maxevents: c_int, timeout: c_int) -> c_int;
	pub fn close(fd: c_int) -> c_int;
}
