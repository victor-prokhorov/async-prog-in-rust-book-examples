use std::arch::asm;

const STACK_SIZE: usize = 64 * 1024;

#[repr(C)]
#[derive(Debug)]
struct ThreadContext {
	rsp: *const u8,
}

fn main() {
	let mut stack = vec![0_u8; STACK_SIZE];
	// the stack starts at the highest address and grows downwards
	// the address must be 16 byte aligned
	//
	// stack.as_mut_ptr_range().end    +------------------+
	//                                 | 0-15 bytes       |  skipped by & !15
	// top_aligned                     +------------------+
	//                                 | 8 bytes, unused  |
	// top_aligned.sub(8)              +------------------+  <- rsp when hello starts
	//                                 | address of hello |  <- entry_ptr.write(hello)
	// entry_ptr = top_aligned.sub(16) +------------------+  <- rsp after "mov rsp, [{0}]"
	//                                 |                  |
	//                                 | free space       |
	//                                 | hello's stack    |
	//                                 |        |         |
	//                                 |        v         |
	// stack.as_mut_ptr_range().start  +------------------+

	let top_aligned = stack.as_mut_ptr_range().end.map_addr(|a| a & !15);

	unsafe {
		let entry_ptr = top_aligned.sub(16);
		entry_ptr.cast::<extern "C" fn() -> !>().write(hello);
		let ctx = ThreadContext { rsp: entry_ptr };
		switch(&ctx);
	}
}

unsafe fn switch(ctx: *const ThreadContext) -> ! {
	unsafe {
		asm!(
			"mov rsp, [{0}]",	// rsp = entry_ptr
			"ret",			// rip = hello, rsp = entry_ptr + 8
			in(reg) ctx,
			options(noreturn),
		);
	}
}

extern "C" fn hello() -> ! {
	println!("hello from the new stack");
	loop {}
}
