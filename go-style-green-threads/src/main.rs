use std::arch::naked_asm;

fn main() {
}

pub struct Runtime {
	threads: Vec<Thread>,
	current: usize,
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

