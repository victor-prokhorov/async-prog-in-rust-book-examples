use std::arch::asm;
use std::arch::naked_asm;
use std::ptr::write;

fn main() {
        let mut runtime = Runtime::new();
        runtime.yolo_init();                         // stores the address, runtime must not move after this
        runtime.spawn(|| {
                println!("from within the thread A");
                for i in 0..3 {
                        println!("thread A: {i}");
                        yield_thread();
                }
        });
        runtime.spawn(|| {
                println!("from within the thread B");
                for i in 0..5 {
                        println!("thread B: {i}");
                        yield_thread();
                }
        });
        runtime.run();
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

	pub fn run(&mut self) -> ! {
                println!("starting the runtime");
		while self.thread_yield() {}
                println!("runtime loop over");
		std::process::exit(0);
	}

	fn thread_return(&mut self) {                                           // finishing
                println!("spawned function finished the workload, thread returning");
                if self.current != 0 {                                           // base thread must stay
                        self.threads[self.current].state = State::Available;
                        self.thread_yield();
                }
	}

        #[inline(never)]
        fn thread_yield(&mut self) -> bool {                                    // parking
                let mut pos = self.current;
                while self.threads[pos].state != State::Ready {
                        pos += 1;
                        if pos == self.threads.len() {
                                pos = 0;
                        }
                        // we did a full round-robin scan
                        if pos == self.current {
                                return false;                           // no threads to switch to
                        }
                }
                // still have work to do, can be picked later
                if self.threads[self.current].state == State::Running {
                        self.threads[self.current].state = State::Ready;
                }
                self.threads[pos].state = State::Running;
                let old_pos = self.current;
                self.current = pos;
                println!("switching from thread at position {old_pos} to thread at position {pos}");
                unsafe {
                        let old: *mut ThreadContext = &mut self.threads[old_pos].ctx;
                        let new: *const ThreadContext = &self.threads[pos].ctx;
                        asm!(
                                "call switch",
                                in("rdi") old,
                                in("rsi") new,
                                clobber_abi("C"),       // https://doc.rust-lang.org/reference/inline-assembly.html#abi-clobbers
                                                        // clobbered registers on x86-64 architecture with C ABI:
                                                        // ax, cx, dx, si, di, r[8-11], xmm[0-31], mm[0-7], k[0-7], st([0-7]), tmm[0-7]
                        );
                }
                self.threads.len() > 0          // just to make sure the code is not optimized away,
                                                // mostly on windows the author says,
                                                // also keeping this on linux for now
        }

        pub fn spawn(&mut self, f: fn()) { // prepare thread
                println!("spawning the thread");
                let (i, available) = self
                        .threads
                        .iter_mut()
                        .enumerate()
                        .find(|(_, t)| t.state == State::Available)
                        .expect("no available thread");
                println!("found available thread at {i}");
                let stack_len = available.stack.len();
                unsafe {
                        // move the pointer to the end of the stack
                        let s_ptr = available.stack.as_mut_ptr().offset(stack_len as isize);
                        // select 16 byte aligned stack start (top of the stack as it grows downwards)
                        let s_ptr = (s_ptr as usize & !15) as *mut u8;
                        //
                        // the ABI expects rsp to be 8 bytes off a 16-byte boundary when a function starts
                        //
                        write(s_ptr.offset(-16) as *mut u64, guard as *const () as u64);
                        write(s_ptr.offset(-24) as *mut u64, skip as *const () as u64);
                        write(s_ptr.offset(-32) as *mut u64, f as u64);
                        available.ctx.rsp = s_ptr.offset(-32) as u64;
                }
                available.state = State::Ready;
        }
}

// `f` ends up here (via `skip`): its return address was planted by `spawn`
// sticking with the author name here, i would have picked `thread_exit`
fn guard() {
        unsafe {
                (*(RUNTIME as *mut Runtime)).thread_return();
        }
}

// pops 8 bytes so that `guard` starts with the right stack alignment
#[unsafe(naked)]
unsafe extern "C" fn skip() {
        naked_asm!("ret")
}

fn yield_thread() {
        unsafe {
                (*(RUNTIME as *mut Runtime)).thread_yield();
        }
}

// rdi: old context (save to), rsi: new context (load from)
// offsets must match the ThreadContext field order
#[unsafe(naked)]
#[unsafe(no_mangle)]
unsafe extern "C" fn switch() {                // run the thread
        naked_asm!(
                "mov [rdi + 0x00], rsp",
                "mov [rdi + 0x08], r15",
                "mov [rdi + 0x10], r14",
                "mov [rdi + 0x18], r13",
                "mov [rdi + 0x20], r12",
                "mov [rdi + 0x28], rbx",
                "mov [rdi + 0x30], rbp",
                "mov rsp, [rsi + 0x00]",
                "mov r15, [rsi + 0x08]",
                "mov r14, [rsi + 0x10]",
                "mov r13, [rsi + 0x18]",
                "mov r12, [rsi + 0x20]",
                "mov rbx, [rsi + 0x28]",
                "mov rbp, [rsi + 0x30]",
                "ret",                          // pops the address from the new stack and jumps to it
        );
}

#[derive(PartialEq, Eq)]
enum State {
	Available,
	Running,
	Ready,
}

// aka Fiber aka Green Thread aka Stackful Coroutine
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
	rsp: u64,	// saved stack pointer: where this thread's stack ended when it was parked
	r15: u64,
	r14: u64,
	r13: u64,	// all other registers are general purpose, they're callee-saved
	r12: u64,
	rbx: u64,
	rbp: u64,	// base/frame pointer to the start of the current function's stack frame
}

