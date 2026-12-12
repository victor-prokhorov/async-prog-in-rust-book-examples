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

struct ThreadContext {
	rsp: u64,
	r15: u64,
	r14: u64,
	r13: u64,
	r12: u64,
	rbx: u64,
	rbp: u64,
}

