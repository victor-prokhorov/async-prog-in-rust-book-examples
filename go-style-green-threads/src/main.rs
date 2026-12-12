use std::arch::naked_asm;

fn main() {
}

static mut RUNTIME: usize = 0;

pub struct Runtime {
	threads: Vec<Thread>,
	current: usize,		// index of the running thread
}

const MAX_THREADS: usize = 4;

impl Runtime {
	pub fn new() -> Self {
		let mut base_thread = Thread::new();
		base_thread.state = State::Running;
		let mut threads = vec![base_thread];
		let mut available_threads: Vec<Thread>
			= (1..MAX_THREADS).map(|_| Thread::new()).collect();
		threads.append(&mut available_threads);
		Self {
			threads,
			current: 0,
		}
	}

	pub fn yolo_init(&self) {
		unsafe {
			RUNTIME = self as *const Runtime as usize;
		}
	}
}

enum State {
	Available,
	Running,
	Ready,
}

// aka Fiber aka Green Thread aka Stackful Coroutine etc.
struct Thread {
	stack: Vec<u8>,
	ctx: ThreadContext,
	state: State,
}

const STACK_SIZE: usize = 1024 * 1024 * 2;

impl Thread {
	fn new() -> Self {
		Self {
			stack: vec![0; STACK_SIZE],
			ctx: ThreadContext::default(),
			state: State::Available,
		}
	}
}

#[repr(C)]
#[derive(Debug, Default)]
struct ThreadContext {
	rsp: u64,	// top of the current stack pointer
	r15: u64,
	r14: u64,
	r13: u64,	// the rest is general purpose
	r12: u64,
	rbx: u64,
	rbp: u64,	// base/frame pointer to the start of the current stack
}

